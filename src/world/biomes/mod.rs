//! Biome provinces: jittered Worley cells, an archetype table, and blended
//! borders between them.
//!
//! A smooth climate field alone gives a uniform mush - everywhere is a little
//! warmer or wetter than everywhere else, but nowhere reads as *somewhere*.
//! Jittered cellular (Worley 1996) regions fix that: the land is carved into
//! provinces with organic, non-repeating borders, each one committed to a
//! single archetype - alpine, mesa, savannah, boreal, dune or wetland - drawn
//! from the climate at its own centre.
//!
//! ## The `[u8; 4]` encoding
//!
//! [`super::WorldField::biome`] stores, per cell, up to two archetypes and
//! their weights:
//!
//! ```text
//! [dominant_archetype, dominant_weight, secondary_archetype, secondary_weight]
//! ```
//!
//! `dominant_weight + secondary_weight` always sums to exactly `255`. Deep
//! inside a province this is `[archetype, 255, anything, 0]` - the secondary
//! slot is only meaningful when its weight is nonzero. Within [`BORDER_BAND`]
//! metres of a province edge both slots carry real weight, ramping smoothly
//! from `[255, 0]` in the interior to `[128, 127]` (roughly) right on the
//! border. Two archetypes rather than four: the Worley border blend this
//! module implements is inherently a two-way affair (the current cell's
//! nearest and second-nearest feature points), so only two of the four bytes
//! are ever both live at once. [`super::Grid::sample_archetype_weight`] is the
//! read side that decodes this and interpolates it smoothly between grid
//! cells - read that doc comment before adding a third consumer of this
//! layer.
//!
//! ## Climate weighting
//!
//! Rather than a hard lookup from Worley cell to archetype - which produces
//! visible blotches wherever two adjacent cells happen to draw very different
//! archetypes - each cell's archetype is drawn from a probability
//! distribution shaped by two very-low-frequency noise fields sampled at that
//! cell's own feature point: a temperature-like field and a moisture-like
//! field, both in `[-1, 1]`. See [`climate_weights`] for the actual
//! temperature/moisture targets each archetype is drawn towards - roughly:
//! cold and wet pulls towards boreal, cold and merely damp towards alpine,
//! hot and dry towards dune, warm and dry towards mesa, hot and lightly moist
//! towards savannah, and anything mild and very wet towards wetland. This
//! doesn't remove blotchiness (two neighbouring cells can still roll
//! different archetypes under the same climate), but it does mean the
//! *overall* pattern reads as broad climate bands with variety inside them,
//! the way a real Whittaker diagram groups biomes by climate rather than
//! scattering them uniformly.
//!
//! ## Mountain massifs
//!
//! The alpine archetype is the one place this pass reaches into height: see
//! [`crate::terrain::alpine_ridge_term`], which adds a ridged-multifractal
//! massif on top of the ordinary analytic terrain, up to
//! [`WorldScale::mountain_height`] tall, wherever the mountain mask
//! ([`massif`]) says alpine country lies. The mask is the alpine weight
//! blurred over a good fraction of a province, so a massif climbs out of
//! foothills towards the province's core instead of standing at its border
//! as a wall - a 400 m peak cannot fade over the 80-odd metres a border
//! blend spans without a cliff.
//!
//! It's implemented as an addition inside `Terrain::height` rather than
//! folded into `Terrain::analytic_height` or written into the height residual
//! grid the way erosion (#29) works. Two reasons: `analytic_height` is
//! documented as the "no residual" baseline the game shipped with, and it has
//! no access to `WorldField` at all - keeping it that way means it stays a
//! pure function of `(x, z, seed)` with nothing else to reason about, which
//! several other methods (and a test) depend on. And the ridges themselves
//! are cheap to evaluate live from the mask, so only the mask - which needs
//! its neighbourhood to blur - is baked.

use macroquad::math::Vec2;

use crate::noise::{fbm, hash01};

use super::{WorldField, WorldScale};

mod massif;

pub(crate) use massif::{bake as bake_mask, MASK_ONE, MASSIF_SPACING};

/// Side length of one Worley cell at [`WorldScale::biome_size`] 1, in metres
/// - see [`Provinces`] for the size a world actually uses.
///
/// Large enough that a province reads as a real region you drive through for
/// a while - a few hundred metres - rather than a scattering of confetti.
const CELL_SIZE: f32 = 240.0;

/// How far a feature point can jitter off its cell's centre, as a fraction of
/// [`CELL_SIZE`].
///
/// Kept under `0.5` so a jittered point can never leave its own cell; that in
/// turn guarantees the true nearest and second-nearest feature points to any
/// world position are always found within the current cell and its 8
/// neighbours - [`nearest_two`] never needs to search further out.
const JITTER: f32 = 0.42;

/// Width of the border blend band at `biome_size` 1, in metres - the difference between the
/// second- and first-nearest Worley distances below which two archetypes mix
/// rather than one committing outright.
const BORDER_BAND: f32 = 80.0;

/// Frequency of the temperature and moisture fields at `biome_size` 1, in
/// cycles per metre.
///
/// `1 / 2600` - a period far larger than a single Worley cell, so climate
/// varies over several provinces at once rather than cell by cell. This is
/// what makes the result read as broad bands of related country rather than
/// archetypes scattered independently of each other.
const CLIMATE_FREQUENCY: f32 = 1.0 / 2600.0;

/// Spread, in temperature/moisture units, of each archetype's climate niche.
/// See [`climate_weights`].
const CLIMATE_SIGMA: f32 = 0.65;

// Salts keep every hashed quantity on its own independent stream, even though
// they all ultimately trace back to the same per-cell coordinate and seed.
const JITTER_X_SALT: u64 = 0x9C7A_1F4B_0011_2233;
const JITTER_Z_SALT: u64 = 0x2E58_D06C_4455_6677;
const PICK_SALT: u64 = 0x51A5_7EED_8899_AABB;
const TEMPERATURE_SALT: u64 = 0x7154_0F3E_CCDD_EEFF;
const MOISTURE_SALT: u64 = 0x33AA_99CC_1020_3040;

/// Offsets this pass's hashes from anything else that hashes the raw seed
/// (terrain shaping, course layout, ...).
const PROVINCE_SEED_SALT: u64 = 0x8106_ADE5_B10E_5EED;

/// The province geometry one world uses: [`CELL_SIZE`], [`BORDER_BAND`] and
/// [`CLIMATE_FREQUENCY`] stretched by its [`WorldScale::biome_size`], all
/// together, so a bigger province keeps the same proportion of border to
/// interior and climate still spans several provinces at once.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Provinces {
    cell_size: f32,
    border_band: f32,
    climate_frequency: f32,
    /// The world seed, already salted onto this pass's own stream.
    seed: u64,
}

impl Provinces {
    pub(crate) fn new(scale: &WorldScale, seed: u64) -> Self {
        let size = scale.biome_size;
        Self {
            cell_size: CELL_SIZE * size,
            border_band: BORDER_BAND * size,
            climate_frequency: CLIMATE_FREQUENCY / size,
            seed: seed ^ PROVINCE_SEED_SALT,
        }
    }

    /// Side length of one province cell, in metres.
    pub(crate) fn cell_size(&self) -> f32 {
        self.cell_size
    }
}

/// One biome archetype: a distinct kind of country the map can be made of.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Archetype {
    /// Human-readable identifier - shown in diagnostics (`--biome-tour`'s
    /// screenshot labels), not gameplay.
    pub name: &'static str,
    /// The `(temperature, moisture)` point in climate space this archetype is
    /// drawn towards. See [`climate_weights`].
    pub climate: (f32, f32),
    /// Tint blended into grass and dry scrub by
    /// [`crate::terrain::Terrain::surface_color`] - see that method's doc
    /// comment for why only those two layers take it, and
    /// [`crate::terrain::Terrain::biome_signal`] for how a point's colour is
    /// decoded from the two archetypes (and border weight) the biome grid
    /// actually stores per cell.
    pub color: macroquad::math::Vec3,
    /// Surface class written into [`super::WorldField::surface`] wherever this
    /// archetype is dominant. `0` is reserved for "no override" by
    /// `WorldField`'s own convention, so archetype classes start at `1`.
    pub surface_class: u8,
}

/// Index of the alpine archetype within [`ARCHETYPES`]. Its mountain massifs
/// (see [`massif`]) are the one archetype-specific effect wired into
/// [`crate::terrain::Terrain`]'s height so far, so callers need a stable way to name it without hard-coding `0`.
pub(crate) const ALPINE: usize = 0;
/// Index of the wetland archetype within [`ARCHETYPES`] - the other
/// archetype callers outside this module name directly, this time so the
/// roads pass (`crate::world::roads`) can penalise routing a road through
/// marsh without hard-coding `5`.
pub(crate) const WETLAND: usize = 5;
/// Index of the dune archetype within [`ARCHETYPES`] - true desert, the
/// other extreme `crate::world::settlements`' habitability score
/// penalises alongside alpine's bare rock.
pub(crate) const DUNE: usize = 4;

/// The archetype table. Order matters only in that it fixes each archetype's
/// index (and therefore the byte written into [`super::WorldField::biome`]
/// and [`super::WorldField::surface`]) - it plays no role in the climate
/// weighting or the Worley geometry.
pub(crate) const ARCHETYPES: [Archetype; 6] = [
    Archetype {
        name: "alpine",
        // Cold, and merely damp rather than sodden - real alpine ground sheds
        // water fast on bare rock and thin soil.
        climate: (-0.6, -0.1),
        color: macroquad::math::Vec3::new(0.55, 0.55, 0.58),
        surface_class: 1,
    },
    Archetype {
        name: "mesa",
        // Warm and dry, but short of desert - banded rock rather than dunes.
        climate: (0.35, -0.55),
        color: macroquad::math::Vec3::new(0.62, 0.35, 0.24),
        surface_class: 2,
    },
    Archetype {
        name: "savannah",
        // Hot with just enough moisture for grass cover between dry spells.
        climate: (0.55, -0.05),
        color: macroquad::math::Vec3::new(0.68, 0.58, 0.28),
        surface_class: 3,
    },
    Archetype {
        name: "boreal",
        // Cold and wet: taiga, not tundra.
        climate: (-0.75, 0.45),
        color: macroquad::math::Vec3::new(0.16, 0.30, 0.20),
        surface_class: 4,
    },
    Archetype {
        name: "dune",
        // Hot and the driest niche on the table - true desert.
        climate: (0.8, -0.85),
        color: macroquad::math::Vec3::new(0.80, 0.68, 0.45),
        surface_class: 5,
    },
    Archetype {
        name: "wetland",
        // Mild and the wettest niche on the table - marsh, not rainforest.
        climate: (0.25, 0.85),
        color: macroquad::math::Vec3::new(0.30, 0.42, 0.28),
        surface_class: 6,
    },
];

/// One Worley feature point's cell coordinate and distance to the query
/// position, in metres.
#[derive(Clone, Copy)]
struct Feature {
    cx: i32,
    cz: i32,
    dist: f32,
}

/// The jittered feature point belonging to Worley cell `(cx, cz)`.
///
/// A pure function of the cell coordinate and seed - no accumulation, no
/// dependence on evaluation order - so it can be called as many times as
/// convenient (once per neighbour per query position) without any risk of
/// drifting between calls.
fn feature_point(cx: i32, cz: i32, provinces: &Provinces) -> Vec2 {
    let (seed, cell) = (provinces.seed, provinces.cell_size);
    let jx = hash01(cx, cz, seed ^ JITTER_X_SALT) - 0.5;
    let jz = hash01(cx, cz, seed ^ JITTER_Z_SALT) - 0.5;
    let center_x = (cx as f32 + 0.5) * cell;
    let center_z = (cz as f32 + 0.5) * cell;
    Vec2::new(center_x + jx * JITTER * cell, center_z + jz * JITTER * cell)
}

/// The nearest (F1) and second-nearest (F2) Worley feature points to a world
/// position, searching the containing cell and its 8 neighbours.
///
/// This is exhaustive rather than a fixed-order accumulation over a growing
/// set - every one of the 9 candidates is checked and only the closest two are
/// kept - so the result depends only on `(x, z, seed)`, never on the order the
/// 9 neighbours happen to be visited in.
fn nearest_two(x: f32, z: f32, provinces: &Provinces) -> (Feature, Feature) {
    let base_cx = (x / provinces.cell_size).floor() as i32;
    let base_cz = (z / provinces.cell_size).floor() as i32;

    let mut best = Feature {
        cx: base_cx,
        cz: base_cz,
        dist: f32::MAX,
    };
    let mut second = best;

    for dz in -1..=1 {
        for dx in -1..=1 {
            let cx = base_cx + dx;
            let cz = base_cz + dz;
            let point = feature_point(cx, cz, provinces);
            let ddx = point.x - x;
            let ddz = point.y - z;
            let dist = (ddx * ddx + ddz * ddz).sqrt();
            if dist < best.dist {
                second = best;
                best = Feature { cx, cz, dist };
            } else if dist < second.dist {
                second = Feature { cx, cz, dist };
            }
        }
    }

    (best, second)
}

/// Whittaker-style climate weighting: how strongly each archetype is pulled
/// towards a given `(temperature, moisture)` point, normalised to sum to 1.
///
/// Each archetype has a target point in climate space (see [`ARCHETYPES`])
/// and gets a Gaussian bump around it; the closer the query point sits to an
/// archetype's niche, the more of the probability mass it takes. This is a
/// deliberately soft, overlapping mapping rather than a hard
/// nearest-neighbour lookup - a real Whittaker diagram's regions have fuzzy
/// edges too, and a hard lookup here would show up as sharp climate-driven
/// bands on top of the Worley cell borders, doubling up on the very seams
/// this module exists to avoid.
fn climate_weights(temperature: f32, moisture: f32) -> [f32; ARCHETYPES.len()] {
    let mut raw = [0.0f32; ARCHETYPES.len()];
    for (i, archetype) in ARCHETYPES.iter().enumerate() {
        let (ct, cm) = archetype.climate;
        let dt = temperature - ct;
        let dm = moisture - cm;
        raw[i] = (-(dt * dt + dm * dm) / (2.0 * CLIMATE_SIGMA * CLIMATE_SIGMA)).exp();
    }
    let sum: f32 = raw.iter().sum();
    let normaliser = sum.max(1e-6);
    let mut weights = raw;
    for w in &mut weights {
        *w /= normaliser;
    }
    weights
}

/// Picks an archetype index from a discrete probability distribution, given a
/// uniform draw `u` in `[0, 1)`.
fn pick_archetype(weights: [f32; ARCHETYPES.len()], u: f32) -> usize {
    let mut cumulative = 0.0;
    for (i, w) in weights.iter().enumerate() {
        cumulative += w;
        if u < cumulative {
            return i;
        }
    }
    // Floating point rounding can leave `cumulative` a hair under 1.0; fall
    // back to the last archetype rather than panicking on an out-of-range
    // index.
    ARCHETYPES.len() - 1
}

/// The archetype a Worley cell's feature point draws, from the climate at its
/// own position.
///
/// A pure function of `(cx, cz, seed)`: the feature point's jitter, the
/// climate sample at that point, and the weighted pick all come from the same
/// two coordinates, so calling this twice for the same cell always agrees.
fn archetype_for_cell(cx: i32, cz: i32, provinces: &Provinces) -> usize {
    let (seed, frequency) = (provinces.seed, provinces.climate_frequency);
    let point = feature_point(cx, cz, provinces);
    let temperature = fbm(
        point.x * frequency,
        point.y * frequency,
        seed ^ TEMPERATURE_SALT,
        3,
        0.5,
    );
    let moisture = fbm(
        point.x * frequency,
        point.y * frequency,
        seed ^ MOISTURE_SALT,
        3,
        0.5,
    );
    let weights = climate_weights(temperature, moisture);
    let u = hash01(cx, cz, seed ^ PICK_SALT);
    pick_archetype(weights, u)
}

/// The `[u8; 4]` biome cell for a world position - see the module doc comment
/// for the encoding.
fn biome_cell(x: f32, z: f32, provinces: &Provinces) -> [u8; 4] {
    let (f1, f2) = nearest_two(x, z, provinces);
    let primary = archetype_for_cell(f1.cx, f1.cz, provinces) as u8;
    let secondary = archetype_for_cell(f2.cx, f2.cz, provinces) as u8;

    let gap = (f2.dist - f1.dist).max(0.0);
    // 0 deep inside a province (fully committed to `primary`), ramping to 1
    // right on the border (an even 50/50 split with `secondary`).
    let border = 1.0 - (gap / provinces.border_band).clamp(0.0, 1.0);
    let secondary_weight = (border * 0.5 * 255.0).round().clamp(0.0, 255.0) as u8;
    let primary_weight = 255 - secondary_weight;

    [primary, primary_weight, secondary, secondary_weight]
}

/// Populates `field`'s biome, surface and mountain-mask grids from Worley
/// provinces sized by the field's own [`WorldScale`].
///
/// Call once, right after [`WorldField::empty`] - see
/// [`crate::terrain::Terrain::new`]. Every cell is written independently as a
/// pure function of its own world position and `seed`, so the loop order
/// below is a convenience, not a determinism requirement: running this twice
/// against the same seed always produces byte-identical grids (see the
/// `generation_is_deterministic` test).
pub(crate) fn generate(field: &mut WorldField, seed: u64) {
    let provinces = Provinces::new(field.scale(), seed);

    let biome_resolution = field.biome().resolution();
    for iz in 0..biome_resolution {
        for ix in 0..biome_resolution {
            let (x, z) = field.biome().world_pos(ix, iz);
            let cell = biome_cell(x, z, &provinces);
            field.biome_mut().set_at(ix, iz, cell);
        }
    }

    // The surface grid is coarser in spacing than a province border needs -
    // it only has to say which archetype's surface class is nominally
    // underfoot here, for later road-surfacing work to read - so it uses the
    // dominant (nearest-feature) archetype only, skipping the border blend
    // entirely.
    let surface_resolution = field.surface().resolution();
    for iz in 0..surface_resolution {
        for ix in 0..surface_resolution {
            let (x, z) = field.surface().world_pos(ix, iz);
            let (f1, _f2) = nearest_two(x, z, &provinces);
            let archetype = archetype_for_cell(f1.cx, f1.cz, &provinces);
            field
                .surface_mut()
                .set_at(ix, iz, ARCHETYPES[archetype].surface_class);
        }
    }

    massif::bake(field.massif_mut(), &provinces);
}

/// The archetype that dominates `(x, z)`: its nearest province's, read
/// straight from the Worley cells rather than a baked grid.
pub(crate) fn dominant_archetype(x: f32, z: f32, provinces: &Provinces) -> usize {
    let (f1, _) = nearest_two(x, z, provinces);
    archetype_for_cell(f1.cx, f1.cz, provinces)
}

#[cfg(test)]
mod tests;
