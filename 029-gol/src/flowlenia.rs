//! FlowLenia — mass-conserving extension of Lenia
//! (Plantec et al., arXiv:2212.07906).
//!
//! Like Lenia, the affinity map U = G(K * A) is computed, but instead of
//! being added to the state, matter is *moved* along a flow field
//!
//!     F = (1 - alpha) * grad(U) - alpha * grad(A),   alpha = min(A^2, 1)
//!
//! where the negative concentration gradient acts as diffusion in dense
//! regions (the analogue of Lenia's clipping). The state is then advanced
//! by reintegration tracking (Moroz 2020): each cell projects its mass onto
//! a uniform square distribution of side 2*S centred at its displaced
//! position, and every cell collects the overlapping fractions. Total mass
//! is conserved exactly, so states are >= 0 and unbounded.
//!
//! The update needs whole-field passes (convolution, Sobel gradients,
//! redistribution), so this overrides `update_frame` with three rayon
//! passes; the per-cell `update` implements the plain Lenia rule as an
//! unused fallback.
//!
//! Defaults follow the reference implementation (erwanplantec/FlowLenia):
//! dt = 0.2, S = 0.65, alpha = clip((A/C)^2, 1) with C = 1, unnormalized Sobel
//! gradients; the kernel radius is scaled to 9 for the 750x750 grid.

use rand::Rng;
use rayon::prelude::*;

use crate::CACell;

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Cell(pub f32);

const GRID_X: usize = crate::CELLS_X as usize;
const GRID_Y: usize = crate::CELLS_Y as usize;

/// Kernel support radius (scaled down from Lenia's 13).
const R: i64 = 9;
/// Ring centre / width as fractions of R (paper eq. 1).
const RING_A: f32 = 0.5;
const RING_W: f32 = 0.1;
/// Growth mapping (classic Lenia values).
const MU: f32 = 0.26;
const SIGMA: f32 = 0.026;
/// Time step (reference Config default).
const DT: f32 = 0.2;
/// Reintegration-tracking distribution half-width ("temperature").
const S: f32 = 0.65;
/// RT source window half-size; the flow is clamped to MA = DD - S so the
/// window always covers each target distribution.
const DD: i64 = 3;
const MA: f32 = DD as f32 - S;
/// 1 / (4 * S^2): normalizes the uniform target distribution (side 2*S).
const INV_4S2: f32 = 1.0 / (4.0 * S * S);
/// Per-axis overlap is clipped at min(1, 2*S) = 1 (S = 0.65).
const OVERLAP_MAX: f32 = 1.0;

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

/// Growth mapping, as in Lenia.
fn growth(p: f32) -> f32 {
    2.0 * (-((p - MU).powi(2)) / (2.0 * SIGMA * SIGMA)).exp() - 1.0
}

/// Fast integer wrapping — same as main.rs wrap_idxs.
#[inline(always)]
fn wrap_idx(mut x: i64, size: i64) -> usize {
    if x < 0 {
        x += size;
    } else if x >= size {
        x -= size;
    }
    x as usize
}

/// Raw Sobel gradients at (cx, cy) — no /8 normalization, matching the
/// reference implementation (`jsp.signal.convolve2d` with the 3x3 Sobel kernel).
#[inline(always)]
fn sobel(g: &dyn Fn(usize, usize) -> f32, cx: i64, cy: i64) -> (f32, f32) {
    let xm = wrap_idx(cx - 1, GRID_X as i64);
    let xp = wrap_idx(cx + 1, GRID_X as i64);
    let ym = wrap_idx(cy - 1, GRID_Y as i64);
    let yp = wrap_idx(cy + 1, GRID_Y as i64);
    let cyu = cy as usize;
    let gx =
        (g(xp, ym) + 2.0 * g(xp, cyu) + g(xp, yp)) - (g(xm, ym) + 2.0 * g(xm, cyu) + g(xm, yp));
    let gy = (g(xm, yp) + 2.0 * g(cx as usize, yp) + g(xp, yp))
        - (g(xm, ym) + 2.0 * g(cx as usize, ym) + g(xp, ym));
    (gx, gy)
}

impl CACell for Cell {
    fn init(&mut self, rng: &mut rand::prelude::ThreadRng, x: i64, y: i64) {
        // central patch of matter, as in the paper's initial conditions
        let cx = GRID_X as i64 / 2;
        let cy = GRID_Y as i64 / 2;
        self.0 = if (x - cx).abs() <= 20 && (y - cy).abs() <= 20 {
            rng.gen_range(0.0..1.0)
        } else {
            0.0
        };
    }

    fn render(&self) -> sdl2::pixels::Color {
        // states are unbounded (>= 0); sqrt scale keeps dim regions visible
        let v = (self.0.sqrt().min(1.0) * 255.0) as u8;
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
        // Fallback: plain Lenia rule. The real update is the mass-conserving
        // flow in update_frame below.
        let mut p = 0f32;
        for &(dx, dy, w) in KERNEL.iter() {
            p += w * get_cell(x + dx, y + dy).0;
        }
        Cell((self.0 + DT * growth(p)).clamp(0.0, 1.0))
    }

    /// Three passes: affinity map U = G(K * A); flow F and target centres;
    /// reintegration-tracking redistribution of mass along the flow.
    fn update_frame(
        old_state: &[[Cell; GRID_Y]; GRID_X],
        new_state: &mut [[Cell; GRID_Y]; GRID_X],
    ) {
        let mut u: Box<[[f32; GRID_Y]]> = vec![[0f32; GRID_Y]; GRID_X].into_boxed_slice();
        let mut mu_x: Box<[[f32; GRID_Y]]> = vec![[0f32; GRID_Y]; GRID_X].into_boxed_slice();
        let mut mu_y: Box<[[f32; GRID_Y]]> = vec![[0f32; GRID_Y]; GRID_X].into_boxed_slice();

        // Pass 1: affinity map U = G(K * A), parallel over columns.
        u.par_iter_mut().enumerate().for_each(|(cx, col)| {
            let cx64 = cx as i64;
            for cy in 0..GRID_Y {
                let cy64 = cy as i64;
                let mut p = 0f32;
                for &(dx, dy, w) in KERNEL.iter() {
                    p += w * old_state[wrap_idx(cx64 + dx, GRID_X as i64)]
                        [wrap_idx(cy64 + dy, GRID_Y as i64)]
                    .0;
                }
                col[cy] = growth(p);
            }
        });

        // Pass 2: flow F = (1 - a) * grad(U) - a * grad(A) and the displaced
        // target centres mu = pos + clip(dt * F, -MA, MA).
        mu_x.par_iter_mut()
            .zip(mu_y.par_iter_mut())
            .enumerate()
            .for_each(|(cx, (mx_col, my_col))| {
                let cx64 = cx as i64;
                for cy in 0..GRID_Y {
                    let cy64 = cy as i64;
                    let a = old_state[cx][cy].0;
                    let (gux, guy) = sobel(&|x, y| u[x][y], cx64, cy64);
                    let (gax, gay) = sobel(&|x, y| old_state[x][y].0, cx64, cy64);
                    let alpha = (a * a).min(1.0);
                    let f0 = (1.0 - alpha) * gux - alpha * gax;
                    let f1 = (1.0 - alpha) * guy - alpha * gay;
                    // Wrap the target centre into the grid so pass 3 can use
                    // toroidal distances (the grid is a torus, like wrap_idxs).
                    mx_col[cy] =
                        (cx64 as f32 + 0.5 + (DT * f0).clamp(-MA, MA)).rem_euclid(GRID_X as f32);
                    my_col[cy] =
                        (cy64 as f32 + 0.5 + (DT * f1).clamp(-MA, MA)).rem_euclid(GRID_Y as f32);
                }
            });

        // Pass 3: reintegration tracking — gather each destination cell's
        // incoming mass from the sources whose target distributions overlap it.
        new_state
            .par_iter_mut()
            .enumerate()
            .for_each(|(cx, new_col)| {
                let cx64 = cx as i64;
                let mut acc = [0f32; GRID_Y];
                for cy in 0..GRID_Y {
                    let dest_x = cx64 as f32 + 0.5;
                    let dest_y = cy as f32 + 0.5;
                    for dx in -DD..=DD {
                        let sx = wrap_idx(cx64 - dx, GRID_X as i64);
                        for dy in -DD..=DD {
                            let sy = wrap_idx(cy as i64 - dy, GRID_Y as i64);
                            let a = old_state[sx][sy].0;
                            if a == 0.0 {
                                continue;
                            }
                            let dxr = (dest_x - mu_x[sx][sy]).abs();
                            let dxr = dxr.min(GRID_X as f32 - dxr); // toroidal
                            let ox = (S + 0.5 - dxr).clamp(0.0, OVERLAP_MAX);
                            if ox == 0.0 {
                                continue;
                            }
                            let dyr = (dest_y - mu_y[sx][sy]).abs();
                            let dyr = dyr.min(GRID_Y as f32 - dyr); // toroidal
                            let oy = (S + 0.5 - dyr).clamp(0.0, OVERLAP_MAX);
                            if oy == 0.0 {
                                continue;
                            }
                            acc[cy] += a * ox * oy * INV_4S2;
                        }
                    }
                }
                for y in 0..GRID_Y {
                    new_col[y] = Cell(acc[y]);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic pseudo-random grid (xorshift), values in [0, 1), nonzero
    /// only inside a central patch so the flow has real gradients to follow.
    fn blob_grid(seed: u64) -> Box<[[Cell; GRID_Y]; GRID_X]> {
        let mut s = seed | 1;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s as u32) as f32 / 4_294_967_296.0f32
        };
        // create_grid (MaybeUninit) — Box::new would put a 2.25 MB stack
        // temporary in the test thread
        let mut grid = crate::create_grid::<Cell>();
        let cx = GRID_X / 2;
        let cy = GRID_Y / 2;
        for x in cx - 50..cx + 50 {
            for y in cy - 50..cy + 50 {
                grid[x][y] = Cell(next());
            }
        }
        grid
    }

    fn total_mass(grid: &[[Cell; GRID_Y]; GRID_X]) -> f64 {
        grid.iter()
            .map(|col| col.iter().map(|c| c.0 as f64).sum::<f64>())
            .sum()
    }

    #[test]
    fn mass_is_conserved() {
        let old = blob_grid(0x5eed_1337);
        let mut new = crate::create_grid::<Cell>();
        let before = total_mass(&old);
        Cell::update_frame(&old, &mut new);
        let after = total_mass(&new);
        let rel = (after - before).abs() / before;
        assert!(rel < 1e-4, "mass before={before} after={after} rel={rel}");
        // states stay non-negative
        assert!(new.iter().all(|col| col.iter().all(|c| c.0 >= 0.0)));
    }

    #[test]
    fn mass_conserved_over_multiple_frames_and_state_changes() {
        let initial = blob_grid(0x0dd_ba11);
        let mut cur = blob_grid(0x0dd_ba11);
        let mut nxt = Box::new([[Cell(0.0); GRID_Y]; GRID_X]);
        let before = total_mass(&cur);
        for _ in 0..3 {
            Cell::update_frame(&cur, &mut nxt);
            std::mem::swap(&mut cur, &mut nxt);
        }
        let after = total_mass(&cur);
        assert!((after - before).abs() / before < 1e-4);
        // the flow is non-trivial: some cell must have changed noticeably
        let changed = cur
            .iter()
            .flat_map(|col| col.iter())
            .zip(initial.iter().flat_map(|col| col.iter()))
            .any(|(a, b)| (a.0 - b.0).abs() > 1e-3);
        assert!(changed, "state did not change over 3 frames");
    }

    /// A uniform field has zero gradients, so the flow vanishes and the
    /// redistribution must reproduce the field exactly.
    #[test]
    fn uniform_field_is_preserved() {
        let c = 0.7f32;
        let mut old = crate::create_grid::<Cell>();
        for col in old.iter_mut() {
            for cell in col.iter_mut() {
                cell.0 = c;
            }
        }
        let mut new = crate::create_grid::<Cell>();
        Cell::update_frame(&old, &mut new);
        let max_dev = new
            .iter()
            .flat_map(|col| col.iter())
            .map(|cell| (cell.0 - c).abs())
            .fold(0f32, f32::max);
        assert!(max_dev < 1e-4, "max deviation = {max_dev}");
    }
}
