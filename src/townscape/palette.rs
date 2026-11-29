//! The colours a town is built in, which follow the country it stands in.

use macroquad::prelude::*;

use crate::terrain::Terrain;
use crate::world::biomes;
use crate::world::settlements::{Town, Use};

/// Stone for plinths and church walls.
pub(super) const STONE: Vec3 = Vec3::new(0.50, 0.47, 0.42);
/// Window glass, dark so a facade reads at a distance.
pub(super) const GLASS: Vec3 = Vec3::new(0.13, 0.17, 0.22);
/// Doors and shop frames.
pub(super) const WOOD: Vec3 = Vec3::new(0.30, 0.20, 0.13);
/// Flat roofs and rooftop plant.
pub(super) const ROOFING: Vec3 = Vec3::new(0.30, 0.30, 0.31);

/// What a building surface is made of, carried in its vertices' alpha for
/// the world shader to paint it by - see `shaders::facade`. Read there as
/// tenths, so each must stay a whole tenth apart from the others.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Code {
    Roofing,
    Timber,
    Glass,
    Tiles,
    Stone,
    Brick,
    Plaster,
    /// Left in its own flat paint: awnings, plant, belfry openings.
    Paint,
}

impl Code {
    pub(super) fn alpha(self) -> f32 {
        match self {
            Code::Roofing => 0.2,
            Code::Timber => 0.3,
            Code::Glass => 0.4,
            Code::Tiles => 0.5,
            Code::Stone => 0.6,
            Code::Brick => 0.7,
            Code::Plaster => 0.8,
            Code::Paint => 1.0,
        }
    }

    /// What a wall of colour `wall` is built of: brick where it is
    /// brick-red, rendered plaster otherwise.
    pub(super) fn for_wall(wall: Vec3) -> Code {
        if wall.x > wall.y * 1.5 && wall.x > wall.z * 1.8 {
            Code::Brick
        } else {
            Code::Plaster
        }
    }
}

/// Every colour one town's buildings choose from.
pub(super) struct Palette {
    walls: &'static [Vec3],
    roofs: &'static [Vec3],
    blocks: &'static [Vec3],
    pub(super) awnings: &'static [Vec3],
}

const TEMPERATE_WALLS: [Vec3; 7] = [
    Vec3::new(0.87, 0.83, 0.72),
    Vec3::new(0.91, 0.90, 0.86),
    Vec3::new(0.80, 0.65, 0.42),
    Vec3::new(0.86, 0.73, 0.67),
    Vec3::new(0.88, 0.81, 0.56),
    Vec3::new(0.63, 0.61, 0.57),
    Vec3::new(0.63, 0.33, 0.25),
];
const TEMPERATE_ROOFS: [Vec3; 4] = [
    Vec3::new(0.62, 0.27, 0.17),
    Vec3::new(0.26, 0.28, 0.32),
    Vec3::new(0.46, 0.29, 0.19),
    Vec3::new(0.49, 0.19, 0.15),
];
const DESERT_WALLS: [Vec3; 4] = [
    Vec3::new(0.83, 0.67, 0.49),
    Vec3::new(0.89, 0.80, 0.64),
    Vec3::new(0.76, 0.56, 0.38),
    Vec3::new(0.93, 0.89, 0.80),
];
const DESERT_ROOFS: [Vec3; 2] = [Vec3::new(0.66, 0.40, 0.25), Vec3::new(0.72, 0.58, 0.42)];
const ALPINE_WALLS: [Vec3; 4] = [
    Vec3::new(0.56, 0.54, 0.50),
    Vec3::new(0.46, 0.33, 0.22),
    Vec3::new(0.88, 0.87, 0.83),
    Vec3::new(0.62, 0.50, 0.36),
];
const ALPINE_ROOFS: [Vec3; 2] = [Vec3::new(0.22, 0.23, 0.26), Vec3::new(0.34, 0.24, 0.17)];
const BLOCKS: [Vec3; 6] = [
    Vec3::new(0.67, 0.67, 0.65),
    Vec3::new(0.78, 0.71, 0.56),
    Vec3::new(0.56, 0.31, 0.23),
    Vec3::new(0.36, 0.42, 0.48),
    Vec3::new(0.86, 0.86, 0.84),
    Vec3::new(0.50, 0.52, 0.50),
];
const AWNINGS: [Vec3; 5] = [
    Vec3::new(0.70, 0.12, 0.10),
    Vec3::new(0.10, 0.40, 0.25),
    Vec3::new(0.12, 0.25, 0.55),
    Vec3::new(0.85, 0.62, 0.12),
    Vec3::new(0.85, 0.85, 0.82),
];

impl Palette {
    /// The palette for the country `town` stands in.
    pub(super) fn for_town(terrain: &Terrain, town: &Town) -> Self {
        let (walls, roofs): (&'static [Vec3], &'static [Vec3]) =
            match crate::world::circuit::dominant_biome(terrain, town.centre) {
                biomes::DUNE => (&DESERT_WALLS, &DESERT_ROOFS),
                biomes::ALPINE => (&ALPINE_WALLS, &ALPINE_ROOFS),
                _ => (&TEMPERATE_WALLS, &TEMPERATE_ROOFS),
            };
        Self {
            walls,
            roofs,
            blocks: &BLOCKS,
            awnings: &AWNINGS,
        }
    }

    /// A building's wall colour, from its `tone`.
    pub(super) fn wall(&self, kind: Use, tone: u32) -> Vec3 {
        match kind {
            Use::Church => STONE * 1.25,
            Use::Block => pick(self.blocks, tone),
            Use::House | Use::Shop => pick(self.walls, tone),
        }
    }

    pub(super) fn roof(&self, tone: u32) -> Vec3 {
        pick(self.roofs, tone >> 8)
    }
}

/// One of `colours`, chosen by `tone`, with a little variation of its own so
/// two neighbours in the same colour are still told apart.
pub(super) fn pick(colours: &[Vec3], tone: u32) -> Vec3 {
    let base = colours[tone as usize % colours.len()];
    let shade = 0.92 + ((tone >> 16) & 0xFF) as f32 / 255.0 * 0.14;
    base * shade
}
