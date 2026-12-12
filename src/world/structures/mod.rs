//! Civil works along the race circuit: tunnels, bridges and the closed side
//! roads where the circuit forks off a road.
//!
//! The circuit's height profile is a blurred, grade-limited version of the
//! ground it crosses (see [`super::road_geometry::circuit_stations`]), so
//! where it holds its line through a hill it runs deep below the natural
//! ground, and where it crosses a valley or open water it runs high above
//! it. Left to the stamp alone both become earthworks - a trench with batters
//! tens of metres wide, or a bank of fill. Past a depth or a height a real
//! road would be built differently, and so is this one:
//!
//! - A **tunnel** where the hill stands at least [`TUNNEL_COVER`] over the
//!   road across the whole carriageway. The ground is left as it was over
//!   the bore: the stamp is held to the carriageway (the bore's floor, for
//!   physics) and the ribbon redraws the hill over it at its natural height
//!   ([`crate::ribbon::Kind::Cover`]); a lining, portals and lamps are built
//!   by [`crate::civil`].
//! - A **bridge** where the road stands at least [`BRIDGE_DROP`] over the
//!   ground across the carriageway, or crosses water. The stamp is held to
//!   the deck (so the deck is what physics drives on), the ground under it
//!   is drawn at its natural height, and the deck's slab, parapets, piers and
//!   abutments are built by [`crate::civil`].
//!
//! - A **jump** where it crosses a river narrow enough to clear: a kicker
//!   ramp up to a lip on the near bank, an open gap over the water and a
//!   landing ramp on the far bank. Nothing is stamped over the gap, so the
//!   river runs on under the flying car; [`crate::civil`] faces each ramp's
//!   end.
//!
//! A span over dry ground becomes one only clear of the towns and the start,
//! and only past a minimum length (a short hump is left as a cut or a fill).
//! A crossing of water is always one or the other - a fill would dam it. Its walls - the
//! lining, the parapets - are solid ([`Walls`]), so the field stays on the
//! deck and in the bore.
//!
//! Forks ([`forks`]) are side roads leaving the circuit as if it had been
//! laid over an existing road network: each runs off to join a network road
//! where one is near, and is closed a little way in by a barrier the field
//! cannot pass. A town's side streets are closed the same way where they
//! open onto the lap ([`street_closures`]).

use macroquad::math::{Vec2, Vec3};

use super::road_geometry::CrossSection;
use crate::config::WATER_LEVEL;
use crate::terrain::Terrain;

mod crossing;
#[cfg(test)]
mod crossing_tests;
pub(crate) mod forks;
mod plan;
#[cfg(test)]
mod river_tests;
pub(crate) mod street_closures;
mod structure;
#[cfg(test)]
mod tests;
mod walls;

pub(crate) use crossing::LowerGround;
pub(crate) use forks::Fork;
pub(crate) use plan::{plan, JUMP_MAX_GAP, START_CLEAR};
pub(crate) use structure::Structure;
pub(crate) use walls::{Wall, Walls};

/// Half the drivable width of the circuit, in metres: tunnel walls and bridge
/// parapets stand at this offset from the centreline.
pub(crate) const HALF_WIDTH: f32 = crate::world::roads::GRADED.half_width;
/// Embankment beyond the shoulder where the stamp is held to the carriageway
/// (the bore's floor, the deck), in metres: just wide enough to fade out
/// without a cliff the overlay's half-metre grid would read as a staircase.
pub(crate) const NARROW_MARGIN: f32 = 1.0;
/// Least natural ground over the road, across the whole carriageway, for a
/// stretch to be bored as a tunnel, in metres: the bore's clear height and
/// its lining's roof.
pub(crate) const TUNNEL_COVER: f32 = 7.5;
/// Least height of the road over the ground, across the whole carriageway,
/// for a stretch to be carried on a bridge, in metres.
pub(crate) const BRIDGE_DROP: f32 = 5.0;
/// Clear height inside a tunnel, from the road to the crown of the lining.
pub(crate) const TUNNEL_CLEAR: f32 = 6.2;
/// Depth of a bridge's deck slab under the road surface, in metres.
pub(crate) const DECK_DEPTH: f32 = 1.3;

/// What a structure is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Tunnel,
    /// `over_water`: some of the span crosses open water, not dry ground.
    Bridge {
        over_water: bool,
    },
    /// Over a narrow river: ramps either side of an open gap.
    Jump,
    /// Where the lap crosses itself: the deck carrying the upper stretch
    /// over the lower ([`crossing`]).
    Overpass,
    /// The lower stretch's ramps down under an [`Kind::Overpass`]: nothing is
    /// built on it, but nothing else either.
    Underpass,
}

/// Everything built along the circuit besides the road itself.
#[derive(Default)]
pub(crate) struct Structures {
    pub(crate) list: Vec<Structure>,
    pub(crate) forks: Vec<Fork>,
    /// The towns' side streets, closed where they open onto the lap - the
    /// same barrier as a fork's, across a street that joins nothing.
    pub(crate) closed_streets: Vec<Fork>,
    pub(crate) walls: Walls,
}

impl Structures {
    /// Every closed road: the forks' side roads, then the towns' streets.
    pub(crate) fn closures(&self) -> impl Iterator<Item = &Fork> {
        self.forks.iter().chain(&self.closed_streets)
    }

    /// Raises the walls: a tunnel's lining and the face of each portal, a
    /// bridge's parapets (run on a little past each abutment), and the
    /// barrier across each closed road, verges and all.
    pub(crate) fn build_walls(&mut self) {
        let mut walls = Walls::default();
        for structure in &self.list {
            if structure.is_jump() || structure.is_underpass() {
                // Open to the air either side: the ramps' faces stop
                // nothing that is not already falling into the river, and
                // an underpass's walls are its overpass's piers.
                continue;
            }
            let (rise, below) = if structure.is_tunnel() {
                (TUNNEL_CLEAR, 1.0)
            } else {
                (1.2, DECK_DEPTH + 1.0)
            };
            // A rock bore's walls are its own; the lining's stand only in
            // its stubs.
            let lined = crate::world::caves::lined_strips(structure);
            for &wall in structure.cave.iter().flat_map(|c| &c.walls) {
                walls.push(wall);
            }
            for (pair, _) in structure
                .sections
                .windows(2)
                .zip(&lined)
                .filter(|(_, &l)| l)
            {
                let (a, b) = (&pair[0], &pair[1]);
                for side in [-1.0f32, 1.0] {
                    walls.push(Wall {
                        a: a.pos + a.normal * (side * HALF_WIDTH),
                        b: b.pos + b.normal * (side * HALF_WIDTH),
                        bottom: a.height.min(b.height) - below,
                        top: a.height.max(b.height) + rise,
                    });
                }
            }
            for (end, approach) in structure
                .sections_ends()
                .into_iter()
                .zip(&structure.approaches)
            {
                if structure.is_tunnel() {
                    // The portal's face either side of the bore.
                    for side in [-1.0f32, 1.0] {
                        let foot = end.pos + end.normal * (side * HALF_WIDTH);
                        walls.push(Wall {
                            a: foot,
                            b: foot + end.normal * (side * 6.0),
                            bottom: end.height - below,
                            top: end.height + rise + 4.0,
                        });
                    }
                    continue;
                }
                // The parapets, run on along the approach's own sections.
                for pair in approach.windows(2) {
                    let (a, b) = (&pair[0], &pair[1]);
                    for side in [-1.0f32, 1.0] {
                        walls.push(Wall {
                            a: a.pos + a.normal * (side * HALF_WIDTH),
                            b: b.pos + b.normal * (side * HALF_WIDTH),
                            bottom: a.height.min(b.height) - below,
                            top: a.height.max(b.height) + rise,
                        });
                    }
                }
            }
        }
        self.pier_walls(&mut walls);
        for fork in self.closures() {
            let c = fork.closure();
            // Out across the verges, which may fall or climb as steeply as
            // an embankment does, to where they meet the ground.
            let reach = c.extent + 1.0;
            walls.push(Wall {
                a: c.pos - c.normal * reach,
                b: c.pos + c.normal * reach,
                bottom: c.height - 2.0 * reach,
                top: c.height + 2.0 * reach,
            });
        }
        self.walls = walls;
    }

    pub(crate) fn tunnels(&self) -> impl Iterator<Item = &Structure> {
        self.list.iter().filter(|s| s.is_tunnel())
    }

    pub(crate) fn bridges(&self) -> impl Iterator<Item = &Structure> {
        self.list.iter().filter(|s| s.is_bridge())
    }

    pub(crate) fn jumps(&self) -> impl Iterator<Item = &Structure> {
        self.list.iter().filter(|s| s.is_jump())
    }

    /// Whether `p` is on a jump's gap or the `run_up` metres of road before
    /// its lip - where a car at rest could not reach the speed to clear it.
    pub(crate) fn before_jump(&self, p: Vec2, run_up: f32) -> bool {
        self.jumps().any(|jump| {
            let on_gap = jump.locate(p).is_some_and(|at| {
                at.s >= 0.0 && at.s < jump.length() + 2.0 && at.lateral.abs() < at.extent + 2.0
            });
            // The road leading up to it, as it bends: the carriageway and a
            // little either side, where a car would be put down.
            let reach = HALF_WIDTH + 3.0;
            on_gap
                || jump.run_up.windows(2).any(|pair| {
                    let ((a, back), (b, _)) = (pair[0], pair[1]);
                    let d = b - a;
                    let t = ((p - a).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
                    back + d.length() * t < run_up && p.distance(a + d * t) < reach
                })
        })
    }

    /// How much of the daylight a point of the circuit at arc length `s`
    /// has lost to a tunnel over it: `0` in the open, `1` well inside a bore,
    /// ramping up over the first few metres past each portal.
    pub(crate) fn tunnel_shade(&self, s: f32) -> f32 {
        self.tunnels()
            .map(|t| shade_inside((s - t.start).min(t.end - s)))
            .fold(0.0, f32::max)
    }

    /// [`Self::tunnel_shade`] for any point, the eye's: how deep in a bore
    /// `p` is, and `0` on the hill over one.
    pub(crate) fn tunnel_cover(&self, p: Vec3) -> f32 {
        self.tunnels()
            .filter_map(|t| {
                let at = t.locate(Vec2::new(p.x, p.z))?;
                // A cave's cavern is taller and wider than a lined bore.
                let (clear, half) = t.cave.as_ref().map_or((TUNNEL_CLEAR, HALF_WIDTH), |c| {
                    (
                        c.clear_at(at.s).max(TUNNEL_CLEAR),
                        c.widest().max(HALF_WIDTH),
                    )
                });
                let under = p.y < at.height + clear && at.lateral.abs() < half + 2.0;
                under.then(|| shade_inside(at.s.min(t.length() - at.s)))
            })
            .fold(0.0, f32::max)
    }

    /// If `p` is inside a tunnel's bore, the height of its crown there and the
    /// point brought back inside its walls (at most `inset` short of them).
    pub(crate) fn inside_tunnel(&self, p: Vec2, inset: f32) -> Option<(f32, Vec2)> {
        for tunnel in self.tunnels() {
            let Some(at) = tunnel.locate(p) else {
                continue;
            };
            if at.s <= 0.0 || at.s >= tunnel.length() || at.lateral.abs() > HALF_WIDTH + 2.0 {
                continue;
            }
            let limit = HALF_WIDTH - inset;
            let pull = at.lateral - at.lateral.clamp(-limit, limit);
            let clear = tunnel.cave.as_ref().map_or(TUNNEL_CLEAR, |c| {
                if c.inside(at.s) > 0.0 {
                    c.clear_at(at.s)
                } else {
                    TUNNEL_CLEAR
                }
            });
            return Some((at.height + clear, p - at.normal * pull));
        }
        None
    }

    /// The structure whose stamped ground `p` is on, if any: there the ground
    /// drawn is not the ground stamped (see [`crate::ribbon::Kind::Cover`]),
    /// so there are two to stand on - the bore's floor and the hill over it,
    /// the deck and the valley floor under it.
    pub(crate) fn footprint(&self, p: Vec2) -> Option<&Structure> {
        // An underpass is the one stamped ground there: its overpass's
        // footprint is where the two levels are.
        self.list
            .iter()
            .find(|s| !s.is_underpass() && s.footprint(p).is_some())
    }

    /// Whether `p` is on a cave's floor beside its road, where the ground
    /// stamped is the cavern's floor under the hill - drawn by
    /// [`crate::civil`], not the terrain.
    pub(crate) fn cave_floor(&self, p: Vec2) -> bool {
        self.list.iter().any(|s| {
            s.cave.is_some()
                && s.footprint(p)
                    .is_some_and(|at| at.lateral.abs() > at.extent - 0.5)
        })
    }

    /// Whether `p`, a point on the circuit, is on a tunnel or a bridge (or
    /// within `margin` of either end) or at a fork's junction - where the
    /// circuit has no verge of its own for furniture to stand on.
    pub(crate) fn spans(&self, p: Vec2, margin: f32) -> bool {
        self.list.iter().any(|structure| {
            structure.locate(p).is_some_and(|at| {
                at.lateral.abs() < HALF_WIDTH
                    && at.s > -margin
                    && at.s < structure.length() + margin
            })
        }) || self.closures().any(|fork| {
            let mouth = fork.closure().pos.distance(fork.sections[0].pos);
            p.distance(fork.sections[0].pos) < mouth + margin
        })
    }

    /// Whether `p` is within `margin` of a bridge's deck or a tunnel's
    /// portals - ground where nothing should grow.
    pub(crate) fn near(&self, p: Vec2, margin: f32) -> bool {
        self.list.iter().any(|structure| {
            let Some(at) = structure.locate(p) else {
                return false;
            };
            if at.lateral.abs() > HALF_WIDTH + margin {
                return false;
            }
            if structure.is_tunnel() {
                (at.s > -margin - 6.0 && at.s < margin + 6.0)
                    || (at.s > structure.length() - margin - 6.0
                        && at.s < structure.length() + margin + 6.0)
            } else {
                at.s > -margin && at.s < structure.length() + margin
            }
        }) || self.closures().any(|fork| fork.near_closure(p, margin))
    }
}

/// Natural ground under a cross-section: at its centre and either side, just
/// past the carriageway.
pub(crate) fn ground_across(terrain: &Terrain, section: &CrossSection) -> [f32; 3] {
    let side = section.normal * (HALF_WIDTH + 1.5);
    let h = |p: Vec2| terrain.natural_height(p.x, p.y);
    [h(section.pos - side), h(section.pos), h(section.pos + side)]
}

/// Whether the natural ground at `p` is under water: the lake plane, or a
/// river's surface.
pub(crate) fn wet(terrain: &Terrain, p: Vec2) -> bool {
    terrain.natural_height(p.x, p.y) < terrain.water_surface(p.x, p.y) - 0.2
}

/// Whether the natural ground at `p` is under the lake plane.
pub(crate) fn in_lake(terrain: &Terrain, p: Vec2) -> bool {
    terrain.natural_height(p.x, p.y) < WATER_LEVEL - 0.2
}

/// How much daylight is lost `inside` metres past a tunnel's nearer
/// portal: it ramps up over the first few metres in.
fn shade_inside(inside: f32) -> f32 {
    const RAMP: f32 = 14.0;
    ((inside + 2.0) / RAMP).clamp(0.0, 1.0)
}
