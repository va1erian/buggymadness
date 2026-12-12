//! The baked residual field a course's terrain sits on top of.
//!
//! [`crate::terrain::Terrain`] is a pure function of `(x, z)` - stateless and
//! infinite, which is what lets the physics and the renderer sample exactly the
//! same ground. That purity is also the ceiling on what it can express: erosion
//! needs water routed across the whole map before it knows how deep to cut here;
//! a road needs to know where it is going before it knows its height here. None
//! of that fits in a function with no memory of anywhere else.
//!
//! `WorldField` is the memory. It is a set of coarse grids, written once by
//! the pre-generation passes over a bounded [`Area`] and sampled as a second
//! term added to the analytic height - so the physics still calls one
//! function, that function just gained a residual on top of the noise.
//! Outside the area the residual fades to zero and the world reverts to pure
//! analytic terrain: still infinite, just uninhabited.
//!
//! The area is not fixed: it is a square round the country the race circuit
//! was scouted in (see [`circuit::scout`]), a few hundred metres past the
//! lap's own extent, so only the ground the race can reach is baked. What
//! this module settles is the shape every pass writes into: the grid
//! resolutions and units, the interpolation the physics can trust, and the
//! sparse overlay road and building stamps use.

pub(crate) mod biomes;
pub(crate) mod caves;
pub(crate) mod circuit;
pub(crate) mod erosion;
mod gen_params;
mod grid;
mod overlay;
pub(crate) mod road_geometry;
pub(crate) mod roads;
mod scale;
pub(crate) mod settlements;
pub(crate) mod structures;
pub(crate) mod terrain_adapt;
pub(crate) mod watercourses;

use std::collections::hash_map::DefaultHasher;

use macroquad::math::Vec2;
use std::hash::{Hash, Hasher};

pub use grid::Grid;
// #32's road_geometry pass is OverlayCell's first real constructor - #36
// (terrain adaptation) will be the second.
pub use gen_params::{GenParams, Knob, WorldSpec, KNOBS};
pub use overlay::{Overlay, OverlayCell};
pub use scale::WorldScale;

/// Spacing of the coarse height, flow and surface grids, in metres.
const COARSE_SPACING: f32 = 4.0;

/// Spacing of the biome grid, in metres.
///
/// Coarser than the other layers - biome identity does not need metre
/// precision - but over the same square, so a lookup on one layer always
/// has a corresponding lookup on every other.
const BIOME_SPACING: f32 = 16.0;

/// How far past the baked area the mountain mask reaches, in metres: as far
/// as the far terrain ring draws from anywhere near the lap, so the massifs
/// stand on the horizon too, not only inside the area.
const MASSIF_REACH: f32 = 4_000.0;

/// The square a world's field is baked over - see [`WorldField`]. Its centre
/// and half-side are whole multiples of [`Area::SNAP`] metres, so every
/// grid's sample points fall on the same world lattice whatever the area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub centre: Vec2,
    pub half_extent: f32,
}

impl Area {
    /// What an area's centre and half-side are rounded to, in metres: the
    /// mountain mask's spacing, a multiple of every other grid's.
    pub const SNAP: f32 = 32.0;

    /// The ~4 km square centred on the origin a test field is built over.
    pub const DEFAULT: Area = Area {
        centre: Vec2::ZERO,
        half_extent: 2048.0,
    };

    /// The square centred near `centre`, at least `half_extent` metres
    /// half-side, snapped to [`Self::SNAP`].
    pub fn around(centre: Vec2, half_extent: f32) -> Self {
        let snap = |v: f32| (v / Self::SNAP).round() * Self::SNAP;
        Self {
            centre: Vec2::new(snap(centre.x), snap(centre.y)),
            half_extent: (half_extent / Self::SNAP).ceil() * Self::SNAP,
        }
    }

    /// Sample points across a grid of `spacing` metres over this area.
    fn resolution(&self, spacing: f32) -> usize {
        (self.half_extent * 2.0 / spacing).round() as usize + 1
    }
}

/// Distance in from the arena's edge over which the height residual fades back
/// to zero, in metres.
///
/// A hard cutoff would show as a visible seam where the world flips from
/// "generated" to "wild"; fading it out over a few hundred metres means
/// nothing ever gets close enough to see that edge.
pub(crate) const EDGE_FADE: f32 = 300.0;

/// How much of [`EDGE_FADE`]'s taper remains at `(x, z)` for an arena of
/// `half_extent` metres round `centre`, from `1.0` deep inside to `0.0` at
/// and past the edge - the same treatment [`WorldField::height_residual_at`] applies to
/// the coarse grid, generalised so anything else keyed to the "outside the
/// arena, reverts to pure analytic terrain" boundary (the alpine ridge term
/// and the biome colour tint, both reading the biome grid's own,
/// differently-sized arena) fades out the same graceful way instead of
/// hard-cutting at a grid's edge. A hard cutoff on any one of these was
/// invisible as long as nothing ever rendered far enough to reach it; the
/// long-distance terrain ring (`chunks::ChunkSpec::LOD1`) is the first thing
/// that does.
pub(crate) fn edge_fade(centre: Vec2, half_extent: f32, x: f32, z: f32) -> f32 {
    let distance_from_edge = half_extent - (x - centre.x).abs().max((z - centre.y).abs());
    (distance_from_edge / EDGE_FADE).clamp(0.0, 1.0)
}

/// How many threads a generation pass may fan out over: every core, or
/// `GEN_THREADS` if it is set (`--pregen-bench` uses it to time a sketch
/// the way a phone's one or two spare cores would build one). Every pass
/// that fans out joins its results in a fixed order, so the world never
/// depends on it.
pub(crate) fn generation_threads() -> usize {
    static THREADS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *THREADS.get_or_init(|| {
        std::env::var("GEN_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()))
            .max(1)
    })
}

/// The baked residual field. See the module documentation for what problem
/// this solves and why now is when it is worth solving it.
pub struct WorldField {
    seed: u64,
    /// Metres, stored as centimetres in an `i16` so the field hash in
    /// [`Self::content_hash`] is comparing exact integers rather than floats
    /// that drifted in the last bit between two runs.
    height_residual: Grid<i16>,
    /// Log-scaled drainage area once hydrology (a later issue) writes it.
    flow: Grid<u16>,
    /// Surface class once road surfacing (a later issue) writes it. `0` is the
    /// default terrain surface.
    surface: Grid<u8>,
    /// Per-cell biome archetype weights once biome provinces (a later issue)
    /// write them.
    biome: Grid<[u8; 4]>,
    /// Where mountain massifs stand, `0..=MASK_ONE`, over a much bigger
    /// square than the other layers - see [`biomes`]' `massif` module.
    massif: Grid<i16>,
    /// Sparse road and building-pad corrections. See [`Overlay`].
    overlay: Overlay,
    /// How big this world's natural features are. Every pass reads it from
    /// here, so a world can never be half one scale and half another.
    scale: WorldScale,
}

impl WorldField {
    /// A field with every coarse layer at its zero value and an empty overlay:
    /// what the game runs on before any generation pass has written into it.
    /// [`Self::height_residual_at`] returns exactly `0.0` everywhere on a field
    /// built this way, so [`Terrain::height`](crate::terrain::Terrain::height)
    /// is unchanged from the pure analytic terrain until something populates
    /// it.
    pub fn empty(seed: u64) -> Self {
        Self::with_scale(seed, WorldScale::default())
    }

    /// [`Self::empty`], for a world of the given feature scale, over
    /// [`Area::DEFAULT`].
    pub fn with_scale(seed: u64, scale: WorldScale) -> Self {
        Self::over(seed, scale, Area::DEFAULT)
    }

    /// [`Self::empty`], for a world of the given feature scale baked over
    /// `area`. The mountain mask reaches [`MASSIF_REACH`] further.
    pub fn over(seed: u64, scale: WorldScale, area: Area) -> Self {
        let coarse = area.resolution(COARSE_SPACING);
        let biome = area.resolution(BIOME_SPACING);
        let massif = Area {
            centre: area.centre,
            half_extent: area.half_extent + MASSIF_REACH,
        }
        .resolution(biomes::MASSIF_SPACING);
        Self {
            seed,
            height_residual: Grid::filled_around(area.centre, coarse, COARSE_SPACING, 0i16),
            flow: Grid::filled_around(area.centre, coarse, COARSE_SPACING, 0u16),
            surface: Grid::filled_around(area.centre, coarse, COARSE_SPACING, 0u8),
            biome: Grid::filled_around(area.centre, biome, BIOME_SPACING, [0u8; 4]),
            massif: Grid::filled_around(area.centre, massif, biomes::MASSIF_SPACING, 0i16),
            overlay: Overlay::new(),
            scale: scale.sanitised(),
        }
    }

    /// The square the field was baked over.
    pub fn area(&self) -> Area {
        Area {
            centre: self.height_residual.centre(),
            half_extent: self.height_residual.half_extent(),
        }
    }

    /// Whether `p` lies at least `margin` metres inside the baked area.
    pub fn inside(&self, p: Vec2, margin: f32) -> bool {
        let area = self.area();
        let d = (p - area.centre).abs();
        d.x.max(d.y) <= area.half_extent - margin
    }

    pub fn scale(&self) -> &WorldScale {
        &self.scale
    }

    /// What the coarse grids and the mountain mask take in memory, in bytes.
    pub fn grid_bytes(&self) -> usize {
        self.height_residual.bytes()
            + self.flow.bytes()
            + self.surface.bytes()
            + self.biome.bytes()
            + self.massif.bytes()
    }

    /// The square the coarse layers cover, as its least and greatest corners.
    pub fn bounds(&self) -> (Vec2, Vec2) {
        let area = self.area();
        let half = Vec2::splat(area.half_extent);
        (area.centre - half, area.centre + half)
    }

    /// How strongly a mountain massif claims `(x, z)`, `0.0..=1.0`: a C1
    /// sample of the mountain mask, faded out towards the mask's own edge.
    pub fn massif_at(&self, x: f32, z: f32) -> f32 {
        let Some(raw) = self.massif.sample_height_metres(x, z) else {
            return 0.0;
        };
        // `sample_height_metres` reads centimetres; the mask stores
        // `MASK_ONE` for full strength.
        let mask = (raw * 100.0 / biomes::MASK_ONE).clamp(0.0, 1.0);
        mask * self.massif.fade(x, z)
    }

    pub fn massif(&self) -> &Grid<i16> {
        &self.massif
    }

    pub fn massif_mut(&mut self) -> &mut Grid<i16> {
        &mut self.massif
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The height residual to add to the analytic base at `(x, z)`, in metres.
    ///
    /// `0.0` outside the arena, so the analytic function is all that is left
    /// past its edge; inside, a Catmull-Rom bicubic sample of the coarse grid
    /// (see [`Grid::sample_height_metres`]), faded towards `0.0` over
    /// [`EDGE_FADE`] metres as the edge approaches.
    pub fn height_residual_at(&self, x: f32, z: f32) -> f32 {
        let Some(raw) = self.height_residual.sample_height_metres(x, z) else {
            return 0.0;
        };
        raw * self.height_residual.fade(x, z)
    }

    pub fn height_residual(&self) -> &Grid<i16> {
        &self.height_residual
    }

    pub fn height_residual_mut(&mut self) -> &mut Grid<i16> {
        &mut self.height_residual
    }

    pub fn flow(&self) -> &Grid<u16> {
        &self.flow
    }

    pub fn flow_mut(&mut self) -> &mut Grid<u16> {
        &mut self.flow
    }

    pub fn surface(&self) -> &Grid<u8> {
        &self.surface
    }

    pub fn surface_mut(&mut self) -> &mut Grid<u8> {
        &mut self.surface
    }

    pub fn biome(&self) -> &Grid<[u8; 4]> {
        &self.biome
    }

    pub fn biome_mut(&mut self) -> &mut Grid<[u8; 4]> {
        &mut self.biome
    }

    pub fn overlay(&self) -> &Overlay {
        &self.overlay
    }

    pub fn overlay_mut(&mut self) -> &mut Overlay {
        &mut self.overlay
    }

    /// A hash of every layer's raw contents, seed included.
    ///
    /// The generation passes that will fill this field in (erosion, biome
    /// provinces, roads, ...) accumulate floating point sums whose last bit
    /// depends on the order operations happen in - this is the test hook that
    /// catches it if one of them stops being deterministic: two runs of the
    /// same seed through the same passes must produce the same hash.
    pub fn content_hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.seed.hash(&mut hasher);
        self.height_residual.hash_into(&mut hasher);
        self.flow.hash_into(&mut hasher);
        self.surface.hash_into(&mut hasher);
        self.biome.hash_into(&mut hasher);
        self.massif.hash_into(&mut hasher);
        self.overlay.hash_into(&mut hasher);
        hasher.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_field_adds_nothing() {
        let field = WorldField::empty(1);
        for &(x, z) in &[(0.0, 0.0), (500.0, -300.0), (-1800.0, 1800.0)] {
            assert_eq!(field.height_residual_at(x, z), 0.0);
        }
    }

    #[test]
    fn the_residual_fades_to_zero_before_the_arena_edge() {
        let mut field = WorldField::empty(1);
        // A uniform 5 m rise across the whole grid, so any fade purely reflects
        // distance from the edge rather than where the rise happens to be.
        let resolution = field.height_residual().resolution();
        for iz in 0..resolution {
            for ix in 0..resolution {
                field.height_residual_mut().set_at(ix, iz, 500);
            }
        }

        let half = field.height_residual().half_extent();
        assert!(
            (field.height_residual_at(0.0, 0.0) - 5.0).abs() < 1e-3,
            "the arena centre should see the full residual"
        );
        assert_eq!(
            field.height_residual_at(0.0, half + 10.0),
            0.0,
            "past the arena edge nothing should carry over"
        );
        let near_edge = field.height_residual_at(0.0, half - 5.0);
        assert!(
            near_edge > 0.0 && near_edge < 5.0,
            "near the edge the residual should be fading, not full strength: got {near_edge}"
        );
    }

    #[test]
    fn two_fields_from_the_same_seed_hash_identically() {
        let a = WorldField::empty(42);
        let b = WorldField::empty(42);
        assert_eq!(a.content_hash(), b.content_hash());
    }

    #[test]
    fn a_written_cell_changes_the_hash() {
        let baseline = WorldField::empty(42).content_hash();

        let mut field = WorldField::empty(42);
        field.height_residual_mut().set_at(4, 4, 1);
        assert_ne!(
            field.content_hash(),
            baseline,
            "writing a cell did not change the hash"
        );

        let mut field = WorldField::empty(42);
        field.overlay_mut().set(
            0.0,
            0.0,
            OverlayCell {
                height: 1.0,
                weight: 1.0,
                surface: 1,
            },
        );
        assert_ne!(
            field.content_hash(),
            baseline,
            "writing an overlay cell did not change the hash"
        );
    }

    #[test]
    fn an_overlay_stamp_at_full_weight_wins_outright() {
        // Exercises the same lookup crate::terrain::Terrain::height uses,
        // without needing a real Terrain: get() plus a weighted blend.
        let mut field = WorldField::empty(1);
        field.overlay_mut().set(
            10.0,
            10.0,
            OverlayCell {
                height: 99.0,
                weight: 1.0,
                surface: 5,
            },
        );

        let base = 3.0; // whatever the analytic height + residual happened to be
        let cell = field.overlay().get(10.0, 10.0).unwrap();
        let blended = base + (cell.height - base) * cell.weight;
        assert_eq!(blended, 99.0);
    }
}
