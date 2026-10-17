//! Larger than Life — Evans' family of high-range Life-like rules
//! (Kellie M. Evans, 1996; default: the famous "Bugs" rule).
//!
//! Binary states, and a big neighborhood: the (2R+1)^2 box *including the
//! cell itself* (Evans' M1 convention, in which Life is 1,3,3,3,4 and Bugs
//! is R5,B34..45,S34..58). A dead cell is born when the live count lies in
//! the birth interval, an alive cell survives when it lies in the survival
//! interval:
//!
//!     alive -> count in [S1, S2]   (Bugs: 34..58 of 121)
//!     dead  -> count in [B1, B2]   (Bugs: 34..45 of 121)
//!
//! Bugs are hollow travelling blobs that crawl, collide and reshape; from
//! random soup the rule stays lively indefinitely.
//!
//! Note: continuous "smooth LtL" variants were tried first and both fail
//! characteristically — the Euler rate form (f' = f + dt*(2s-1)) settles
//! into static fixed points, and the sigmoid transition form (f' = s(n,m))
//! anneals to the uniform sigmoid tail (~1.7e-10 everywhere). Evans'
//! discrete rule is the canonical lively version; the smooth variants are
//! recorded here for posterity.

use rand::Rng;

use crate::CACell;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Cell {
    #[default]
    Dead,
    Alive,
}

/// Neighborhood radius R (Evans' Bugs rule: R = 5).
const R: i64 = 5;
/// Birth interval [B1, B2] (Bugs: counts 34..45 of 121, center included).
const B1: i64 = 34;
const B2: i64 = 45;
/// Survival interval [S1, S2] (Bugs: counts 34..58 of 121).
const S1: i64 = 34;
const S2: i64 = 58;

lazy_static::lazy_static! {
    /// Box offsets, center included.
    static ref BOX_OFFSETS: Vec<(i64, i64)> = {
        let mut v = Vec::new();
        for dx in -R..=R {
            for dy in -R..=R {
                v.push((dx, dy));
            }
        }
        v
    };
}

impl CACell for Cell {
    fn init(&mut self, rng: &mut rand::prelude::ThreadRng, _x: i64, _y: i64) {
        // Classic LtL random soup (~50%): bugs nucleate from connected
        // clusters; sparse or blocky seeds evaporate (solid interiors are
        // overpopulated at count 121, thin shells starve below 34).
        *self = match rng.gen_ratio(1, 2) {
            true => Cell::Alive,
            false => Cell::Dead,
        };
    }

    fn render(&self) -> sdl2::pixels::Color {
        match self {
            Cell::Alive => sdl2::pixels::Color::RGB(255, 255, 255),
            Cell::Dead => sdl2::pixels::Color::RGB(0, 0, 0),
        }
    }

    fn update(
        &self,
        x: i64,
        y: i64,
        get_cell: impl Fn(i64, i64) -> Cell,
        _: &mut rand::prelude::ThreadRng,
    ) -> Cell {
        let mut count = 0i64; // live cells in the box, center included
        for &(dx, dy) in BOX_OFFSETS.iter() {
            if get_cell(x + dx, y + dy) == Cell::Alive {
                count += 1;
            }
        }
        match self {
            Cell::Alive if (S1..=S2).contains(&count) => Cell::Alive,
            Cell::Dead if (B1..=B2).contains(&count) => Cell::Alive,
            _ => Cell::Dead,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Box side (2R+1); the box has SIDE^2 = 121 cells including the center.
    const SIDE: i64 = 2 * R + 1;

    #[test]
    fn box_has_all_cells_including_center() {
        assert_eq!(BOX_OFFSETS.len(), (SIDE * SIDE) as usize);
        assert!(BOX_OFFSETS.contains(&(0, 0)));
    }

    /// A deterministic pattern with an exact live count: offset index
    /// (dx+R)*SIDE + (dy+R) is a bijection onto 0..121 with the center at
    /// index 55.
    ///
    /// For a dead self (count <= 55): the first `count` indices are alive,
    /// so the box holds exactly `count` live cells and the center is dead.
    fn pattern(count: i64) -> impl Fn(i64, i64) -> Cell {
        move |i, j| {
            let idx = (i + R) * SIDE + (j + R);
            if idx < count {
                Cell::Alive
            } else {
                Cell::Dead
            }
        }
    }

    /// An alive self with an exact total count in 34..=58: the center plus
    /// `count - 1` cells at the top of the index range (that region never
    /// contains the center for count <= 58, so the total is exact).
    fn alive_with_count(count: i64) -> Cell {
        let f = move |i: i64, j: i64| {
            let idx = (i + R) * SIDE + (j + R);
            if idx == R * SIDE + R || idx >= SIDE * SIDE - (count - 1) {
                Cell::Alive
            } else {
                Cell::Dead
            }
        };
        let mut rng = rand::thread_rng();
        CACell::update(&Cell::Alive, 0, 0, f, &mut rng)
    }

    fn dead_with_count(count: i64) -> Cell {
        let f = pattern(count);
        let mut rng = rand::thread_rng();
        CACell::update(&Cell::Dead, 0, 0, f, &mut rng)
    }

    #[test]
    fn birth_interval_is_respected() {
        // dead cell: born iff count in [34, 45]
        assert_eq!(dead_with_count(33), Cell::Dead);
        assert_eq!(dead_with_count(34), Cell::Alive);
        assert_eq!(dead_with_count(45), Cell::Alive);
        assert_eq!(dead_with_count(46), Cell::Dead);
    }

    #[test]
    fn survival_interval_is_respected() {
        // alive cell: survives iff count in [34, 58]
        assert_eq!(alive_with_count(34), Cell::Alive);
        assert_eq!(alive_with_count(58), Cell::Alive);
        assert_eq!(alive_with_count(59), Cell::Dead);
        // fully populated box: count 121, self alive (pattern covers all)
        let mut rng = rand::thread_rng();
        assert_eq!(
            CACell::update(&Cell::Alive, 0, 0, pattern(SIDE * SIDE), &mut rng),
            Cell::Dead
        );
    }

    /// Empty fields stay empty; a fully alive field is overpopulated (count
    /// 121 is above the survival interval) and dies.
    #[test]
    fn empty_stays_empty_dense_dies() {
        let mut rng = rand::thread_rng();
        assert_eq!(
            CACell::update(&Cell::Dead, 0, 0, |_, _| Cell::Dead, &mut rng),
            Cell::Dead
        );
        assert_eq!(
            CACell::update(&Cell::Alive, 0, 0, |_, _| Cell::Alive, &mut rng),
            Cell::Dead
        );
    }

    #[test]
    fn pattern_helper_counts_exactly() {
        // sanity for the test helper: count over the box equals k
        let f = pattern(40);
        let mut count = 0;
        for &(dx, dy) in BOX_OFFSETS.iter() {
            if f(dx, dy) == Cell::Alive {
                count += 1;
            }
        }
        assert_eq!(count, 40);
        assert_eq!(f(0, 0), Cell::Dead); // center index 55 >= 40
    }
}
