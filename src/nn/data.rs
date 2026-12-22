//! Seeded PRNG and the 2D toy datasets. Domain of every dataset is [-1, 1]^2.

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// splitmix64: tiny, fast, good enough, fully deterministic per seed.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self { state: seed ^ 0x9E37_79B9_7F4A_7C15 }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.uniform()
    }

    /// Standard normal via Box-Muller.
    pub fn gauss(&mut self) -> f64 {
        let u1 = self.uniform().max(1e-12);
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }

    /// Index in 0..n (n must be > 0; returns 0 for n == 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dataset {
    Xor,
    Circle,
    Moons,
    Spiral,
    Gaussians,
}

impl Dataset {
    pub const ALL: [Dataset; 5] =
        [Dataset::Xor, Dataset::Circle, Dataset::Moons, Dataset::Spiral, Dataset::Gaussians];

    pub fn label(self) -> &'static str {
        match self {
            Dataset::Xor => "XOR",
            Dataset::Circle => "Círculo",
            Dataset::Moons => "Duas luas",
            Dataset::Spiral => "Espiral",
            Dataset::Gaussians => "Gaussianas",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub x: f64,
    pub y: f64,
    /// 0.0 or 1.0
    pub label: f64,
}

/// Generate `n` samples (n/2 per class where the shape demands it).
pub fn generate(ds: Dataset, n: usize, noise: f64, seed: u64) -> Vec<Sample> {
    let mut rng = Rng::new(seed);
    let n = n.max(4);
    let sigma = noise.clamp(0.0, 1.0) * 0.5;
    let mut out = Vec::with_capacity(n);
    let push = |rng: &mut Rng, x: f64, y: f64, label: f64, out: &mut Vec<Sample>| {
        let nx = x + rng.gauss() * sigma;
        let ny = y + rng.gauss() * sigma;
        out.push(Sample { x: nx, y: ny, label });
    };
    match ds {
        Dataset::Xor => {
            for _ in 0..n {
                let mut x = rng.range(-1.0, 1.0);
                let mut y = rng.range(-1.0, 1.0);
                // keep a margin around the axes like the TF playground
                x += 0.1 * x.signum();
                y += 0.1 * y.signum();
                let label = if x * y > 0.0 { 1.0 } else { 0.0 };
                push(&mut rng, x * 0.9, y * 0.9, label, &mut out);
            }
        }
        Dataset::Circle => {
            for i in 0..n {
                if i % 2 == 0 {
                    let r = rng.range(0.0, 0.4);
                    let a = rng.range(0.0, 2.0 * PI);
                    push(&mut rng, r * a.cos(), r * a.sin(), 1.0, &mut out);
                } else {
                    let r = rng.range(0.65, 0.95);
                    let a = rng.range(0.0, 2.0 * PI);
                    push(&mut rng, r * a.cos(), r * a.sin(), 0.0, &mut out);
                }
            }
        }
        Dataset::Moons => {
            for i in 0..n {
                let t = rng.range(0.0, PI);
                let (x, y, l) = if i % 2 == 0 {
                    (t.cos(), t.sin(), 1.0)
                } else {
                    (1.0 - t.cos(), 0.5 - t.sin(), 0.0)
                };
                push(&mut rng, (x - 0.5) * 0.78, (y - 0.25) * 0.78, l, &mut out);
            }
        }
        Dataset::Spiral => {
            let half = n / 2;
            for k in 0..2 {
                for i in 0..half {
                    let f = i as f64 / half as f64;
                    let r = f * 0.95;
                    let t = 1.75 * f * 2.0 * PI + k as f64 * PI;
                    push(&mut rng, r * t.sin(), r * t.cos(), k as f64, &mut out);
                }
            }
        }
        Dataset::Gaussians => {
            let s = 0.18 + noise.clamp(0.0, 1.0) * 0.3;
            for i in 0..n {
                let (cx, cy, l) = if i % 2 == 0 { (0.5, 0.5, 1.0) } else { (-0.5, -0.5, 0.0) };
                out.push(Sample { x: cx + rng.gauss() * s, y: cy + rng.gauss() * s, label: l });
            }
        }
    }
    out
}

/// Shuffle deterministically and split into (train, test).
pub fn split(mut data: Vec<Sample>, train_ratio: f64, seed: u64) -> (Vec<Sample>, Vec<Sample>) {
    let mut rng = Rng::new(seed ^ 0xABCD_1234);
    rng.shuffle(&mut data);
    let k = ((data.len() as f64) * train_ratio.clamp(0.1, 0.9)).round() as usize;
    let test = data.split_off(k.min(data.len()));
    (data, test)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_per_seed() {
        for ds in Dataset::ALL {
            let a = generate(ds, 100, 0.1, 7);
            let b = generate(ds, 100, 0.1, 7);
            let c = generate(ds, 100, 0.1, 8);
            assert_eq!(a, b, "{ds:?} must be reproducible");
            assert_ne!(a, c, "{ds:?} must depend on the seed");
            assert!(a.iter().all(|s| s.x.is_finite() && s.y.is_finite()));
        }
    }

    #[test]
    fn both_classes_present() {
        for ds in Dataset::ALL {
            let a = generate(ds, 200, 0.0, 1);
            let ones = a.iter().filter(|s| s.label > 0.5).count();
            assert!(ones > 20 && ones < a.len() - 20, "{ds:?}: {ones}");
        }
    }

    #[test]
    fn split_is_deterministic_and_partitions() {
        let d = generate(Dataset::Xor, 100, 0.0, 3);
        let (a1, b1) = split(d.clone(), 0.5, 3);
        let (a2, b2) = split(d, 0.5, 3);
        assert_eq!(a1, a2);
        assert_eq!(b1, b2);
        assert_eq!(a1.len() + b1.len(), 100);
    }

    #[test]
    fn rng_uniform_in_range() {
        let mut r = Rng::new(1);
        for _ in 0..1000 {
            let u = r.uniform();
            assert!((0.0..1.0).contains(&u));
        }
    }
}
