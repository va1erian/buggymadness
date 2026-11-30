//! Towns along the race circuit: where they go, and every building in them.
//!
//! A town is a grid of streets, and the race runs through it the way a
//! street circuit does: along its avenues and round its corners, between its
//! houses, shops and towers, and on out into open country again - no gate, no
//! loading, nothing to leave the race for. This module answers "where is each
//! town, where do its streets run and where does every building stand"
//! purely as data; the pads under the buildings are
//! [`crate::world::terrain_adapt`]'s job, and the meshes are
//! [`crate::townscape`]'s.
//!
//! # Planning
//!
//! [`plan_town`] runs on the routed lap before anything is built (see
//! [`crate::world::circuit::features`]): it lays a grid across the lap where
//! the ground is flat, dry and habitable, and reroutes the lap through it -
//! in along one avenue, a jog of square corners down a cross street or two,
//! out along another. [`site`] then finds the stretch of the stamped circuit
//! each grid holds - its main street, kept paved - and [`lay_streets`]
//! stamps every other street of the grid as a paved side street meeting the
//! lap at its own height.
//!
//! # Layout
//!
//! [`build`] runs once the circuit and the side streets are stamped, so it
//! knows how far each road's embankment reaches. Each side of every street,
//! main street first, is walked in arc length, laying a frontage of buildings
//! facing the road just past the pavement: terraced and tall in a city, with
//! further rows behind a back lane; detached houses with gardens between them
//! in a village. Buildings are taller towards a town's centre. Every
//! footprint is checked against open water, every road centreline, the
//! ground's relief under it and every building already placed, and dropped
//! if it fails any - which is what leaves the corners of each block open.
//!
//! # Outskirts
//!
//! Once every town is grown, [`outskirts`] lays the country round it along
//! the lap's ways in and out: suburbs of houses on big lawns nearest the
//! town, then strip malls behind their car parks and industrial estates of
//! hangars and yards of junk, then farmland - fields of crops and the odd
//! farmstead - out to where the next town's country begins.
//!
//! # Determinism
//!
//! Everything is visited in a fixed order - the streets in grid order, the
//! sides in a fixed order, arc length increasing - and every random choice
//! comes from one [`Rng`] seeded from the terrain seed per town.

use macroquad::math::Vec2;

use super::biomes;
use super::road_geometry::CrossSection;
use crate::noise::Rng;
use crate::terrain::Terrain;

mod layout;
mod outskirts;
mod query;
mod siting;
mod streets;
#[cfg(test)]
mod tests;

pub(crate) use layout::build;
pub(crate) use outskirts::{parking_rows, Cover, Lot, Painter, Prop, PropKind, BAY};
pub(crate) use query::{contact, Contact};
pub(crate) use siting::site;
pub(crate) use streets::{lay as lay_streets, plan_town, TownPlan};

/// The carriageway's half-width, in metres - where the pavement starts.
pub(crate) const KERB: f32 = crate::world::roads::GRADED.half_width;
/// How far from the centreline the pavement reaches, in metres.
pub(crate) const PAVEMENT: f32 = KERB + 3.6;
/// Height of one storey, in metres.
pub(crate) const STOREY: f32 = 3.2;
/// How high a barrel roof rises over its eaves, per metre of half-depth.
pub(crate) const BARREL_RISE: f32 = 0.3;

/// How big a settlement is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Village,
    Town,
    City,
}

impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Kind::Village => "village",
            Kind::Town => "town",
            Kind::City => "city",
        }
    }
}

/// The shape of a building's roof.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Roof {
    /// Two slopes meeting at a ridge along the building's length.
    Gable,
    /// A flat roof behind a low parapet.
    Flat,
    /// A shallow arch along the building's length: a hangar's.
    Barrel,
}

/// What a building is, which decides its details.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Use {
    House,
    /// A shopfront on the ground floor, homes or offices above.
    Shop,
    /// A block of offices or flats: banded windows, a flat roof.
    Block,
    /// A village church: a nave with a square tower and spire at one end.
    Church,
    /// A strip mall: one long single-storey row of shop units behind its
    /// car park.
    Mall,
    /// A clad industrial shed with a big sliding door.
    Hangar,
    /// A farm's timber barn.
    Barn,
}

/// One building, standing on its pad.
#[derive(Clone, Debug)]
pub(crate) struct Building {
    pub centre: Vec2,
    /// Unit vector along the street the building faces.
    pub along: Vec2,
    /// Unit vector from the building's middle towards that street.
    pub front: Vec2,
    /// Half its length along the street and half its depth, in metres.
    pub half: Vec2,
    pub floors: u8,
    pub roof: Roof,
    pub kind: Use,
    /// Seeds the building's colours and small details.
    pub tone: u32,
    /// Ground-floor level: the top of its pad, in metres. Set by
    /// [`settle`] once the pads are stamped.
    pub base: f32,
    /// The lowest ground anywhere round its footprint, which its plinth
    /// reaches down to. Set by [`settle`].
    pub foot: f32,
}

impl Building {
    /// The footprint's four corners, in the
    /// `(-along, -across) (+along, -across) (+along, +across) (-along, +across)`
    /// winding [`crate::world::terrain_adapt`] splits along.
    pub(crate) fn corners(&self) -> [Vec2; 4] {
        let across = perp(self.along);
        let (u, v) = (self.along * self.half.x, across * self.half.y);
        [
            self.centre - u - v,
            self.centre + u - v,
            self.centre + u + v,
            self.centre - u + v,
        ]
    }

    /// Height of the eaves above [`Self::base`].
    pub(crate) fn wall_height(&self) -> f32 {
        self.floors as f32 * STOREY + 0.4
    }

    /// Height of the very top, roof and spire included, above [`Self::base`].
    pub(crate) fn top(&self) -> f32 {
        let roof = match self.roof {
            Roof::Gable => self.half.x.min(self.half.y) * 0.9,
            Roof::Flat => 1.2,
            Roof::Barrel => self.half.y * BARREL_RISE,
        };
        let spire = if self.kind == Use::Church { 24.0 } else { 0.0 };
        (self.wall_height() + roof).max(spire)
    }
}

/// A point on a town's main street.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpinePoint {
    pub pos: Vec2,
    /// Unit vector across the road.
    pub normal: Vec2,
    /// Road height at the centreline.
    pub height: f32,
}

/// One settlement on the circuit.
pub(crate) struct Town {
    pub name: String,
    pub kind: Kind,
    /// Arc length along the circuit's cross-sections where its main street
    /// starts and ends, in metres.
    pub span: (f32, f32),
    /// The main street's centreline, every few metres along the span.
    pub spine: Vec<SpinePoint>,
    /// Every side street's centreline, the same way.
    pub streets: Vec<Vec<SpinePoint>>,
    /// How far from the spine the farthest building reaches, in metres.
    pub reach: f32,
    /// A circle round everything, for cheap rejection.
    pub centre: Vec2,
    pub radius: f32,
    /// Every building, the town's own first and then its outskirts'.
    pub buildings: Vec<Building>,
    /// How many of [`Self::buildings`] are the town's own.
    pub core: usize,
    /// The junk, parked cars, signs and bales of its outskirts.
    pub props: Vec<Prop>,
    /// The ground its outskirts cover: fields, lawns, yards and car parks.
    pub lots: Vec<Lot>,
}

/// A town's stretch of the circuit, found by [`site`] from its plan, before
/// any building is placed.
#[derive(Clone, Debug)]
pub(crate) struct Site {
    pub kind: Kind,
    pub name: String,
    pub span: (f32, f32),
    /// Its street grid.
    pub plan: TownPlan,
}

/// `v` turned a quarter turn: `(x, y)` to `(-y, x)`.
pub(crate) fn perp(v: Vec2) -> Vec2 {
    Vec2::new(-v.y, v.x)
}

/// Distance from `p` to the segment `a`-`b`.
pub(crate) fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-9 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Arc length at each of `sections`, from 0 at the first.
pub(crate) fn arc_lengths(sections: &[CrossSection]) -> Vec<f32> {
    let mut s = Vec::with_capacity(sections.len());
    let mut total = 0.0;
    for (i, section) in sections.iter().enumerate() {
        if i > 0 {
            total += section.pos.distance(sections[i - 1].pos);
        }
        s.push(total);
    }
    s
}

/// Every building's footprint, grown by an apron so a pad reaches a little
/// past the walls - what [`crate::world::terrain_adapt::adapt`] levels. The
/// apron is narrowed wherever it would reach under a neighbour, so a
/// terraced row's pads never stamp one building's level into the next one's
/// floor.
pub(crate) fn footprints(towns: &[Town]) -> Vec<[Vec2; 4]> {
    const APRONS: [f32; 4] = [1.2, 0.6, 0.1, 0.0];
    let mut out = Vec::new();
    for town in towns {
        for (i, b) in town.buildings.iter().enumerate() {
            let grown = |apron: f32| Building {
                half: b.half + Vec2::splat(apron),
                ..b.clone()
            };
            let apron = APRONS
                .into_iter()
                .find(|&apron| {
                    let grown = grown(apron);
                    town.buildings
                        .iter()
                        .enumerate()
                        .all(|(j, other)| j == i || !layout::overlaps_by(&grown, other, 0.0))
                })
                .unwrap_or(0.0);
            out.push(grown(apron).corners());
        }
    }
    // A car park or a yard is levelled as one more pad.
    for town in towns {
        out.extend(
            town.lots
                .iter()
                .filter(|l| l.cover.levelled())
                .map(Lot::corners),
        );
    }
    out
}

/// Reads each building's ground-floor level and plinth depth off the
/// finished ground, once the pads are stamped into `terrain`.
pub(crate) fn settle(terrain: &Terrain, towns: &mut [Town]) {
    /// Samples across the footprint, each way, for the floor level: a
    /// terraced pad's middle piece can stand higher than its corners.
    const GRID: usize = 4;
    for building in towns.iter_mut().flat_map(|t| t.buildings.iter_mut()) {
        let across = perp(building.along);
        let inner = (building.half - Vec2::splat(0.3)).max(Vec2::splat(0.2));
        let mut base = f32::MIN;
        for i in 0..=GRID {
            for j in 0..=GRID {
                let u = (i as f32 / GRID as f32 * 2.0 - 1.0) * inner.x;
                let v = (j as f32 / GRID as f32 * 2.0 - 1.0) * inner.y;
                let p = building.centre + building.along * u + across * v;
                base = base.max(terrain.height(p.x, p.y));
            }
        }
        let outer = Building {
            half: building.half + Vec2::splat(0.8),
            ..building.clone()
        };
        let lowest = outer
            .corners()
            .iter()
            .chain(building.corners().iter())
            .map(|p| terrain.height(p.x, p.y))
            .fold(base, f32::min);
        building.base = base;
        building.foot = lowest - 0.6;
    }
    for prop in towns.iter_mut().flat_map(|t| t.props.iter_mut()) {
        prop.settle(terrain);
    }
}

/// How habitable the biome under `pos` is, from `0.0` (fully alpine rock or
/// dune) to `1.0` (neither).
fn habitability(terrain: &Terrain, pos: Vec2) -> f32 {
    let biome = terrain.field().biome();
    let harsh = biome
        .sample_archetype_weight(biomes::ALPINE as u8, pos.x, pos.y)
        .unwrap_or(0.0)
        + biome
            .sample_archetype_weight(biomes::DUNE as u8, pos.x, pos.y)
            .unwrap_or(0.0);
    (1.0 - harsh).clamp(0.0, 1.0)
}

/// A settlement's name, made up from `rng`.
fn town_name(rng: &mut Rng, kind: Kind) -> String {
    const HEADS: [&str; 24] = [
        "Ash", "Bram", "Cal", "Dun", "Elm", "Fair", "Gor", "Hal", "Ivy", "Kel", "Lin", "Mar",
        "Nor", "Oak", "Pen", "Rook", "Sal", "Thorn", "Wen", "Yar", "Brack", "Cor", "Hart", "Mill",
    ];
    const TAILS: [&str; 16] = [
        "ford", "by", "ton", "stead", "mere", "wick", "bury", "ham", "dale", "holm", "field",
        "bridge", "worth", "gate", "combe", "ley",
    ];
    const CITY_TAILS: [&str; 5] = ["chester", "port", "minster", "borough", "haven"];
    let head = HEADS[(rng.next_u64() % HEADS.len() as u64) as usize];
    let tail = if kind == Kind::City {
        CITY_TAILS[(rng.next_u64() % CITY_TAILS.len() as u64) as usize]
    } else {
        TAILS[(rng.next_u64() % TAILS.len() as u64) as usize]
    };
    format!("{head}{tail}")
}
