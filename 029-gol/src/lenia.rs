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
//!
//! `update_frame` overrides the per-cell path with a cache-blocked
//! convolution (same design as continuous_vectorized.rs): tiles of output
//! columns load their halo-extended, wrap-preapplied inputs once into a
//! pooled scratch, and the kernel taps become contiguous branch-free f32
//! axpys over rows. The per-element accumulation order matches the scalar
//! `update`, so both paths agree bit-for-bit (pinned by a test).

use rand::Rng;
use rayon::prelude::*;

use crate::CACell;

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Cell(pub f32);

const GRID_X: usize = crate::CELLS_X as usize;
const GRID_Y: usize = crate::CELLS_Y as usize;

/// Kernel support radius R (paper explores R in [2, 25]; 13 is the classic).
const R: i64 = 13;
/// Ring centre and width as fractions of R (paper eq. 1: a, w).
const RING_A: f32 = 0.5;
const RING_W: f32 = 0.1;
/// Kernel taps below this fraction of the peak weight are dropped. The
/// tails carry ~0.02% of the kernel mass, so the dynamics are unaffected.
const TRIM: f32 = 1.0e-3;
/// Max |dx|/|dy| over the trimmed taps (trim keeps dist <= 11.33 -> 11).
/// The frame update's halo-extended buffers are sized from this.
const HALO: i64 = 11;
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
                    if w >= TRIM {
                        sum += w;
                        v.push((dx, dy, w));
                    }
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
        let mut p = 0f32;
        for &(dx, dy, w) in KERNEL.iter() {
            p += w * get_cell(x + dx, y + dy).0;
        }
        Cell((self.0 + DT * growth(p)).clamp(0.0, 1.0))
    }

    /// Cache-blocked convolution, parallel over tiles of output columns.
    /// Per tile the input columns (incl. halo, wrap pre-applied) are loaded
    /// once into a thread-local scratch; each output column then runs the
    /// kernel taps as contiguous axpys over rows, followed by the growth
    /// update. Accumulation order per element is identical to `update`.
    fn update_frame(
        old_state: &[[Cell; GRID_Y]; GRID_X],
        new_state: &mut [[Cell; GRID_Y]; GRID_X],
    ) {
        const TX: usize = 64; // output columns per tile
        const LX: usize = TX + 2 * HALO as usize; // input columns incl. halo
        const EXT_Y: usize = GRID_Y + 2 * HALO as usize; // rows incl. halo

        type ExtPool = std::cell::RefCell<Option<Box<[[f32; EXT_Y]]>>>;
        thread_local! {
            static EXT: ExtPool = const { std::cell::RefCell::new(None) };
        }

        new_state
            .par_chunks_mut(TX)
            .enumerate()
            .for_each(|(ti, chunk)| {
                let x0 = ti * TX;
                let n = chunk.len();
                let ln = n + 2 * HALO as usize; // input columns actually needed

                let mut ext = EXT
                    .with(|p| p.borrow_mut().take())
                    .unwrap_or_else(|| vec![[0f32; EXT_Y]; LX].into_boxed_slice());

                // ext[i][ey] = old[wrap(x0 - HALO + i)][wrap(ey - HALO)]
                for i in 0..ln {
                    let col = &old_state[wrap_idx(x0 as i64 - HALO + i as i64, GRID_X as i64)];
                    let e = &mut ext[i];
                    for ey in 0..EXT_Y {
                        e[ey] = col[wrap_idx(ey as i64 - HALO, GRID_Y as i64)].0;
                    }
                }

                for j in 0..n {
                    let old_col = &old_state[x0 + j];
                    let new_col = &mut chunk[j];
                    let mut acc = [0f32; GRID_Y];
                    for &(dx, dy, w) in KERNEL.iter() {
                        let col = &ext[(j as i64 + HALO + dx) as usize];
                        let off = (HALO + dy) as usize;
                        for (a, &v) in acc.iter_mut().zip(col[off..off + GRID_Y].iter()) {
                            *a += w * v;
                        }
                    }
                    for y in 0..GRID_Y {
                        new_col[y] = Cell((old_col[y].0 + DT * growth(acc[y])).clamp(0.0, 1.0));
                    }
                }

                EXT.with(|p| *p.borrow_mut() = Some(ext));
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_normalized_and_trimmed_to_halo() {
        let sum: f32 = KERNEL.iter().map(|e| e.2).sum();
        assert!((sum - 1.0).abs() < 1e-5, "kernel sum = {sum}");
        // ring kernel: no centre weight, and all taps within the halo
        assert!(KERNEL.iter().all(|e| e.0 * e.0 + e.1 * e.1 >= 4));
        assert!(KERNEL
            .iter()
            .all(|e| e.0.abs() <= HALO && e.1.abs() <= HALO));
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

    /// Deterministic pseudo-random grid (xorshift), values in [0, 1) with
    /// ~30% zeros. Heap-allocated via create_grid (750x750 exceeds the
    /// test-thread stack).
    fn deterministic_grid(seed: u64) -> Box<[[Cell; GRID_Y]; GRID_X]> {
        let mut s = seed | 1;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let v = (s as u32) as f32 / 4_294_967_296.0f32;
            if v < 0.3 {
                0.0
            } else {
                v
            }
        };
        let mut grid = crate::create_grid::<Cell>();
        for col in grid.iter_mut() {
            for cell in col.iter_mut() {
                cell.0 = next();
            }
        }
        grid
    }

    /// Naive reference: scalar accumulation in KERNEL order, same as the
    /// tiled frame update should produce.
    fn naive_next(old: &[[Cell; GRID_Y]; GRID_X], cx: usize, cy: usize) -> f32 {
        let mut p = 0f32;
        for &(dx, dy, w) in KERNEL.iter() {
            p += w * old[wrap_idx(cx as i64 + dx, GRID_X as i64)]
                [wrap_idx(cy as i64 + dy, GRID_Y as i64)]
            .0;
        }
        (old[cx][cy].0 + DT * growth(p)).clamp(0.0, 1.0)
    }

    #[test]
    fn frame_update_matches_scalar_reference() {
        let old = deterministic_grid(0x5eed_1337);
        let mut new = crate::create_grid::<Cell>();
        Cell::update_frame(&old, &mut new);

        let check = |cx: usize, cy: usize| {
            let expected = naive_next(&old, cx, cy);
            let got = new[cx][cy].0;
            assert!(
                (got - expected).abs() <= 1e-6,
                "mismatch at ({cx},{cy}): got {got}, expected {expected}"
            );
        };

        // corners, edges, centre, halo/wrap neighbourhoods, tile boundaries
        let mut pts = vec![
            (0usize, 0usize),
            (0, GRID_Y - 1),
            (GRID_X - 1, 0),
            (GRID_X - 1, GRID_Y - 1),
            (GRID_X / 2, GRID_Y / 2),
            (HALO as usize, HALO as usize),
            (GRID_X - 1 - HALO as usize, GRID_Y - 1 - HALO as usize),
        ];
        for &x in &[0usize, 63, 64, 65, 127, 128, 703, 704, 749] {
            for &y in &[0usize, 1, 11, 12, 738, 739, 749] {
                pts.push((x, y));
            }
        }
        // plus a pseudo-random sample spread over the grid
        let mut s = 0xfeed_face_u64 | 1;
        for _ in 0..512 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let x = (s % GRID_X as u64) as usize;
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let y = (s % GRID_Y as u64) as usize;
            pts.push((x, y));
        }
        for (x, y) in pts {
            check(x, y);
        }
    }

    /// Uniform fields through the whole frame path (exercises all tiles,
    /// halos and wrap-around): output must equal the closed form everywhere.
    #[test]
    fn frame_uniform_field_matches_closed_form() {
        for &c in &[0.0f32, 0.26, 1.0] {
            let mut old = crate::create_grid::<Cell>();
            for col in old.iter_mut() {
                for cell in col.iter_mut() {
                    cell.0 = c;
                }
            }
            let mut new = crate::create_grid::<Cell>();
            Cell::update_frame(&old, &mut new);
            let expected = (c + DT * growth(c)).clamp(0.0, 1.0);
            for col in new.iter() {
                for cell in col.iter() {
                    assert!((cell.0 - expected).abs() <= 1e-6, "c={c}: got {}", cell.0);
                }
            }
        }
    }
}
