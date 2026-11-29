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
//! A span becomes one only clear of the towns and the start, and only past a
//! minimum length (a short hump is left as a cut or a fill). Its walls - the
//! lining, the parapets - are solid ([`Walls`]), so the field stays on the
//! deck and in the bore.
//!
//! Forks ([`forks`]) are side roads leaving the circuit as if it had been
//! laid over an existing road network: each runs off to join a network road
//! where one is near, and is closed a little way in by a barrier the field
//! cannot pass.

use macroquad::math::Vec2;

use super::road_geometry::CrossSection;
use crate::config::WATER_LEVEL;
use crate::terrain::Terrain;

pub(crate) mod forks;
mod plan;
#[cfg(test)]
mod tests;
mod walls;

pub(crate) use forks::Fork;
pub(crate) use plan::plan;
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
}

/// One tunnel or bridge along the circuit.
#[derive(Clone, Debug)]
pub(crate) struct Structure {
    pub(crate) kind: Kind,
    /// Arc length along the circuit's cross-sections at its first and last
    /// section, in metres.
    pub(crate) start: f32,
    pub(crate) end: f32,
    /// Index of its first and last cross-section among the circuit's: the
    /// strips `first..last` are the tunnel or the deck.
    pub(crate) first: usize,
    pub(crate) last: usize,
    /// The cross-sections `first..=last`, as stamped.
    pub(crate) sections: Vec<CrossSection>,
    min: Vec2,
    max: Vec2,
}

impl Structure {
    pub(crate) fn new(kind: Kind, sections: &[CrossSection], first: usize, last: usize) -> Self {
        let along = crate::world::settlements::arc_lengths(sections);
        let own: Vec<CrossSection> = sections[first..=last].to_vec();
        let reach = HALF_WIDTH + 16.0;
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        for s in &own {
            min = min.min(s.pos - Vec2::splat(reach));
            max = max.max(s.pos + Vec2::splat(reach));
        }
        Self {
            kind,
            start: along[first],
            end: along[last],
            first,
            last,
            sections: own,
            min,
            max,
        }
    }

    pub(crate) fn is_tunnel(&self) -> bool {
        self.kind == Kind::Tunnel
    }

    pub(crate) fn length(&self) -> f32 {
        self.end - self.start
    }

    /// Where `p` sits on this structure, if it is over it at all: the arc
    /// length past [`Self::start`], the lateral offset (positive along the
    /// sections' normals) and the road height there. `p` beyond either end
    /// is not over it.
    pub(crate) fn locate(&self, p: Vec2) -> Option<(f32, f32, f32)> {
        if p.x < self.min.x || p.y < self.min.y || p.x > self.max.x || p.y > self.max.y {
            return None;
        }
        let mut best: Option<(f32, f32, f32)> = None;
        let mut along = 0.0;
        for pair in self.sections.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let d = b.pos - a.pos;
            let len = d.length();
            if len < 1e-4 {
                continue;
            }
            let t = (p - a.pos).dot(d) / (len * len);
            if (0.0..=1.0).contains(&t) {
                let normal = a.normal.lerp(b.normal, t).normalize_or_zero();
                let lateral = (p - a.pos.lerp(b.pos, t)).dot(normal);
                if best.is_none_or(|(_, l, _)| lateral.abs() < l.abs()) {
                    let height = a.height + (b.height - a.height) * t;
                    best = Some((along + len * t, lateral, height));
                }
            }
            along += len;
        }
        best
    }
}

/// Everything built along the circuit besides the road itself.
#[derive(Default)]
pub(crate) struct Structures {
    pub(crate) list: Vec<Structure>,
    pub(crate) forks: Vec<Fork>,
    pub(crate) walls: Walls,
}

impl Structures {
    /// Raises the walls: a tunnel's lining and the face of each portal, a
    /// bridge's parapets (run on a little past each abutment), and the
    /// barrier across each fork's side road, verges and all.
    pub(crate) fn build_walls(&mut self) {
        let mut walls = Walls::default();
        for structure in &self.list {
            let (rise, below) = if structure.is_tunnel() {
                (TUNNEL_CLEAR, 1.0)
            } else {
                (1.2, DECK_DEPTH + 1.0)
            };
            for pair in structure.sections.windows(2) {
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
            let ends = [
                (structure.sections.first(), structure.sections.get(1)),
                (
                    structure.sections.last(),
                    structure.sections.iter().rev().nth(1),
                ),
            ];
            for (end, next) in ends {
                let (Some(end), Some(next)) = (end, next) else {
                    continue;
                };
                let ahead = (end.pos - next.pos).normalize_or_zero();
                for side in [-1.0f32, 1.0] {
                    let foot = end.pos + end.normal * (side * HALF_WIDTH);
                    let wall = if structure.is_tunnel() {
                        // The portal's face either side of the bore.
                        Wall {
                            a: foot,
                            b: foot + end.normal * (side * 6.0),
                            bottom: end.height - below,
                            top: end.height + rise + 4.0,
                        }
                    } else {
                        // The parapet, run on along the approach.
                        Wall {
                            a: foot,
                            b: foot + ahead * 10.0,
                            bottom: end.height - below,
                            top: end.height + rise,
                        }
                    };
                    walls.push(wall);
                }
            }
        }
        for fork in &self.forks {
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
        self.list.iter().filter(|s| !s.is_tunnel())
    }

    /// How much of the daylight a point of the circuit at arc length `s`
    /// has lost to a tunnel over it: `0` in the open, `1` well inside a bore,
    /// ramping up over the first few metres past each portal.
    pub(crate) fn tunnel_shade(&self, s: f32) -> f32 {
        const RAMP: f32 = 14.0;
        self.tunnels()
            .map(|t| {
                let inside = (s - t.start).min(t.end - s);
                ((inside + 2.0) / RAMP).clamp(0.0, 1.0)
            })
            .fold(0.0, f32::max)
    }

    /// If `p` is inside a tunnel's bore, the height of its crown there and the
    /// point brought back inside its walls (at most `inset` short of them).
    pub(crate) fn inside_tunnel(&self, p: Vec2, inset: f32) -> Option<(f32, Vec2)> {
        for tunnel in self.tunnels() {
            let Some((s, lateral, height)) = tunnel.locate(p) else {
                continue;
            };
            if s <= 0.0 || s >= tunnel.length() || lateral.abs() > HALF_WIDTH + 2.0 {
                continue;
            }
            let limit = HALF_WIDTH - inset;
            let pull = lateral - lateral.clamp(-limit, limit);
            let normal = section_normal_at(tunnel, s);
            return Some((height + TUNNEL_CLEAR, p - normal * pull));
        }
        None
    }

    /// Whether `p`, a point on the circuit, is on a tunnel or a bridge (or
    /// within `margin` of either end) or at a fork's junction - where the
    /// circuit has no verge of its own for furniture to stand on.
    pub(crate) fn spans(&self, p: Vec2, margin: f32) -> bool {
        self.list.iter().any(|structure| {
            structure.locate(p).is_some_and(|(s, lateral, _)| {
                lateral.abs() < HALF_WIDTH && s > -margin && s < structure.length() + margin
            })
        }) || self.forks.iter().any(|fork| {
            let mouth = fork.closure().pos.distance(fork.sections[0].pos);
            p.distance(fork.sections[0].pos) < mouth + margin
        })
    }

    /// Whether `p` is within `margin` of a bridge's deck or a tunnel's
    /// portals - ground where nothing should grow.
    pub(crate) fn near(&self, p: Vec2, margin: f32) -> bool {
        self.list.iter().any(|structure| {
            let Some((s, lateral, _)) = structure.locate(p) else {
                return false;
            };
            if lateral.abs() > HALF_WIDTH + margin {
                return false;
            }
            if structure.is_tunnel() {
                s < margin + 6.0 || s > structure.length() - margin - 6.0
            } else {
                s > -margin && s < structure.length() + margin
            }
        }) || self.forks.iter().any(|fork| fork.near_closure(p, margin))
    }
}

/// The interpolated section normal `s` metres along `structure`.
fn section_normal_at(structure: &Structure, s: f32) -> Vec2 {
    let mut along = 0.0;
    for pair in structure.sections.windows(2) {
        let len = pair[0].pos.distance(pair[1].pos);
        if along + len >= s {
            let t = ((s - along) / len.max(1e-4)).clamp(0.0, 1.0);
            return pair[0].normal.lerp(pair[1].normal, t).normalize_or_zero();
        }
        along += len;
    }
    structure.sections.last().map_or(Vec2::X, |c| c.normal)
}

/// Natural ground under a cross-section: at its centre and either side, just
/// past the carriageway.
pub(crate) fn ground_across(terrain: &Terrain, section: &CrossSection) -> [f32; 3] {
    let side = section.normal * (HALF_WIDTH + 1.5);
    let h = |p: Vec2| terrain.natural_height(p.x, p.y);
    [h(section.pos - side), h(section.pos), h(section.pos + side)]
}

/// Whether the natural ground at `p` is under the water plane.
pub(crate) fn wet(terrain: &Terrain, p: Vec2) -> bool {
    terrain.natural_height(p.x, p.y) < WATER_LEVEL - 0.2
}
