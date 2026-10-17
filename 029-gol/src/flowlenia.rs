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
//! unused fallback. The affinity convolution is cache-blocked like
//! lenia.rs (tiled, wrap-preapplied pooled scratch, branch-free axpy taps),
//! and matter is seeded in patches spread over the whole world so activity
//! happens everywhere (a single central patch confines everything to the
//! centre, since conserved mass can never spread beyond its seeds).
//!
//! Defaults follow the reference implementation (erwanplantec/FlowLenia):
//! dt = 0.2, S = 0.65, alpha = clip((A/C)^2, 1) with C = 1, unnormalized Sobel
//! gradients; the kernel radius is scaled to 9 for the 750x750 grid.

use rand::Rng;
use rayon::prelude::*;
use std::simd::prelude::*;

use crate::CACell;

#[derive(Clone, Copy, Default, PartialEq)]
#[repr(transparent)]
pub struct Cell(pub f32);

const GRID_X: usize = crate::CELLS_X as usize;
const GRID_Y: usize = crate::CELLS_Y as usize;

/// Kernel support radius (scaled down from Lenia's 13).
const R: i64 = 9;
/// Ring centre / width as fractions of R (paper eq. 1).
const RING_A: f32 = 0.5;
const RING_W: f32 = 0.1;
/// Kernel taps below this fraction of the peak weight are dropped (~0.02%
/// of the kernel mass).
const TRIM: f32 = 1.0e-3;
/// Max |dx|/|dy| over the trimmed taps (trim keeps dist <= 7.85 -> 7).
/// The affinity pass's halo-extended buffers are sized from this.
const HALO: i64 = 7;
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
/// SIMD width for the RT gather (aarch64 NEON: 4 f32 lanes).
const LANES: usize = 4;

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

/// Occupancy-map block size (cells). Must be at least as wide as the widest
/// window consulted (2*HALO + 1 = 15 for the affinity kernel, 2*DD + 1 = 7
/// for the RT gather) so any window spans at most 2 blocks per axis.
const BS: usize = 16;
const BX: usize = GRID_X.div_ceil(BS);
const BY: usize = GRID_Y.div_ceil(BS);

/// 16x16-block occupancy: nonzero where a block contains any nonzero cell.
/// Drives the exact empty-region skips in the affinity pass and the RT
/// gather (skipped regions are provably all-zero, so results are identical).
fn build_occupancy(old_state: &[[Cell; GRID_Y]; GRID_X]) -> Box<[[u8; BY]]> {
    let mut occ: Box<[[u8; BY]]> = vec![[0u8; BY]; BX].into_boxed_slice();
    occ.par_iter_mut().enumerate().for_each(|(bx, bcol)| {
        for by in 0..BY {
            let x0 = bx * BS;
            let x1 = (x0 + BS).min(GRID_X);
            let y0 = by * BS;
            let y1 = (y0 + BS).min(GRID_Y);
            let mut any = false;
            'blk: for x in x0..x1 {
                for cell in old_state[x][y0..y1].iter() {
                    if cell.0 != 0.0 {
                        any = true;
                        break 'blk;
                    }
                }
            }
            bcol[by] = any as u8;
        }
    });
    occ
}

/// True if any occupancy block intersecting the axis-aligned window
/// [cx - rx, cx + rx] x [cy - ry, cy + ry] is occupied. The window span
/// (2*rx + 1, 2*ry + 1) must be <= BS, so the 2x2 block corners checked
/// here cover it.
#[inline(always)]
fn window_occ(occ: &[[u8; BY]], cx: i64, cy: i64, rx: i64, ry: i64) -> bool {
    let bx0 = (cx - rx).rem_euclid(GRID_X as i64) as usize / BS;
    let bx1 = (cx + rx).rem_euclid(GRID_X as i64) as usize / BS;
    let by0 = (cy - ry).rem_euclid(GRID_Y as i64) as usize / BS;
    let by1 = (cy + ry).rem_euclid(GRID_Y as i64) as usize / BS;
    (occ[bx0][by0] | occ[bx1][by0] | occ[bx0][by1] | occ[bx1][by1]) != 0
}

/// Raw Sobel gradients at (cx, cy) — no /8 normalization, matching the
/// reference implementation (`jsp.signal.convolve2d` with the 3x3 Sobel kernel).
#[inline(always)]
fn sobel(g: impl Fn(usize, usize) -> f32, cx: i64, cy: i64) -> (f32, f32) {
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

/// Pass 1: affinity map U = G(K * A). Cache-blocked over column tiles, same
/// design as lenia.rs: per tile the input columns (incl. halo, wrap
/// pre-applied) are loaded once into a pooled scratch, then the kernel taps
/// run as contiguous branch-free axpys over rows. Accumulation order per
/// element matches the scalar `update`, so U is bit-for-bit identical.
/// Row bands whose whole kernel window is empty (per the occupancy map) are
/// skipped — exactly, since their potential is 0.
fn affinity_pass(old_state: &[[Cell; GRID_Y]; GRID_X], u: &mut [[f32; GRID_Y]], occ: &[[u8; BY]]) {
    const TX: usize = 64; // output columns per tile
    const LX: usize = TX + 2 * HALO as usize; // input columns incl. halo
    const EXT_Y: usize = GRID_Y + 2 * HALO as usize; // rows incl. halo

    type ExtPool = std::cell::RefCell<Option<Box<[[f32; EXT_Y]]>>>;
    thread_local! {
        static EXT: ExtPool = const { std::cell::RefCell::new(None) };
    }

    u.par_chunks_mut(TX).enumerate().for_each(|(ti, chunk)| {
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
            let x = (x0 + j) as i64;
            let ucol = &mut chunk[j];
            let mut acc = [0f32; GRID_Y];
            // Run the taps only over row bands whose kernel window contains
            // any matter (window_occ is conservative, so this is exact).
            let mut y = 0;
            while y < GRID_Y {
                if !window_occ(occ, x, y as i64, HALO, HALO) {
                    y += 1;
                    continue;
                }
                let y0 = y;
                while y < GRID_Y && window_occ(occ, x, y as i64, HALO, HALO) {
                    y += 1;
                }
                let y1 = y; // exclusive
                for &(dx, dy, w) in KERNEL.iter() {
                    let col = &ext[(j as i64 + HALO + dx) as usize];
                    let off = (HALO + dy) as usize;
                    for (a, &v) in acc[y0..y1].iter_mut().zip(col[off + y0..off + y1].iter()) {
                        *a += w * v;
                    }
                }
            }
            for y in 0..GRID_Y {
                // growth(0) == -1.0 exactly in f32; skip the exp for the
                // (many) cells with an all-zero neighbourhood
                ucol[y] = if acc[y] == 0.0 { -1.0 } else { growth(acc[y]) };
            }
        }

        EXT.with(|p| *p.borrow_mut() = Some(ext));
    });
}

/// Scalar reintegration-tracking gather for a single destination row — used
/// for the rows near the vertical wrap seam, where the source index wraps.
/// Same math and tap order as the SIMD main path.
#[inline(always)]
fn gather_row(
    old_state: &[[Cell; GRID_Y]; GRID_X],
    mu_x: &[[f32; GRID_Y]],
    mu_y: &[[f32; GRID_Y]],
    acc: &mut [f32; GRID_Y],
    cx64: i64,
    cy: i64,
) {
    let dest_x = cx64 as f32 + 0.5;
    let dest_y = cy as f32 + 0.5;
    for dx in -DD..=DD {
        let sx = wrap_idx(cx64 - dx, GRID_X as i64);
        for dy in -DD..=DD {
            let sy = wrap_idx(cy - dy, GRID_Y as i64);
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
            acc[cy as usize] += a * ox * oy * INV_4S2;
        }
    }
}

impl CACell for Cell {
    fn init(&mut self, rng: &mut rand::prelude::ThreadRng, x: i64, y: i64) {
        // Seed matter in patches spread over the whole world (the paper's
        // central patch, but everywhere) so creatures form across the grid
        // instead of only in the centre; mass is conserved, so nothing can
        // ever appear outside the seeds. Patches are decided
        // deterministically per patch via a coordinate hash.
        const PATCH: i64 = 32;
        let px = x.div_euclid(PATCH);
        let py = y.div_euclid(PATCH);
        let h = (px as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (py as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        let h = h.rotate_left(17).wrapping_mul(0x2545_F491_4F6C_DD1D);
        *self = if h % 1000 < 120 {
            Cell(rng.gen_range(0.0..1.0))
        } else {
            Cell(0.0)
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

        // Pass 0: block occupancy (drives the exact empty-region skips).
        let occ = build_occupancy(old_state);

        // Pass 1: affinity map U = G(K * A).
        affinity_pass(old_state, &mut u, &occ);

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
                    // mu is only read for non-empty sources (pass 3 skips
                    // a == 0), so empty cells need no flow computed
                    if a == 0.0 {
                        continue;
                    }
                    let (gux, guy) = sobel(|x, y| u[x][y], cx64, cy64);
                    let (gax, gay) = sobel(|x, y| old_state[x][y].0, cx64, cy64);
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
        // incoming mass from the sources whose target distributions overlap
        // it. The main row band runs 4-wide branch-free SIMD; the rows near
        // the vertical wrap seam run the scalar path. Per-destination-row
        // occupancy skips are exact (an empty source window cannot deliver).
        new_state
            .par_iter_mut()
            .enumerate()
            .for_each(|(cx, new_col)| {
                let cx64 = cx as i64;
                let dest_x = cx64 as f32 + 0.5;
                let mut acc = [0f32; GRID_Y];

                // per-destination-row "any matter in the source window" flags
                let mut active = [false; GRID_Y];
                for cy in 0..GRID_Y {
                    active[cy] = window_occ(&occ, cx64, cy as i64, DD, DD);
                }

                let main0 = DD as usize;
                let main1 = GRID_Y - DD as usize; // exclusive
                let mut cy0 = main0;
                while cy0 + LANES <= main1 {
                    if !active[cy0] && !active[cy0 + 1] && !active[cy0 + 2] && !active[cy0 + 3] {
                        cy0 += LANES;
                        continue;
                    }
                    let dest_y = f32x4::from_array([
                        cy0 as f32 + 0.5,
                        cy0 as f32 + 1.5,
                        cy0 as f32 + 2.5,
                        cy0 as f32 + 3.5,
                    ]);
                    for dx in -DD..=DD {
                        let sx = wrap_idx(cx64 - dx, GRID_X as i64);
                        // SAFETY: Cell is #[repr(transparent)] over f32.
                        let a_raw: &[f32] = unsafe {
                            std::slice::from_raw_parts(old_state[sx].as_ptr() as *const f32, GRID_Y)
                        };
                        let mx_col = &mu_x[sx];
                        let my_col = &mu_y[sx];
                        for dy in -DD..=DD {
                            let sy = (cy0 as i64 - dy) as usize; // main band: no wrap
                            let a = f32x4::from_slice(&a_raw[sy..sy + LANES]);
                            let mx = f32x4::from_slice(&mx_col[sy..sy + LANES]);
                            let my = f32x4::from_slice(&my_col[sy..sy + LANES]);
                            let dxr = (f32x4::splat(dest_x) - mx).abs();
                            let dxr = dxr.simd_min(f32x4::splat(GRID_X as f32) - dxr);
                            let ox = (f32x4::splat(S + 0.5) - dxr)
                                .simd_max(f32x4::splat(0.0))
                                .simd_min(f32x4::splat(OVERLAP_MAX));
                            let dyr = (dest_y - my).abs();
                            let dyr = dyr.simd_min(f32x4::splat(GRID_Y as f32) - dyr);
                            let oy = (f32x4::splat(S + 0.5) - dyr)
                                .simd_max(f32x4::splat(0.0))
                                .simd_min(f32x4::splat(OVERLAP_MAX));
                            let mut v = f32x4::from_slice(&acc[cy0..cy0 + LANES]);
                            v += a * ox * oy * f32x4::splat(INV_4S2);
                            v.copy_to_slice(&mut acc[cy0..cy0 + LANES]);
                        }
                    }
                    cy0 += LANES;
                }

                // rows near the vertical wrap seam: scalar path with wrapping
                for cy in 0..main0 {
                    gather_row(old_state, &mu_x, &mu_y, &mut acc, cx64, cy as i64);
                }
                for cy in main1..GRID_Y {
                    gather_row(old_state, &mu_x, &mu_y, &mut acc, cx64, cy as i64);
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

    #[test]
    fn kernel_normalized_and_trimmed_to_halo() {
        let sum: f32 = KERNEL.iter().map(|e| e.2).sum();
        assert!((sum - 1.0).abs() < 1e-5, "kernel sum = {sum}");
        // ring kernel: the centre is empty; the closest surviving tap is at
        // dist sqrt(2) (trim keeps dist >= ~1.16 for R = 9)
        assert!(KERNEL.iter().all(|e| e.0 * e.0 + e.1 * e.1 >= 2));
        assert!(KERNEL
            .iter()
            .all(|e| e.0.abs() <= HALO && e.1.abs() <= HALO));
    }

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
        let mut nxt = crate::create_grid::<Cell>();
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

    /// The tiled affinity pass must agree with the naive scalar convolution
    /// (same tap order, so bit-for-bit).
    #[test]
    fn affinity_pass_matches_naive() {
        let old = blob_grid(0x5eed_1337);
        let occ = build_occupancy(&old);
        let mut u = vec![[0f32; GRID_Y]; GRID_X].into_boxed_slice();
        affinity_pass(&old, &mut u, &occ);

        let check = |cx: usize, cy: usize| {
            let mut p = 0f32;
            for &(dx, dy, w) in KERNEL.iter() {
                p += w * old[wrap_idx(cx as i64 + dx, GRID_X as i64)]
                    [wrap_idx(cy as i64 + dy, GRID_Y as i64)]
                .0;
            }
            let expected = growth(p);
            let got = u[cx][cy];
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
            for &y in &[0usize, 1, 7, 8, 742, 743, 749] {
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

    /// Full-frame reference: naive scalar convolution + flow + RT gather for
    /// sampled cells vs the tiled/SIMD update_frame. Same math and tap order
    /// throughout, so results must match tightly. The sample points include
    /// the scalar seam rows (0..DD / GRID_Y-DD..GRID_Y) and SIMD chunk
    /// boundaries, plus a pseudo-random spread.
    #[test]
    fn frame_update_matches_naive_reference() {
        let old = blob_grid(0x0dd_ba11);
        let mut new = crate::create_grid::<Cell>();
        Cell::update_frame(&old, &mut new);

        let naive_u = |x: usize, y: usize| -> f32 {
            let mut p = 0f32;
            for &(dx, dy, w) in KERNEL.iter() {
                p += w * old[wrap_idx(x as i64 + dx, GRID_X as i64)]
                    [wrap_idx(y as i64 + dy, GRID_Y as i64)]
                .0;
            }
            growth(p)
        };
        let sobel_ref = |g: &dyn Fn(usize, usize) -> f32, cx: usize, cy: usize| -> (f32, f32) {
            let xm = wrap_idx(cx as i64 - 1, GRID_X as i64);
            let xp = wrap_idx(cx as i64 + 1, GRID_X as i64);
            let ym = wrap_idx(cy as i64 - 1, GRID_Y as i64);
            let yp = wrap_idx(cy as i64 + 1, GRID_Y as i64);
            let gx = (g(xp, ym) + 2.0 * g(xp, cy) + g(xp, yp))
                - (g(xm, ym) + 2.0 * g(xm, cy) + g(xm, yp));
            let gy = (g(xm, yp) + 2.0 * g(cx, yp) + g(xp, yp))
                - (g(xm, ym) + 2.0 * g(cx, ym) + g(xp, ym));
            (gx, gy)
        };
        let expected_dest = |cx: usize, cy: usize| -> f32 {
            let dest_x = cx as f32 + 0.5;
            let dest_y = cy as f32 + 0.5;
            let mut acc = 0f32;
            for dx in -DD..=DD {
                let sx = wrap_idx(cx as i64 - dx, GRID_X as i64);
                for dy in -DD..=DD {
                    let sy = wrap_idx(cy as i64 - dy, GRID_Y as i64);
                    let a = old[sx][sy].0;
                    if a == 0.0 {
                        continue;
                    }
                    let (gux, guy) = sobel_ref(&|x, y| naive_u(x, y), sx, sy);
                    let (gax, gay) = sobel_ref(&|x, y| old[x][y].0, sx, sy);
                    let alpha = (a * a).min(1.0);
                    let f0 = (1.0 - alpha) * gux - alpha * gax;
                    let f1 = (1.0 - alpha) * guy - alpha * gay;
                    let mx = (sx as f32 + 0.5 + (DT * f0).clamp(-MA, MA)).rem_euclid(GRID_X as f32);
                    let my = (sy as f32 + 0.5 + (DT * f1).clamp(-MA, MA)).rem_euclid(GRID_Y as f32);
                    let dxr = (dest_x - mx).abs();
                    let dxr = dxr.min(GRID_X as f32 - dxr);
                    let ox = (S + 0.5 - dxr).clamp(0.0, OVERLAP_MAX);
                    if ox == 0.0 {
                        continue;
                    }
                    let dyr = (dest_y - my).abs();
                    let dyr = dyr.min(GRID_Y as f32 - dyr);
                    let oy = (S + 0.5 - dyr).clamp(0.0, OVERLAP_MAX);
                    if oy == 0.0 {
                        continue;
                    }
                    acc += a * ox * oy * INV_4S2;
                }
            }
            acc
        };

        let mut pts = vec![
            (0usize, 0usize),
            (0, 1),
            (0, 2),
            (0, 3),
            (0, 7),
            (749, 747),
            (749, 748),
            (749, 749),
            (0, 749),
            (749, 0),
            (GRID_X / 2, GRID_Y / 2),
        ];
        for &x in &[0usize, 63, 64, 65, 374, 375, 703, 704, 749] {
            for &y in &[0usize, 1, 3, 7, 743, 747, 748, 749] {
                pts.push((x, y));
            }
        }
        let mut s = 0xbeef_cafe_u64 | 1;
        for _ in 0..64 {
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
            let expected = expected_dest(x, y);
            let got = new[x][y].0;
            assert!(
                (got - expected).abs() <= 1e-6,
                "mismatch at ({x},{y}): got {got}, expected {expected}"
            );
        }
    }
}
