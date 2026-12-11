//! What a bore's field means at road height: how far its floor reaches, how
//! much headroom the road has, the walls the field collides with, and the
//! floor stamped into the overlay.

use macroquad::math::Vec2;

use super::*;
use crate::world::road_geometry::{road_class, Pavement, ROAD_CUT};
use crate::world::structures::{Wall, HALF_WIDTH};
use crate::world::{Overlay, OverlayCell};

/// Height over the road the walls are sliced at, in metres: about a
/// buggy's waist.
const SLICE_AT: f32 = 1.2;
/// How far under and over the road the walls stand, in metres.
const WALL_BELOW: f32 = 1.5;
const WALL_ABOVE: f32 = 5.0;
/// Spacing of the slice's grid across, in metres - finer than the mesh's,
/// since a car feels a wall's every step.
const SLICE_L: f32 = 1.0;
/// Spacing the floor is stamped at, along and across, in metres: half the
/// overlay's 0.5 m cells, so the stamp's lattice, turned to the tunnel's
/// heading, still lands in every cell - at the cells' own spacing it left
/// pinholes the hill showed through.
const STAMP_STEP: f32 = 0.25;

impl Bore {
    /// Fills [`Self::reach`] and [`Self::clear`].
    pub(super) fn survey(&mut self) {
        let rows = (self.length() / GRID_S).ceil() as usize + 1;
        self.reach = Vec::with_capacity(rows);
        self.clear = Vec::with_capacity(rows);
        for r in 0..rows {
            let s = (r as f32 * GRID_S).min(self.length());
            // From each edge of the grid in, to the first open ground -
            // pillars and all, since the floor runs on behind them.
            let open = |l: f32| self.rock(s, l, SLICE_AT, false) < 0.0;
            let mut lo = -self.lateral;
            while lo < 0.0 && !open(lo) {
                lo += 0.5;
            }
            let mut hi = self.lateral;
            while hi > 0.0 && !open(hi) {
                hi -= 0.5;
            }
            self.reach.push((lo.min(-HALF_WIDTH), hi.max(HALF_WIDTH)));
            let mut y = 2.0;
            while y < self.height
                && [-HALF_WIDTH + 1.5, 0.0, HALF_WIDTH - 1.5]
                    .iter()
                    .all(|&l| self.density(s, l, y) < 0.0)
            {
                y += 0.25;
            }
            self.clear.push(y);
        }
    }

    /// The bore's slice at [`SLICE_AT`] over the road, as walls: marching
    /// squares over the field, from the end of one lined stub to the start
    /// of the other (the lining's own walls stand in the stubs), and the
    /// pool's rim and the lamp posts besides.
    pub(super) fn slice(&self) -> Vec<Wall> {
        let length = self.length();
        let (s0, s1) = (STUB - 1.0, length - STUB + 1.0);
        let rows = ((s1 - s0) / GRID_S * 2.0).ceil() as usize;
        let ds = (s1 - s0) / rows as f32;
        let cols = (2.0 * self.lateral / SLICE_L).round() as usize;
        let at = |r: usize, c: usize| (s0 + r as f32 * ds, c as f32 * SLICE_L - self.lateral);
        let values: Vec<f32> = (0..=rows)
            .flat_map(|r| (0..=cols).map(move |c| (r, c)))
            .map(|(r, c)| {
                let (s, l) = at(r, c);
                self.density(s, l, SLICE_AT)
            })
            .collect();
        let value = |r: usize, c: usize| values[r * (cols + 1) + c];
        let mut walls = Vec::new();
        let mut wall = |(sa, la): (f32, f32), (sb, lb): (f32, f32)| {
            let (a, b) = (
                self.frames.world(sa, la, 0.0),
                self.frames.world(sb, lb, 0.0),
            );
            let road = a.y.min(b.y);
            walls.push(Wall {
                a: Vec2::new(a.x, a.z),
                b: Vec2::new(b.x, b.z),
                bottom: road - WALL_BELOW,
                top: a.y.max(b.y) + WALL_ABOVE,
            });
        };
        for r in 0..rows {
            for c in 0..cols {
                let corners = [(r, c), (r, c + 1), (r + 1, c + 1), (r + 1, c)];
                let d = corners.map(|(r, c)| value(r, c));
                // Where the zero crossing lies along each of the four edges.
                let mut cuts = Vec::new();
                for k in 0..4 {
                    let (i, j) = (k, (k + 1) % 4);
                    if (d[i] > 0.0) != (d[j] > 0.0) {
                        let t = d[i] / (d[i] - d[j]);
                        let (pa, pb) = (
                            at(corners[i].0, corners[i].1),
                            at(corners[j].0, corners[j].1),
                        );
                        cuts.push((pa.0 + (pb.0 - pa.0) * t, pa.1 + (pb.1 - pa.1) * t));
                    }
                }
                match cuts.len() {
                    2 => wall(cuts[0], cuts[1]),
                    // A saddle: pair the crossings round whichever corners
                    // the cell's middle agrees with.
                    4 => {
                        let middle = d.iter().sum::<f32>() * 0.25 > 0.0;
                        if middle == (d[0] > 0.0) {
                            wall(cuts[0], cuts[3]);
                            wall(cuts[1], cuts[2]);
                        } else {
                            wall(cuts[0], cuts[1]);
                            wall(cuts[2], cuts[3]);
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(pool) = &self.pool {
            const SIDES: usize = 20;
            let point = |k: usize| {
                let a = k as f32 / SIDES as f32 * std::f32::consts::TAU;
                (
                    pool.s + pool.half.x * a.cos() * 0.98,
                    pool.l + pool.half.y * a.sin() * 0.98,
                )
            };
            for k in 0..SIDES {
                wall(point(k), point(k + 1));
            }
        }
        for fixture in &self.fixtures {
            if fixture.fitting == Fitting::Post {
                let (s, l) = (fixture.at.x, fixture.at.y);
                wall((s - 0.15, l), (s + 0.15, l));
            }
        }
        walls
    }

    /// Stamps the open floor beside the road into `overlay`, out to the
    /// walls and a little into them: what a car off the road in a chamber
    /// drives on. The road's own stamp is left be.
    pub(crate) fn stamp_floor(&self, overlay: &mut Overlay) {
        let surface = road_class(ROAD_CUT, Pavement::Dirt);
        let mut floor = Overlay::new();
        let length = self.length();
        let mut s = STUB;
        while s <= length - STUB {
            let f = self.frames.at(s);
            let (lo, hi) = self.reach[((s / GRID_S).round() as usize).min(self.reach.len() - 1)];
            let mut l = lo - 1.0;
            while l <= hi + 1.0 {
                if l.abs() >= HALF_WIDTH + 0.5 {
                    let p = f.pos + f.normal * l;
                    floor.set(
                        p.x,
                        p.y,
                        OverlayCell {
                            height: f.height + self.floor(s, l),
                            weight: 1.0,
                            surface,
                        },
                    );
                }
                l += STAMP_STEP;
            }
            s += STAMP_STEP;
        }
        overlay.merge(floor);
    }
}
