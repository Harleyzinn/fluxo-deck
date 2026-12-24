//! Training worker thread. The UI sends `Cmd`s and reads immutable `Arc<Snapshot>`s;
//! the shared mutex only guards an `Arc` swap, so no lock is ever held while rendering.
//! The worker sleeps (blocking `recv`) when paused, converged or hidden.

use super::data::Sample;
use super::net::Mlp;
use super::train::{Metrics, NnConfig, Trainer};
use eframe::egui;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const GRID: usize = 100;
/// epochs of training since (re)start/resume before a plateau may be declared
const PLATEAU_EPOCHS: u64 = 100;

pub enum Cmd {
    Play(bool),
    Step,
    Reset,
    SetCfg(NnConfig),
    /// no-op, just wakes the worker after the UI became visible again
    Wake,
    Quit,
}

#[derive(Clone)]
pub struct Snapshot {
    pub net: Mlp,
    pub train: Vec<Sample>,
    pub test: Vec<Sample>,
    pub epoch: u64,
    pub steps: u64,
    pub hist: Vec<Metrics>,
    pub hist_start: u64,
    pub last: Metrics,
    pub playing: bool,
    pub converged: bool,
    pub error: Option<String>,
    /// P(class 1) on a GRID x GRID lattice, row 0 = top
    pub grid: Arc<Vec<f32>>,
    pub grid_id: u64,
}

pub fn decision_grid(net: &Mlp) -> Vec<f32> {
    let mut cache = net.new_cache();
    let mut out = Vec::with_capacity(GRID * GRID);
    for r in 0..GRID {
        let y = 1.0 - 2.0 * (r as f64 + 0.5) / GRID as f64;
        for c in 0..GRID {
            let x = -1.0 + 2.0 * (c as f64 + 0.5) / GRID as f64;
            out.push(net.forward(x, y, &mut cache) as f32);
        }
    }
    out
}

/// True when the train loss improved by less than 0.5% between the older and newer half of `losses`.
pub fn plateaued(losses: &[f32]) -> bool {
    let half = losses.len() / 2;
    if half == 0 {
        return false;
    }
    let mean = |s: &[f32]| s.iter().sum::<f32>() / s.len() as f32;
    let (prev, recent) = (mean(&losses[..half]), mean(&losses[half..]));
    prev - recent < 0.005 * prev + 1e-5
}

type Shared = Arc<Mutex<Arc<Snapshot>>>;

struct Loop {
    t: Trainer,
    playing: bool,
    converged: bool,
    error: Option<String>,
    resume_epoch: u64,
    grid: Arc<Vec<f32>>,
    grid_id: u64,
    grid_version: u64,
    grid_at: Instant,
}

impl Loop {
    fn new(cfg: NnConfig) -> Self {
        let t = Trainer::new(cfg);
        let grid = Arc::new(decision_grid(&t.net));
        Self {
            t,
            playing: false,
            converged: false,
            error: None,
            resume_epoch: 0,
            grid,
            grid_id: 1,
            grid_version: 0,
            grid_at: Instant::now(),
        }
    }

    fn restart_plateau_clock(&mut self) {
        self.converged = false;
        self.error = None;
        self.resume_epoch = self.t.epoch;
    }

    fn handle(&mut self, c: Cmd) {
        match c {
            Cmd::Play(on) => {
                if on {
                    self.restart_plateau_clock();
                }
                self.playing = on;
            }
            Cmd::Step => {
                self.playing = false;
                self.error = None;
                self.run_steps(self.t.cfg.speed.min(10), Duration::from_secs(1));
            }
            Cmd::Reset => {
                self.t.reset();
                self.restart_plateau_clock();
            }
            Cmd::SetCfg(c) => {
                self.t.set_cfg(c);
                self.restart_plateau_clock();
            }
            Cmd::Wake | Cmd::Quit => {}
        }
    }

    fn run_steps(&mut self, steps: usize, budget: Duration) {
        let start = Instant::now();
        for _ in 0..steps {
            if !self.t.step() {
                self.playing = false;
                self.error = Some(if self.t.diverged {
                    tr!(
                        "Treino divergiu (valores não finitos). Reduza o learning rate e dê Reset.",
                        "Training diverged (non-finite values). Lower the learning rate and Reset."
                    )
                    .into()
                } else {
                    tr!("Sem dados de treino.", "No training data.").into()
                });
                return;
            }
            if start.elapsed() >= budget {
                break;
            }
        }
    }

    fn check_plateau(&mut self) {
        if !self.playing || self.t.epoch < self.resume_epoch + PLATEAU_EPOCHS {
            return;
        }
        let losses: Vec<f32> =
            self.t.hist.iter().rev().take(PLATEAU_EPOCHS as usize).rev().map(|m| m.train_loss).collect();
        if plateaued(&losses) {
            self.playing = false;
            self.converged = true;
        }
    }

    fn snapshot(&mut self) -> Snapshot {
        if self.grid_version != self.t.version && (!self.playing || self.grid_at.elapsed() >= Duration::from_millis(50))
        {
            self.grid = Arc::new(decision_grid(&self.t.net));
            self.grid_id += 1;
            self.grid_version = self.t.version;
            self.grid_at = Instant::now();
        }
        let t = &self.t;
        Snapshot {
            net: t.net.clone(),
            train: t.train.clone(),
            test: t.test.clone(),
            epoch: t.epoch,
            steps: t.steps,
            hist: t.hist.iter().copied().collect(),
            hist_start: t.hist_start,
            last: t.last,
            playing: self.playing,
            converged: self.converged,
            error: self.error.clone(),
            grid: self.grid.clone(),
            grid_id: self.grid_id,
        }
    }

    fn publish(&mut self, shared: &Shared) {
        let snap = Arc::new(self.snapshot());
        *shared.lock().unwrap_or_else(|e| e.into_inner()) = snap;
    }
}

fn run(rx: &Receiver<Cmd>, shared: &Shared, vis_ms: &AtomicU64, ctx: &egui::Context, mut lp: Loop) {
    let mut next = Instant::now();
    loop {
        let ms = vis_ms.load(Ordering::Relaxed);
        let active = lp.playing && ms > 0;
        let msg = if active {
            rx.recv_timeout(next.saturating_duration_since(Instant::now()))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let got_cmd = match msg {
            Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(c) => {
                lp.handle(c);
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
        };
        let now = Instant::now();
        if active && lp.playing && now >= next {
            // one tick = one UI frame worth of steps; Home (slow tick) trains proportionally more per tick
            let tick = ms.max(16);
            lp.run_steps((lp.t.cfg.speed * tick as usize / 16).clamp(1, 600), Duration::from_millis(tick * 3 / 4));
            lp.check_plateau();
            next = now + Duration::from_millis(tick);
            lp.publish(shared);
            ctx.request_repaint();
        } else if got_cmd {
            lp.publish(shared);
            ctx.request_repaint();
        }
    }
}

pub struct Worker {
    tx: Sender<Cmd>,
    shared: Shared,
    vis_ms: Arc<AtomicU64>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(ctx: egui::Context, mut cfg: NnConfig) -> Self {
        cfg.sanitize();
        let (tx, rx) = mpsc::channel();
        let mut lp = Loop::new(cfg);
        let shared: Shared = Arc::new(Mutex::new(Arc::new(lp.snapshot())));
        let vis_ms = Arc::new(AtomicU64::new(0));
        let (sh, vis) = (shared.clone(), vis_ms.clone());
        let handle = std::thread::Builder::new()
            .name("nn-worker".into())
            .spawn(move || {
                let r = catch_unwind(AssertUnwindSafe(|| run(&rx, &sh, &vis, &ctx, lp)));
                if r.is_err() {
                    let mut g = sh.lock().unwrap_or_else(|e| e.into_inner());
                    let mut s = (**g).clone();
                    s.playing = false;
                    s.error = Some(
                        tr!(
                            "O treino falhou (erro interno, veja crash.log). Reinicie o app.",
                            "Training failed (internal error, see crash.log). Restart the app."
                        )
                        .into(),
                    );
                    *g = Arc::new(s);
                    drop(g);
                    ctx.request_repaint();
                }
            })
            .ok();
        Self { tx, shared, vis_ms, handle }
    }

    pub fn latest(&self) -> Arc<Snapshot> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c); // worker gone (panicked): the error line is already in the snapshot
    }

    /// Repaint/train tick in ms while the neural view is on screen; 0 = hidden (worker sleeps).
    pub fn set_visible(&self, ms: u64) {
        if self.vis_ms.swap(ms, Ordering::Relaxed) == 0 && ms > 0 {
            self.send(Cmd::Wake);
        }
    }

    pub fn stop(&mut self) {
        self.send(Cmd::Quit);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plateau_detection() {
        assert!(plateaued(&[0.3; 100]));
        let falling: Vec<f32> = (0..100).map(|i| 1.0 - i as f32 * 0.005).collect();
        assert!(!plateaued(&falling));
        assert!(!plateaued(&[]));
    }

    #[test]
    fn worker_trains_stops_and_joins() {
        let mut w = Worker::start(egui::Context::default(), NnConfig::default());
        w.set_visible(16);
        w.send(Cmd::Play(true));
        let t0 = Instant::now();
        while w.latest().steps == 0 && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(w.latest().steps > 0);
        w.stop();
    }
}
