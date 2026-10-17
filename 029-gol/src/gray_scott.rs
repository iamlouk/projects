//! Gray–Scott reaction–diffusion (Pearson 1993; Karl Sims' formulation).
//!
//! Two chemical channels per cell: U (substrate, fed at rate F) and V
//! (catalyst, removed at rate k). V converts U via the U*V^2 reaction and
//! both diffuse, U twice as fast as V:
//!
//!     U' = U + dt * (DA*lap(U) - U*V^2 + F*(1 - U))
//!     V' = V + dt * (DB*lap(V) + U*V^2 - (F + k)*V)
//!
//! The Laplacian is the isotropic 9-point stencil (0.2 orthogonal, 0.05
//! diagonal, -1 center), dt = 1, DA = 1, DB = 0.5 (Sims). Depending on
//! (F, k) the system produces spots that divide like mitosis, crawling
//! solitons, growing coral, worms, labyrinths and waves.
//!
//! Gray–Scott patterns and their (F, k) settings (Sims' scheme):
//!   chaos (0.026, 0.051) — never settles; worms (0.078, 0.061);
//!   waves (0.014, 0.054) — never settle; mitosis (0.0367, 0.0649);
//!   coral (0.0545, 0.062); spots (0.03, 0.062); labyrinth (0.029, 0.057);
//!   fingerprint (0.037, 0.06); holes (0.039, 0.058); U-skate (0.062, 0.0609).
//! The default is the chaos regime, which keeps moving forever — jamming
//! regimes like U-skate freeze once their blobs touch.
//!
//! Gray–Scott patterns evolve over hundreds of Euler steps, so one step
//! per displayed frame looks static: `update_frame` advances SUBSTEPS
//! steps per frame, ping-ponging between two pooled scratch grids.

use rand::Rng;
use rayon::prelude::*;
use std::sync::Mutex;

use crate::CACell;

const GRID_X: usize = crate::CELLS_X as usize;
const GRID_Y: usize = crate::CELLS_Y as usize;

/// Two channels per cell: (U, V).
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Cell(pub f32, pub f32);

/// Feed rate F (chaos regime — never settles).
const FEED: f32 = 0.026;
/// Kill rate k (chaos regime).
const KILL: f32 = 0.051;
/// Diffusion rates (Sims: DB = DA / 2).
const DA: f32 = 1.0;
const DB: f32 = 0.5;
/// Euler time step (Sims).
const DT: f32 = 1.0;
/// Euler steps per displayed frame: U-skate gliders creep a few cells per
/// hundred steps, so one step per frame looks static at 60 FPS.
const SUBSTEPS: usize = 10;

/// Ping-pong scratch for multi-step frames.
type Scratch = (Box<[[Cell; GRID_Y]]>, Box<[[Cell; GRID_Y]]>);

/// One reaction step given the two Laplacians — shared by the per-cell
/// `update` and the frame path so their arithmetic is identical.
#[inline(always)]
fn react(u: f32, v: f32, lap_u: f32, lap_v: f32) -> (f32, f32) {
    let uvv = u * v * v;
    let u2 = u + DT * (DA * lap_u - uvv + FEED * (1.0 - u));
    let v2 = v + DT * (DB * lap_v + uvv - (FEED + KILL) * v);
    (u2.clamp(0.0, 1.0), v2.clamp(0.0, 1.0))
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

/// One full Euler step over the grid, parallel over columns.
fn step_grid(old: &[[Cell; GRID_Y]], new: &mut [[Cell; GRID_Y]]) {
    new.par_iter_mut().enumerate().for_each(|(cx, col)| {
        let cx64 = cx as i64;
        let xm = wrap_idx(cx64 - 1, GRID_X as i64);
        let xp = wrap_idx(cx64 + 1, GRID_X as i64);
        for cy in 0..GRID_Y {
            let cy64 = cy as i64;
            let ym = wrap_idx(cy64 - 1, GRID_Y as i64);
            let yp = wrap_idx(cy64 + 1, GRID_Y as i64);
            // isotropic 9-point Laplacian: 0.2 orthogonal, 0.05 diagonal.
            // Term order matches the per-cell `update` under the harness's
            // update_row convention.
            let lap_u = 0.2 * (old[xm][cy].0 + old[xp][cy].0 + old[cx][ym].0 + old[cx][yp].0)
                + 0.05 * (old[xm][yp].0 + old[xm][ym].0 + old[xp][yp].0 + old[xp][ym].0)
                - old[cx][cy].0;
            let lap_v = 0.2 * (old[xm][cy].1 + old[xp][cy].1 + old[cx][ym].1 + old[cx][yp].1)
                + 0.05 * (old[xm][yp].1 + old[xm][ym].1 + old[xp][yp].1 + old[xp][ym].1)
                - old[cx][cy].1;
            let (u2, v2) = react(old[cx][cy].0, old[cx][cy].1, lap_u, lap_v);
            col[cy] = Cell(u2, v2);
        }
    });
}

/// Advance `steps` Euler steps from old_state into new_state, ping-ponging
/// between two pooled scratch grids.
fn advance(
    old_state: &[[Cell; GRID_Y]; GRID_X],
    new_state: &mut [[Cell; GRID_Y]; GRID_X],
    steps: usize,
) {
    if steps <= 1 {
        step_grid(old_state, new_state);
        return;
    }
    static POOL: Mutex<Option<Scratch>> = Mutex::new(None);
    let (mut a, mut b) = {
        let mut guard = POOL.lock().unwrap();
        guard.take().unwrap_or_else(|| {
            (
                vec![[Cell::default(); GRID_Y]; GRID_X].into_boxed_slice(),
                vec![[Cell::default(); GRID_Y]; GRID_X].into_boxed_slice(),
            )
        })
    };
    for (acol, ocol) in a.iter_mut().zip(old_state.iter()) {
        acol.copy_from_slice(ocol);
    }
    for _ in 0..steps {
        step_grid(&a, &mut b);
        std::mem::swap(&mut a, &mut b);
    }
    for (ncol, acol) in new_state.iter_mut().zip(a.iter()) {
        ncol.copy_from_slice(acol);
    }
    *POOL.lock().unwrap() = Some((a, b));
}

impl CACell for Cell {
    fn init(&mut self, rng: &mut rand::prelude::ThreadRng, x: i64, y: i64) {
        // U everywhere, V nowhere, except seeded patches of catalyst
        // (the classic 0.5/0.25 seed with a little noise). Patches are
        // decided per patch by a coordinate hash, spread over the world.
        const PATCH: i64 = 16;
        let px = x.div_euclid(PATCH);
        let py = y.div_euclid(PATCH);
        let h = (px as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (py as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        let h = h.rotate_left(17).wrapping_mul(0x2545_F491_4F6C_DD1D);
        if h % 1000 < 10 {
            self.0 = rng.gen_range(0.45..0.55);
            self.1 = rng.gen_range(0.20..0.30);
        } else {
            self.0 = 1.0;
            self.1 = 0.0;
        }
    }

    fn render(&self) -> sdl2::pixels::Color {
        // heat map on the catalyst V: dark navy background, orange creatures
        let v = self.1.clamp(0.0, 1.0);
        let r = (10.0 + 245.0 * v) as u8;
        let g = (10.0 + 130.0 * v) as u8;
        let b = (40.0 * (1.0 - v)) as u8;
        sdl2::pixels::Color::RGB(r, g, b)
    }

    fn activity_delta(&self, other: &Self) -> f64 {
        (self.0 - other.0).abs() as f64 + (self.1 - other.1).abs() as f64
    }

    fn update(
        &self,
        x: i64,
        y: i64,
        get_cell: impl Fn(i64, i64) -> Cell,
        _: &mut rand::prelude::ThreadRng,
    ) -> Cell {
        let n = get_cell(x, y - 1);
        let s = get_cell(x, y + 1);
        let w = get_cell(x - 1, y);
        let e = get_cell(x + 1, y);
        let ne = get_cell(x + 1, y - 1);
        let nw = get_cell(x - 1, y - 1);
        let se = get_cell(x + 1, y + 1);
        let sw = get_cell(x - 1, y + 1);

        // isotropic 9-point Laplacian: 0.2 orthogonal, 0.05 diagonal
        let lap_u = 0.2 * (n.0 + s.0 + w.0 + e.0) + 0.05 * (ne.0 + nw.0 + se.0 + sw.0) - self.0;
        let lap_v = 0.2 * (n.1 + s.1 + w.1 + e.1) + 0.05 * (ne.1 + nw.1 + se.1 + sw.1) - self.1;

        let (u2, v2) = react(self.0, self.1, lap_u, lap_v);
        Cell(u2, v2)
    }

    /// One displayed frame advances SUBSTEPS Euler steps (see module docs).
    fn update_frame(
        old_state: &[[Cell; GRID_Y]; GRID_X],
        new_state: &mut [[Cell; GRID_Y]; GRID_X],
    ) {
        advance(old_state, new_state, SUBSTEPS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a uniform field the Laplacians vanish, so the update is the
    /// pure reaction step — easy to check in closed form.
    #[test]
    fn uniform_field_matches_closed_form() {
        let mut rng = rand::thread_rng();
        for &(u, v) in &[(1.0f32, 0.0f32), (0.5, 0.25), (1.0, 1.0), (0.0, 1.0)] {
            let got = CACell::update(&Cell(u, v), 0, 0, |_, _| Cell(u, v), &mut rng);
            let uvv = u * v * v;
            let eu = (u + DT * (DA * 0.0 - uvv + FEED * (1.0 - u))).clamp(0.0, 1.0);
            let ev = (v + DT * (DB * 0.0 + uvv - (FEED + KILL) * v)).clamp(0.0, 1.0);
            assert!(
                (got.0 - eu).abs() < 1e-6 && (got.1 - ev).abs() < 1e-6,
                "(u,v)=({u},{v}): got ({},{}), expected ({eu},{ev})",
                got.0,
                got.1
            );
        }
    }

    /// The empty dish (U = 1, V = 0) is a fixed point, through both the
    /// per-cell and the multi-step frame paths.
    #[test]
    fn empty_dish_is_fixed_point() {
        let mut rng = rand::thread_rng();
        let got = CACell::update(&Cell(1.0, 0.0), 0, 0, |_, _| Cell(1.0, 0.0), &mut rng);
        assert_eq!((got.0, got.1), (1.0, 0.0));

        let mut old = crate::create_grid::<Cell>();
        for col in old.iter_mut() {
            for c in col.iter_mut() {
                *c = Cell(1.0, 0.0);
            }
        }
        let mut new = crate::create_grid::<Cell>();
        advance(&old, &mut new, SUBSTEPS);
        assert!(new
            .iter()
            .all(|col| col.iter().all(|c| c.0 == 1.0 && c.1 == 0.0)));
    }

    /// The dish stays bounded: values remain in [0, 1] after a step from an
    /// out-of-range state (clamping).
    #[test]
    fn clamps_to_unit_box() {
        let mut rng = rand::thread_rng();
        let got = CACell::update(&Cell(2.0, -1.0), 0, 0, |_, _| Cell(2.0, -1.0), &mut rng);
        assert!((0.0..=1.0).contains(&got.0) && (0.0..=1.0).contains(&got.1));
    }

    /// Deterministic pseudo-random dish (xorshift): U in [0,1), V mostly
    /// zero with clusters.
    fn pattern_grid(seed: u64) -> Box<[[Cell; GRID_Y]; GRID_X]> {
        let mut s = seed | 1;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s as u32) as f32 / 4_294_967_296.0f32
        };
        let mut g = crate::create_grid::<Cell>();
        for col in g.iter_mut() {
            for c in col.iter_mut() {
                let u = next();
                let v = if next() < 0.1 { next() } else { 0.0 };
                *c = Cell(u, v);
            }
        }
        g
    }

    /// `advance` must agree with folding the per-cell update `steps` times
    /// through the harness's update_row convention.
    #[test]
    fn advance_matches_scalar_reference() {
        const STEPS: usize = 4;
        let old = pattern_grid(0x5eed_1337);
        let mut got = crate::create_grid::<Cell>();
        advance(&old, &mut got, STEPS);

        // reference: STEPS sequential per-cell steps
        let mut cur = crate::create_grid::<Cell>();
        for (ccol, ocol) in cur.iter_mut().zip(old.iter()) {
            for (c, o) in ccol.iter_mut().zip(ocol.iter()) {
                *c = *o;
            }
        }
        let mut nxt = crate::create_grid::<Cell>();
        let mut rng = rand::thread_rng();
        for _ in 0..STEPS {
            for (y, ncol) in nxt.iter_mut().enumerate() {
                for (x, ncell) in ncol.iter_mut().enumerate() {
                    *ncell = CACell::update(
                        &cur[y][x],
                        x as i64,
                        y as i64,
                        |i, j| {
                            let (i, j) = crate::wrap_idxs(i, j);
                            cur[j][i]
                        },
                        &mut rng,
                    );
                }
            }
            std::mem::swap(&mut cur, &mut nxt);
        }

        let mut pts = vec![
            (0usize, 0usize),
            (0, GRID_Y - 1),
            (GRID_X - 1, 0),
            (GRID_X - 1, GRID_Y - 1),
            (GRID_X / 2, GRID_Y / 2),
        ];
        let mut s = 0xfeed_face_u64 | 1;
        for _ in 0..256 {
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
            let g = got[x][y];
            let c = cur[x][y];
            assert!(
                (g.0 - c.0).abs() <= 1e-5 && (g.1 - c.1).abs() <= 1e-5,
                "mismatch at ({x},{y}): got ({},{}), expected ({},{})",
                g.0,
                g.1,
                c.0,
                c.1
            );
        }
    }
}
