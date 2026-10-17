//! SmoothLife — Rafler's continuous generalization of Conway's Game of Life
//! (arXiv:1111.1567).
//!
//! Cell states are continuous fillings in [0, 1]. Each step integrates the
//! state over an inner disc (radius R_INNER, the "cell") and an outer
//! annulus (R_INNER..R_OUTER, the "neighbourhood"), both with anti-aliased
//! rims, giving two fillings m (inner) and n (outer). A sigmoid transition
//! function s(n, m) in [0, 1] decides birth vs. survival; re-interpreted as
//! a rate of change (paper §4, explicit Euler + clamp):
//!
//!     f' = clamp(f + dt * (2*s(n, m) - 1), 0, 1)
//!
//! Parameters are the paper's "smooth glider" set (fig. 1). The radii are
//! scaled down from the paper's r_i = 7, r_a = 21 (ratio 3 kept) so the
//! 750x750 grid stays interactive; the rule acts on normalized fillings and
//! is scale-free.

use rand::Rng;

use crate::CACell;

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Cell(pub f32);

/// Inner radius of the cell disc (paper: r_i = 7, scaled down).
const R_INNER: f32 = 3.0;
/// Outer radius of the neighbourhood annulus (paper: r_a = 3 * r_i = 21, scaled down).
const R_OUTER: f32 = 9.0;
/// Birth interval [B1, B2] and survival interval [D1, D2] (paper fig. 1).
const B1: f32 = 0.278;
const B2: f32 = 0.365;
const D1: f32 = 0.267;
const D2: f32 = 0.445;
/// Sigmoid widths: ALPHA_N for steps in the outer filling n, ALPHA_M for the
/// cell's own filling m (paper fig. 1).
const ALPHA_N: f32 = 0.028;
const ALPHA_M: f32 = 0.147;
/// Euler time step (SmoothLifeL preset: 0.05).
const DT: f32 = 0.05;
/// Anti-aliasing rim width (paper: b = 1).
const RIM: f32 = 1.0;

/// Anti-aliased disc of radius `r`: (dx, dy, weight) offsets + weight sum.
fn disc_offsets(r: f32) -> (Vec<(i64, i64, f32)>, f32) {
    let mut v = Vec::new();
    let mut wsum = 0f32;
    let rmax = (r + RIM / 2.0) as i64;
    for dx in -rmax..=rmax {
        for dy in -rmax..=rmax {
            let l = ((dx * dx + dy * dy) as f32).sqrt();
            // 1 inside, linear ramp to 0 across the rim (paper §3)
            let w = (r + RIM / 2.0 - l).clamp(0.0, 1.0);
            if w > 0.0 {
                wsum += w;
                v.push((dx, dy, w));
            }
        }
    }
    (v, wsum)
}

/// Anti-aliased annulus [ri, ra]: (dx, dy, weight) offsets + weight sum.
fn annulus_offsets(ri: f32, ra: f32) -> (Vec<(i64, i64, f32)>, f32) {
    let mut v = Vec::new();
    let mut wsum = 0f32;
    let rmax = (ra + RIM / 2.0) as i64;
    for dx in -rmax..=rmax {
        for dy in -rmax..=rmax {
            let l = ((dx * dx + dy * dy) as f32).sqrt();
            // ramp up across the inner rim, ramp down across the outer rim
            let w = (l - ri + RIM / 2.0).clamp(0.0, 1.0) * (ra + RIM / 2.0 - l).clamp(0.0, 1.0);
            if w > 0.0 {
                wsum += w;
                v.push((dx, dy, w));
            }
        }
    }
    (v, wsum)
}

lazy_static::lazy_static! {
    /// Inner-disc (cell) offsets/weights and their sum, for filling m.
    static ref INNER: (Vec<(i64, i64, f32)>, f32) = disc_offsets(R_INNER);
    /// Outer-annulus (neighbourhood) offsets/weights and their sum, for filling n.
    static ref OUTER: (Vec<(i64, i64, f32)>, f32) = annulus_offsets(R_INNER, R_OUTER);
}

/// Paper eq. 3: smooth step around `a` with width `alpha` (steepness 4/alpha).
fn sigmoid1(x: f32, a: f32, alpha: f32) -> f32 {
    1.0 / (1.0 + (-(x - a) * 4.0 / alpha).exp())
}

/// Paper eq. 4: smooth bump over the interval [a, b].
fn sigmoid2(x: f32, a: f32, b: f32, alpha: f32) -> f32 {
    sigmoid1(x, a, alpha) * (1.0 - sigmoid1(x, b, alpha))
}

/// Paper eq. 5: interpolate between x (dead cell) and y (alive cell) based
/// on the cell's own filling m.
fn blend(x: f32, y: f32, m: f32) -> f32 {
    let s = sigmoid1(m, 0.5, ALPHA_M);
    x * (1.0 - s) + y * s
}

/// Paper eq. 6: transition function s_d(n, m) in [0, 1].
fn transition(n: f32, m: f32) -> f32 {
    sigmoid2(n, blend(B1, D1, m), blend(B2, D2, m), ALPHA_N)
}

impl CACell for Cell {
    fn init(&mut self, rng: &mut rand::prelude::ThreadRng, x: i64, y: i64) {
        // Seed structure at the neighbourhood scale, as in the reference
        // implementation's add_speckles: the outer filling n is an average
        // over radius R_OUTER, so per-cell noise averages out below the
        // birth interval and the whole field dies. R_OUTER-sized patches
        // (~25% coverage, intensity ~1) are decided deterministically per
        // patch so all their cells agree.
        let px = x.div_euclid(R_OUTER as i64);
        let py = y.div_euclid(R_OUTER as i64);
        let h = (px as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (py as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        let h = h.rotate_left(17).wrapping_mul(0x2545_F491_4F6C_DD1D);
        *self = Cell(if h % 100 < 25 {
            rng.gen_range(0.9..1.0)
        } else {
            0.0
        });
    }

    fn render(&self) -> sdl2::pixels::Color {
        let v = (self.0 * 255.0) as u8;
        sdl2::pixels::Color::RGB(v, v, v)
    }

    fn activity_delta(&self, other: &Self) -> f64 {
        (self.0 - other.0).abs() as f64
    }

    fn update(
        &self,
        x: i64,
        y: i64,
        get_cell: impl Fn(i64, i64) -> Cell,
        _: &mut rand::prelude::ThreadRng,
    ) -> Cell {
        let mut m_sum = 0f32;
        for &(dx, dy, w) in INNER.0.iter() {
            m_sum += w * get_cell(x + dx, y + dy).0;
        }
        let mut n_sum = 0f32;
        for &(dx, dy, w) in OUTER.0.iter() {
            n_sum += w * get_cell(x + dx, y + dy).0;
        }
        let m = m_sum / INNER.1;
        let n = n_sum / OUTER.1;
        // smooth time-stepping: 2*s_d - 1 is the rate of change (paper §4)
        let rate = 2.0 * transition(n, m) - 1.0;
        Cell((self.0 + DT * rate).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_sums_positive() {
        assert!(INNER.1 > 0.0);
        assert!(OUTER.1 > 0.0);
        assert!(INNER.0.len() < OUTER.0.len());
    }

    /// A uniform field has m = n = c exactly (weights are normalized), so the
    /// update must equal the closed form clamp(c + dt * (2*s_d(c, c) - 1)).
    #[test]
    fn uniform_field_matches_closed_form() {
        let mut rng = rand::thread_rng();
        for &c in &[0.0f32, 0.2, 0.3, 0.5, 0.8, 1.0] {
            let got = CACell::update(&Cell(c), 0, 0, |_, _| Cell(c), &mut rng).0;
            let expected = (c + DT * (2.0 * transition(c, c) - 1.0)).clamp(0.0, 1.0);
            assert!(
                (got - expected).abs() < 1e-4,
                "c={c}: got {got}, expected {expected}"
            );
        }
    }

    /// Fully dead stays dead; a fully alive cell in a fully alive
    /// neighbourhood (n = 1, outside the survival interval) decays.
    #[test]
    fn dead_stays_dead_alive_decays_in_dense_field() {
        let mut rng = rand::thread_rng();
        assert_eq!(
            CACell::update(&Cell(0.0), 0, 0, |_, _| Cell(0.0), &mut rng).0,
            0.0
        );
        let got = CACell::update(&Cell(1.0), 0, 0, |_, _| Cell(1.0), &mut rng).0;
        assert!(got < 1.0);
    }
}
