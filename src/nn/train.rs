//! Trainer: owns data, network, optimizer state and metric history.
//! Runs on whichever thread calls `step` (the UI thread, time-sliced).

use super::data::{self, Dataset, Rng, Sample};
use super::net::{Activation, Cache, Mlp};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const MAX_HIDDEN_LAYERS: usize = 5;
pub const MAX_NEURONS: usize = 12;
const HIST_CAP: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Optimizer {
    Sgd,
    Momentum,
    Adam,
}

impl Optimizer {
    pub const ALL: [Optimizer; 3] = [Optimizer::Sgd, Optimizer::Momentum, Optimizer::Adam];
    pub fn label(self) -> &'static str {
        match self {
            Optimizer::Sgd => "SGD",
            Optimizer::Momentum => "Momentum",
            Optimizer::Adam => "Adam",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NnConfig {
    pub dataset: Dataset,
    pub noise: f64,
    pub samples: usize,
    pub seed: u64,
    pub hidden: Vec<usize>,
    pub activation: Activation,
    pub optimizer: Optimizer,
    pub lr: f64,
    pub batch: usize,
    pub l2: f64,
    /// training steps per UI frame
    pub speed: usize,
}

impl Default for NnConfig {
    fn default() -> Self {
        Self {
            dataset: Dataset::Spiral,
            noise: 0.05,
            samples: 300,
            seed: 1,
            hidden: vec![8, 6, 4],
            activation: Activation::Tanh,
            optimizer: Optimizer::Adam,
            lr: 0.02,
            batch: 10,
            l2: 0.0,
            speed: 5,
        }
    }
}

impl NnConfig {
    /// Clamp everything into valid ranges (config may come from a hand-edited file).
    pub fn sanitize(&mut self) {
        self.hidden.truncate(MAX_HIDDEN_LAYERS);
        for h in &mut self.hidden {
            *h = (*h).clamp(1, MAX_NEURONS);
        }
        self.noise = if self.noise.is_finite() { self.noise.clamp(0.0, 0.5) } else { 0.0 };
        self.samples = self.samples.clamp(50, 600);
        self.lr = if self.lr.is_finite() { self.lr.clamp(0.0005, 1.0) } else { 0.02 };
        self.batch = self.batch.clamp(1, 100);
        self.l2 = if self.l2.is_finite() { self.l2.clamp(0.0, 0.05) } else { 0.0 };
        self.speed = self.speed.clamp(1, 100);
    }

    /// Does changing from `self` to `o` require rebuilding data/network?
    fn needs_rebuild(&self, o: &NnConfig) -> bool {
        self.dataset != o.dataset
            || self.noise != o.noise
            || self.samples != o.samples
            || self.seed != o.seed
            || self.hidden != o.hidden
            || self.activation != o.activation
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Metrics {
    pub train_loss: f32,
    pub test_loss: f32,
    pub train_acc: f32,
    pub test_acc: f32,
}

pub struct Trainer {
    pub cfg: NnConfig,
    pub net: Mlp,
    pub train: Vec<Sample>,
    pub test: Vec<Sample>,
    pub epoch: u64,
    pub steps: u64,
    /// ring buffer of per-epoch metrics; `hist_start` = epoch index of `hist[0]`
    pub hist: VecDeque<Metrics>,
    pub hist_start: u64,
    pub last: Metrics,
    pub diverged: bool,
    /// bumped every time weights change (lets the UI skip redundant re-renders)
    pub version: u64,
    order: Vec<usize>,
    cursor: usize,
    rng: Rng,
    m: Vec<f64>,
    v: Vec<f64>,
    t: u64,
    grad: Vec<f64>,
    cache: Cache,
    batch_buf: Vec<Sample>,
    record_pending: bool,
}

impl Trainer {
    pub fn new(mut cfg: NnConfig) -> Self {
        cfg.sanitize();
        let mut rng = Rng::new(cfg.seed);
        let all = data::generate(cfg.dataset, cfg.samples, cfg.noise, cfg.seed);
        let (train, test) = data::split(all, 0.5, cfg.seed);
        let net = Mlp::new(&cfg.hidden, cfg.activation, &mut rng);
        let n = net.params.len();
        let cache = net.new_cache();
        let order: Vec<usize> = (0..train.len()).collect();
        let mut t = Self {
            cfg,
            net,
            train,
            test,
            epoch: 0,
            steps: 0,
            hist: VecDeque::new(),
            hist_start: 0,
            last: Metrics::default(),
            diverged: false,
            version: 0,
            order,
            cursor: 0,
            rng,
            m: vec![0.0; n],
            v: vec![0.0; n],
            t: 0,
            grad: vec![0.0; n],
            cache,
            batch_buf: Vec::new(),
            record_pending: false,
        };
        t.record();
        t
    }

    /// Re-create everything with the current config (same seed -> same run).
    pub fn reset(&mut self) {
        *self = Trainer::new(self.cfg.clone());
    }

    /// Apply a new config. Rebuilds if structure/data changed, otherwise updates live.
    pub fn set_cfg(&mut self, mut new: NnConfig) {
        new.sanitize();
        if self.cfg.needs_rebuild(&new) {
            *self = Trainer::new(new);
            return;
        }
        if self.cfg.optimizer != new.optimizer {
            self.m.iter_mut().for_each(|x| *x = 0.0);
            self.v.iter_mut().for_each(|x| *x = 0.0);
            self.t = 0;
        }
        self.cfg = new;
    }

    fn record(&mut self) {
        let (trl, tra) = self.net.evaluate(&self.train, &mut self.cache);
        let (tel, tea) = self.net.evaluate(&self.test, &mut self.cache);
        self.last = Metrics {
            train_loss: trl as f32,
            test_loss: tel as f32,
            train_acc: tra as f32,
            test_acc: tea as f32,
        };
        if !(trl.is_finite() && tel.is_finite()) {
            self.diverged = true;
        }
        if self.hist.len() >= HIST_CAP {
            self.hist.pop_front();
            self.hist_start += 1;
        }
        self.hist.push_back(self.last);
    }

    fn next_batch(&mut self) {
        self.batch_buf.clear();
        let b = self.cfg.batch.min(self.train.len().max(1));
        for _ in 0..b {
            if self.cursor >= self.order.len() {
                self.rng.shuffle(&mut self.order);
                self.cursor = 0;
                self.epoch += 1;
                self.record_pending = true;
            }
            if let Some(&i) = self.order.get(self.cursor)
                && let Some(s) = self.train.get(i) {
                    self.batch_buf.push(*s);
                }
            self.cursor += 1;
        }
    }

    /// Run one optimisation step. Returns false if training is stuck (diverged / no data).
    pub fn step(&mut self) -> bool {
        if self.diverged || self.train.is_empty() {
            return false;
        }
        self.record_pending = false;
        self.next_batch();
        let loss = self.net.loss_grad(&self.batch_buf, self.cfg.l2, &mut self.grad, &mut self.cache);
        if !loss.is_finite() {
            self.diverged = true;
            return false;
        }
        let lr = self.cfg.lr;
        self.t += 1;
        match self.cfg.optimizer {
            Optimizer::Sgd => {
                for (p, g) in self.net.params.iter_mut().zip(&self.grad) {
                    *p -= lr * g;
                }
            }
            Optimizer::Momentum => {
                for ((p, g), m) in self.net.params.iter_mut().zip(&self.grad).zip(self.m.iter_mut()) {
                    *m = 0.9 * *m + g;
                    *p -= lr * *m;
                }
            }
            Optimizer::Adam => {
                let (b1, b2, eps) = (0.9f64, 0.999f64, 1e-8);
                let c1 = 1.0 - b1.powi(self.t.min(i32::MAX as u64) as i32);
                let c2 = 1.0 - b2.powi(self.t.min(i32::MAX as u64) as i32);
                for (((p, g), m), v) in self
                    .net
                    .params
                    .iter_mut()
                    .zip(&self.grad)
                    .zip(self.m.iter_mut())
                    .zip(self.v.iter_mut())
                {
                    *m = b1 * *m + (1.0 - b1) * g;
                    *v = b2 * *v + (1.0 - b2) * g * g;
                    *p -= lr * (*m / c1) / ((*v / c2).sqrt() + eps);
                }
            }
        }
        if self.net.params.iter().any(|p| !p.is_finite()) {
            self.diverged = true;
            return false;
        }
        self.steps += 1;
        self.version += 1;
        if self.record_pending {
            self.record();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cfg: NnConfig, steps: usize) -> Trainer {
        let mut t = Trainer::new(cfg);
        for _ in 0..steps {
            t.step();
        }
        t
    }

    #[test]
    fn xor_converges() {
        let cfg = NnConfig {
            dataset: Dataset::Xor,
            noise: 0.0,
            hidden: vec![6, 4],
            activation: Activation::Tanh,
            optimizer: Optimizer::Adam,
            lr: 0.03,
            batch: 10,
            ..NnConfig::default()
        };
        let t = run(cfg, 4000);
        assert!(!t.diverged);
        assert!(t.last.train_acc > 0.95, "train acc {}", t.last.train_acc);
        assert!(t.last.test_acc > 0.9, "test acc {}", t.last.test_acc);
    }

    #[test]
    fn spiral_learns_visibly() {
        let cfg = NnConfig { dataset: Dataset::Spiral, noise: 0.0, hidden: vec![8, 8, 6], lr: 0.02, ..NnConfig::default() };
        let t = run(cfg, 15000);
        assert!(!t.diverged);
        assert!(t.last.train_acc > 0.8, "spiral train acc {}", t.last.train_acc);
    }

    #[test]
    fn same_seed_same_result() {
        let a = run(NnConfig::default(), 300);
        let b = run(NnConfig::default(), 300);
        assert_eq!(a.net.params, b.net.params);
    }

    #[test]
    fn reset_restores_initial_state() {
        let mut t = run(NnConfig::default(), 100);
        let fresh = Trainer::new(t.cfg.clone());
        t.reset();
        assert_eq!(t.net.params, fresh.net.params);
        assert_eq!(t.steps, 0);
    }

    #[test]
    fn sanitize_clamps_garbage() {
        let mut c = NnConfig { hidden: vec![0, 99, 3, 3, 3, 3, 3], lr: f64::NAN, batch: 0, ..NnConfig::default() };
        c.sanitize();
        assert_eq!(c.hidden.len(), MAX_HIDDEN_LAYERS);
        assert!(c.hidden.iter().all(|&h| (1..=MAX_NEURONS).contains(&h)));
        assert!(c.lr.is_finite() && c.batch >= 1);
    }
}
