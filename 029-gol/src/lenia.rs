//! Lenia — Chan's continuous generalization of Conway's Game of Life
//! (arXiv:1812.05433, "Lenia — Biology of Artificial Life").
//!
//! States A are continuous in [0, 1]. Each step computes the potential
//! U = K * A (convolution with a kernel normalized to unit sum, so U is a
//! weighted average of the neighbourhood), maps it through the growth
//! function G (a Gaussian bump scaled to [-1, 1]) and integrates:
//!
//!     A' = clip(A + dt * G(U), 0, 1)
//!
//! Defaults: a single Gaussian-ring kernel (paper eq. 1 with one ring) and
//! the classic growth mapping mu = 0.26, sigma = 0.026.

use rand::Rng;

use crate::CACell;

#[derive(Clone, Copy, Default)]
pub struct Cell(pub f32);

/// Kernel support radius R (paper explores R in [2, 25]; 13 is the classic).
const R: i64 = 13;
/// Ring centre and width as fractions of R (paper eq. 1: a, w).
const RING_A: f32 = 0.5;
const RING_W: f32 = 0.1;
/// Growth mapping G(p) = 2*exp(-(p-mu)^2 / (2*sigma^2)) - 1 (classic values).
const MU: f32 = 0.26;
const SIGMA: f32 = 0.026;
/// Time step.
const DT: f32 = 0.1;

lazy_static::lazy_static! {
    /// Gaussian-ring kernel as (dx, dy, weight) offsets, normalized to sum 1.
    static ref KERNEL: Vec<(i64, i64, f32)> = {
        let mut v = Vec::new();
        let mut sum = 0f32;
        for dx in -R..=R {
            for dy in -R..=R {
                let dist = ((dx * dx + dy * dy) as f32).sqrt();
                if dist <= R as f32 {
                    let w = (-((dist / R as f32 - RING_A).powi(2)) / (2.0 * RING_W * RING_W)).exp();
                    sum += w;
                    v.push((dx, dy, w));
                }
            }
        }
        for e in v.iter_mut() {
            e.2 /= sum;
        }
        v
    };
}

/// Growth mapping (paper eq. 2; `bell` in the FlowLenia reference utils).
fn growth(p: f32) -> f32 {
    2.0 * (-((p - MU).powi(2)) / (2.0 * SIGMA * SIGMA)).exp() - 1.0
}

impl CACell for Cell {
    fn init(&mut self, rng: &mut rand::prelude::ThreadRng, _x: i64, _y: i64) {
        // sparse soup with mean filling near mu, where growth peaks
        self.0 = if rng.gen_bool(0.45) {
            rng.gen_range(0.0..1.0)
        } else {
            0.0
        };
    }

    fn render(&self) -> sdl2::pixels::Color {
        let v = (self.0 * 255.0) as u8;
        sdl2::pixels::Color::RGB(v, v, v)
    }

    fn update(
        &self,
        x: i64,
        y: i64,
        get_cell: impl Fn(i64, i64) -> Cell,
        _: &mut rand::prelude::ThreadRng,
    ) -> Cell {
        let mut p = 0f32;
        for &(dx, dy, w) in KERNEL.iter() {
            p += w * get_cell(x + dx, y + dy).0;
        }
        Cell((self.0 + DT * growth(p)).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_normalized() {
        let sum: f32 = KERNEL.iter().map(|e| e.2).sum();
        assert!((sum - 1.0).abs() < 1e-5, "kernel sum = {sum}");
        // ring kernel: the centre of the disc carries (almost) no weight
        let centre = KERNEL.iter().find(|e| e.0 == 0 && e.1 == 0).unwrap().2;
        assert!(centre < 1e-4, "centre weight = {centre}");
    }

    /// A uniform field has potential p = c exactly (kernel sums to 1).
    #[test]
    fn uniform_field_matches_closed_form() {
        let mut rng = rand::thread_rng();
        for &c in &[0.0f32, 0.26, 0.5, 1.0] {
            let got = CACell::update(&Cell(c), 0, 0, |_, _| Cell(c), &mut rng).0;
            let expected = (c + DT * growth(c)).clamp(0.0, 1.0);
            assert!(
                (got - expected).abs() < 1e-4,
                "c={c}: got {got}, expected {expected}"
            );
        }
        // growth peaks at p = mu: G(0.26) = 1
        assert!((growth(0.26) - 1.0).abs() < 1e-6);
        // empty neighbourhood decays: G(0) ~= -1
        assert!(growth(0.0) < -0.99);
    }
}
