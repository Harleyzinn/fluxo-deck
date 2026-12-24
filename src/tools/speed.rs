//! Internet speed test against speed.cloudflare.com. Runs only when asked.

use crate::store;
use crate::weather::http_agent;
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const HOST: &str = "https://speed.cloudflare.com";
const STREAMS: usize = 4;
const LENGTH: Duration = Duration::from_secs(6);
/// The first moments are slower (TCP is still speeding up) and are left out.
const WARMUP: Duration = Duration::from_millis(1200);
/// Data limit per direction, for very fast connections.
pub const MAX_MB: u64 = 250;
const REQUEST: u64 = 25_000_000;
const KEEP: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outcome {
    pub ts: i64,
    /// milliseconds
    pub ping: f64,
    /// megabits per second
    pub down: f64,
    pub up: f64,
}

#[derive(Clone, Default)]
pub struct Live {
    /// what is being measured; None = idle
    pub phase: Option<&'static str>,
    pub now: Outcome,
    pub err: Option<String>,
    pub past: Vec<Outcome>,
}

pub struct SpeedTest {
    live: Arc<Mutex<Live>>,
    path: PathBuf,
}

fn lock(l: &Mutex<Live>) -> MutexGuard<'_, Live> {
    l.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SpeedTest {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let l = store::load_or_default::<Vec<Outcome>>(&path);
        let live = Live { now: l.value.first().cloned().unwrap_or_default(), past: l.value, ..Live::default() };
        (Self { live: Arc::new(Mutex::new(live)), path }, l.warning)
    }

    pub fn snapshot(&self) -> Live {
        lock(&self.live).clone()
    }

    pub fn start(&self, ctx: Context) {
        {
            let mut l = lock(&self.live);
            if l.phase.is_some() {
                return;
            }
            (l.phase, l.now, l.err) = (Some(tr!("Conectando…", "Connecting…")), Outcome::default(), None);
        }
        let (live, path) = (self.live.clone(), self.path.clone());
        let spawned = std::thread::Builder::new().name("speed".into()).spawn(move || {
            let r = run(|phase, o| {
                let mut l = lock(&live);
                (l.phase, l.now) = (Some(phase), o.clone());
                drop(l);
                ctx.request_repaint();
            });
            let mut l = lock(&live);
            l.phase = None;
            match r {
                Ok(o) => {
                    l.now = o.clone();
                    l.past.insert(0, o);
                    l.past.truncate(KEEP);
                    l.err = store::save_atomic(&path, &l.past)
                        .err()
                        .map(|e| trf!("falha ao salvar: {e}", "could not save: {e}"));
                }
                Err(e) => l.err = Some(e),
            }
            drop(l);
            ctx.request_repaint();
        });
        if spawned.is_err() {
            lock(&self.live).phase = None;
        }
    }
}

fn run(mut tell: impl FnMut(&'static str, &Outcome)) -> Result<Outcome, String> {
    let agent = http_agent(Duration::from_secs(20));
    let mut o = Outcome { ts: chrono::Utc::now().timestamp(), ..Outcome::default() };
    // a tiny page answered right at the edge: /__down adds some 40 ms of server work
    let mut times = vec![];
    for i in 0..8 {
        let t = Instant::now();
        let mut r = agent.get(format!("{HOST}/cdn-cgi/trace")).call().map_err(|e| trf!("rede: {e}", "network: {e}"))?;
        r.body_mut().read_to_vec().map_err(|e| trf!("rede: {e}", "network: {e}"))?;
        // the first ones also pay for opening the connection
        if i >= 2 {
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
    times.sort_by(f64::total_cmp);
    o.ping = times[times.len() / 2];

    let get = |count: &AtomicU64, stop: &AtomicBool| {
        let mut r = agent.get(format!("{HOST}/__down?bytes={REQUEST}")).call().map_err(|e| e.to_string())?;
        let mut body = r.body_mut().as_reader();
        let mut buf = vec![0u8; 64 * 1024];
        while !stop.load(Relaxed) {
            match body.read(&mut buf).map_err(|e| e.to_string())? {
                0 => break,
                n => _ = count.fetch_add(n as u64, Relaxed),
            }
        }
        Ok(())
    };
    let base = o.clone();
    o.down =
        measure(&get, |v| tell(tr!("Medindo download…", "Measuring download…"), &Outcome { down: v, ..base.clone() }))?;

    let post = |count: &AtomicU64, stop: &AtomicBool| {
        let mut body = Zeros { left: REQUEST, count, stop };
        agent
            .post(format!("{HOST}/__up"))
            .content_type("application/octet-stream")
            .send(ureq::SendBody::from_reader(&mut body))
            .map(drop)
            .map_err(|e| e.to_string())
    };
    let base = o.clone();
    o.up = measure(&post, |v| tell(tr!("Medindo upload…", "Measuring upload…"), &Outcome { up: v, ..base.clone() }))?;
    Ok(o)
}

/// Upload body: counts what the connection takes and ends early when told to.
struct Zeros<'a> {
    left: u64,
    count: &'a AtomicU64,
    stop: &'a AtomicBool,
}

impl Read for Zeros<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Relaxed) {
            return Ok(0);
        }
        let n = buf.len().min(self.left as usize);
        buf[..n].fill(0);
        self.left -= n as u64;
        self.count.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}

/// Repeats `job` on several connections and returns megabits per second.
fn measure(
    job: &(impl Fn(&AtomicU64, &AtomicBool) -> Result<(), String> + Sync),
    mut tell: impl FnMut(f64),
) -> Result<f64, String> {
    let (count, stop) = (AtomicU64::new(0), AtomicBool::new(false));
    let failed: Mutex<Option<String>> = Mutex::new(None);
    let start = Instant::now();
    let mut speed = 0.0;
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..STREAMS)
            .map(|_| {
                s.spawn(|| {
                    while !stop.load(Relaxed) {
                        if let Err(e) = job(&count, &stop) {
                            *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(e);
                            return;
                        }
                    }
                })
            })
            .collect();
        let mut from = (start, 0);
        while start.elapsed() < LENGTH && !workers.iter().all(|w| w.is_finished()) {
            std::thread::sleep(Duration::from_millis(100));
            let (now, n) = (Instant::now(), count.load(Relaxed));
            speed = mbps(n - from.1, now - from.0);
            tell(speed);
            if n >= MAX_MB * 1_000_000 {
                break;
            }
            if from.1 == 0 && now - start >= WARMUP {
                from = (now, n);
            }
        }
        stop.store(true, Relaxed);
    });
    match failed.into_inner().unwrap_or_else(PoisonError::into_inner) {
        // one dropped connection does not spoil the measure, but an early refusal does
        Some(e) if start.elapsed() < WARMUP || speed <= 0.0 => Err(trf!("rede: {e}", "network: {e}")),
        _ if speed <= 0.0 => Err(tr!("a conexão não respondeu", "the connection did not respond").into()),
        _ => Ok(speed),
    }
}

fn mbps(bytes: u64, t: Duration) -> f64 {
    bytes as f64 * 8.0 / 1e6 / t.as_secs_f64().max(1e-3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_known_speed() {
        // 4 workers x 10 KB every 10 ms = up to 32 Mbps; sleeping never runs faster than asked
        let job = |c: &AtomicU64, _: &AtomicBool| {
            std::thread::sleep(Duration::from_millis(10));
            c.fetch_add(10_000, Relaxed);
            Ok(())
        };
        let v = measure(&job, |_| {}).expect("speed");
        assert!((8.0..35.0).contains(&v), "{v}");
        let refuse = |_: &AtomicU64, _: &AtomicBool| Err("429".to_string());
        assert_eq!(measure(&refuse, |_| {}), Err("rede: 429".into()));
        assert_eq!(mbps(1_000_000, Duration::from_secs(1)), 8.0);
    }

    #[test]
    #[ignore = "real network, up to 500 MB"]
    fn real_speed() {
        println!("{:?}", run(|_, _| {}).expect("speed"));
    }
}
