//! Plain f64 MLP: 2 inputs -> hidden layers -> 1 sigmoid output, BCE loss.
//! All parameters live in one flat vector so optimizers stay trivial.

use super::data::{Rng, Sample};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Activation {
    Tanh,
    Relu,
    Sigmoid,
    LeakyRelu,
}

impl Activation {
    pub const ALL: [Activation; 4] =
        [Activation::Tanh, Activation::Relu, Activation::Sigmoid, Activation::LeakyRelu];

    pub fn label(self) -> &'static str {
        match self {
            Activation::Tanh => "tanh",
            Activation::Relu => "ReLU",
            Activation::Sigmoid => "sigmoid",
            Activation::LeakyRelu => "leaky ReLU",
        }
    }

    pub fn apply(self, z: f64) -> f64 {
        match self {
            Activation::Tanh => z.tanh(),
            Activation::Relu => z.max(0.0),
            Activation::Sigmoid => sigmoid(z),
            Activation::LeakyRelu => {
                if z > 0.0 {
                    z
                } else {
                    0.01 * z
                }
            }
        }
    }

    /// Derivative given pre-activation `z` and activation `a`.
    pub fn deriv(self, z: f64, a: f64) -> f64 {
        match self {
            Activation::Tanh => 1.0 - a * a,
            Activation::Relu => {
                if z > 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Activation::Sigmoid => a * (1.0 - a),
            Activation::LeakyRelu => {
                if z > 0.0 {
                    1.0
                } else {
                    0.01
                }
            }
        }
    }
}

pub fn sigmoid(z: f64) -> f64 {
    if z >= 0.0 {
        1.0 / (1.0 + (-z).exp())
    } else {
        let e = z.exp();
        e / (1.0 + e)
    }
}

/// Per-layer scratch: `z[l]` pre-activations, `a[l]` activations (`a[0]` = input).
#[derive(Clone, Debug)]
pub struct Cache {
    pub z: Vec<Vec<f64>>,
    pub a: Vec<Vec<f64>>,
}

impl Cache {
    pub fn new(sizes: &[usize]) -> Self {
        Self {
            z: sizes.iter().map(|&n| vec![0.0; n]).collect(),
            a: sizes.iter().map(|&n| vec![0.0; n]).collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Mlp {
    pub sizes: Vec<usize>,
    pub act: Activation,
    pub params: Vec<f64>,
    /// (weight offset, bias offset) per layer.
    offs: Vec<(usize, usize)>,
}

impl Mlp {
    /// `hidden` are the neuron counts of the hidden layers (may be empty).
    pub fn new(hidden: &[usize], act: Activation, rng: &mut Rng) -> Self {
        let mut sizes = vec![2];
        sizes.extend(hidden.iter().map(|&h| h.max(1)));
        sizes.push(1);
        let mut offs = Vec::new();
        let mut total = 0;
        for l in 0..sizes.len() - 1 {
            let w = sizes[l] * sizes[l + 1];
            offs.push((total, total + w));
            total += w + sizes[l + 1];
        }
        let mut params = vec![0.0; total];
        for l in 0..sizes.len() - 1 {
            let (nin, nout) = (sizes[l] as f64, sizes[l + 1] as f64);
            let (wo, _) = offs[l];
            let last = l == sizes.len() - 2;
            let he = !last && matches!(act, Activation::Relu | Activation::LeakyRelu);
            for k in 0..sizes[l] * sizes[l + 1] {
                params[wo + k] = if he {
                    rng.gauss() * (2.0 / nin).sqrt()
                } else {
                    let lim = (6.0 / (nin + nout)).sqrt();
                    rng.range(-lim, lim)
                };
            }
        }
        Self { sizes, act, params, offs }
    }

    pub fn layers(&self) -> usize {
        self.sizes.len() - 1
    }

    pub fn weight(&self, l: usize, to: usize, from: usize) -> f64 {
        self.params[self.offs[l].0 + to * self.sizes[l] + from]
    }

    pub fn bias(&self, l: usize, to: usize) -> f64 {
        self.params[self.offs[l].1 + to]
    }

    pub fn new_cache(&self) -> Cache {
        Cache::new(&self.sizes)
    }

    /// Forward pass; returns P(class 1). Fills `c` (needed for backprop / visualisation).
    pub fn forward(&self, x: f64, y: f64, c: &mut Cache) -> f64 {
        c.a[0][0] = x;
        c.a[0][1] = y;
        let nl = self.layers();
        for l in 0..nl {
            let nin = self.sizes[l];
            let (wo, bo) = self.offs[l];
            for j in 0..self.sizes[l + 1] {
                let mut s = self.params[bo + j];
                let row = &self.params[wo + j * nin..wo + (j + 1) * nin];
                for (w, a) in row.iter().zip(&c.a[l]) {
                    s += w * a;
                }
                c.z[l + 1][j] = s;
                c.a[l + 1][j] = if l == nl - 1 { sigmoid(s) } else { self.act.apply(s) };
            }
        }
        c.a[nl][0]
    }

    /// Mean BCE (+ 0.5*l2*|w|^2) over `batch`; writes the mean gradient into `grad`.
    pub fn loss_grad(&self, batch: &[Sample], l2: f64, grad: &mut [f64], c: &mut Cache) -> f64 {
        grad.iter_mut().for_each(|g| *g = 0.0);
        if batch.is_empty() {
            return 0.0;
        }
        let nl = self.layers();
        let mut loss = 0.0;
        let mut delta: Vec<Vec<f64>> = self.sizes.iter().map(|&n| vec![0.0; n]).collect();
        for s in batch {
            let p = self.forward(s.x, s.y, c);
            let z = c.z[nl][0];
            loss += z.max(0.0) - s.label * z + (-z.abs()).exp().ln_1p();
            delta[nl][0] = p - s.label;
            for l in (0..nl).rev() {
                let nin = self.sizes[l];
                let (wo, bo) = self.offs[l];
                for j in 0..self.sizes[l + 1] {
                    let d = delta[l + 1][j];
                    grad[bo + j] += d;
                    for i in 0..nin {
                        grad[wo + j * nin + i] += d * c.a[l][i];
                    }
                }
                if l > 0 {
                    for i in 0..nin {
                        let mut acc = 0.0;
                        for j in 0..self.sizes[l + 1] {
                            acc += self.params[wo + j * nin + i] * delta[l + 1][j];
                        }
                        delta[l][i] = acc * self.act.deriv(c.z[l][i], c.a[l][i]);
                    }
                }
            }
        }
        let inv = 1.0 / batch.len() as f64;
        grad.iter_mut().for_each(|g| *g *= inv);
        loss *= inv;
        if l2 > 0.0 {
            for l in 0..nl {
                let (wo, _) = self.offs[l];
                for k in 0..self.sizes[l] * self.sizes[l + 1] {
                    let w = self.params[wo + k];
                    loss += 0.5 * l2 * w * w;
                    grad[wo + k] += l2 * w;
                }
            }
        }
        loss
    }

    /// (mean BCE, accuracy) without regularisation.
    pub fn evaluate(&self, data: &[Sample], c: &mut Cache) -> (f64, f64) {
        if data.is_empty() {
            return (0.0, 0.0);
        }
        let nl = self.layers();
        let (mut loss, mut ok) = (0.0, 0usize);
        for s in data {
            let p = self.forward(s.x, s.y, c);
            let z = c.z[nl][0];
            loss += z.max(0.0) - s.label * z + (-z.abs()).exp().ln_1p();
            if (p >= 0.5) == (s.label >= 0.5) {
                ok += 1;
            }
        }
        (loss / data.len() as f64, ok as f64 / data.len() as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nn::data::{Dataset, generate};

    fn check(act: Activation, hidden: &[usize]) {
        let mut rng = Rng::new(42);
        let mut net = Mlp::new(hidden, act, &mut rng);
        // make biases non-zero too
        for p in net.params.iter_mut() {
            *p += rng.range(-0.1, 0.1);
        }
        let data = generate(Dataset::Circle, 12, 0.1, 5);
        let l2 = 0.01;
        let mut cache = net.new_cache();
        let mut grad = vec![0.0; net.params.len()];
        net.loss_grad(&data, l2, &mut grad, &mut cache);
        let eps = 1e-6;
        let mut scratch = vec![0.0; net.params.len()];
        for k in 0..net.params.len() {
            let orig = net.params[k];
            net.params[k] = orig + eps;
            let lp = net.loss_grad(&data, l2, &mut scratch, &mut cache);
            net.params[k] = orig - eps;
            let lm = net.loss_grad(&data, l2, &mut scratch, &mut cache);
            net.params[k] = orig;
            let num = (lp - lm) / (2.0 * eps);
            let err = (num - grad[k]).abs() / (1.0 + num.abs().max(grad[k].abs()));
            assert!(err < 1e-5, "{act:?} param {k}: numeric {num} vs backprop {}", grad[k]);
        }
    }

    #[test]
    fn gradient_matches_numeric() {
        check(Activation::Tanh, &[4, 3]);
        check(Activation::Sigmoid, &[3]);
        check(Activation::LeakyRelu, &[5, 4]);
        check(Activation::Relu, &[6]);
        check(Activation::Tanh, &[]);
    }

    #[test]
    fn same_seed_same_init() {
        let a = Mlp::new(&[4], Activation::Tanh, &mut Rng::new(9));
        let b = Mlp::new(&[4], Activation::Tanh, &mut Rng::new(9));
        assert_eq!(a.params, b.params);
    }
}
