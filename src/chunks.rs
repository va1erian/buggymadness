//! Terrain mesh streaming.
//!
//! The heightfield is infinite, so the visible part of it is tessellated into
//! fixed-size chunks that are built on demand and cached. Chunks are only ever
//! rebuilt when the seed changes; as the buggy drives, chunks that fall outside
//! the view radius are dropped and new ones are built at the leading edge.
//!
//! Two lighting terms are baked into each chunk at build time and carried in the
//! otherwise unused texture coordinate: how much sky the point can see, and
//! whether a ridge stands between it and the sun. Both are marched against the
//! analytic heightfield, so terrain shadows are smooth at any distance and cost
//! nothing per frame - the shadow map is left to handle moving objects, which is
//! what it is actually good at.
//!
//! Of those two, only the sun term actually depends on the sun - sky openness is
//! a property of the terrain's shape alone. So when the sun moves (it is a
//! tuning-panel value now), [`ChunkCache`] does not clear itself and pay for a
//! full rebuild of a world that has not otherwise changed: it walks the already-
//! built vertex buffers and rewrites just that one baked term, a few chunks per
//! call, nearest to the buggy first. Geometry, albedo and sky openness are
//! untouched, and the ground under the buggy is never missing while it happens.

use std::collections::HashMap;

use macroquad::color::Color;
use macroquad::math::{Quat, Vec2, Vec3};
use macroquad::models::{Mesh, Vertex};

use crate::config::{
    CHUNK_CELLS, CHUNK_RADIUS, CHUNK_SIZE, FAR_RADIUS, FAR_TILE_CELLS, FAR_TILE_SIZE, WATER_LEVEL,
};
use crate::mesh::MeshBuilder;
use crate::noise::Rng;
use crate::ribbon::{self, Kind};
use crate::terrain::Terrain;
use crate::world::{biomes, road_geometry};

/// Half-angle of the cone [`ChunkCache::meshes_visible`] treats as
/// "in front of the camera," before a tile's own angular width is added on
/// top. Comfortably past the camera's actual horizontal half-FOV (~40-45
/// degrees at the game's vertical FOV and a widescreen aspect, plus a
/// little more under boost) so panning, camera lag, and anything else that
/// makes the view direction wobble relative to the streaming centre never
/// costs a visible pop at the screen edge - the margin is there to be
/// wasteful in the camera's favour, not to be tight.
const FAR_RING_CULL_HALF_ANGLE: f32 = 65.0 * std::f32::consts::PI / 180.0;

/// Integer chunk coordinate on a [`ChunkSpec`]'s own grid - two caches at
/// different tile sizes both use `(0, 0)` for the tile straddling the world
/// origin, but disagree on how many metres that tile spans, so an id is only
/// ever meaningful alongside the spec it came from.
type ChunkId = (i32, i32);

/// Tile size, tessellation, lighting-lattice spacing, scenery presence and
/// streaming radius for one level of detail's chunk mesher.
///
/// A single [`ChunkCache`] is built against one spec at a time - a multi-
/// resolution view of the world is several caches, one per LOD level, not
/// one cache that varies internally - though [`ChunkCache::set_spec`] can
/// swap it for another spec at the *same* level later, for parameters the
/// tuning panel exposes live (see [`ChunkSpec::lod1_tuned`]). [`ChunkSpec::LOD0`] is
/// exactly today's `CHUNK_SIZE`/`CHUNK_CELLS`/`CHUNK_RADIUS`/`LIGHTMAP_STEP`,
/// so building against it is byte-for-byte identical to the mesher before
/// this type existed - see `chunks::tests` for the regression coverage that
/// pins that down.
#[derive(Clone, Copy)]
pub(crate) struct ChunkSpec {
    /// Metres per side of one tile.
    pub tile_size: f32,
    /// Grid cells per side (so `cells + 1` vertices per side).
    pub cells: usize,
    /// Spacing, in cells, of the baked sky/sun lighting lattice - see
    /// [`Lattice`].
    pub lightmap_step: usize,
    /// Whether tiles at this level scatter boulders, shrubs and trees.
    /// `false` for a coarse, far-distance ring: scenery that would be a
    /// handful of pixels or entirely below the fog line is not worth the
    /// build cost, and it stays exclusively LOD0's job to keep a single
    /// texture-free budget for what "near the buggy" looks like.
    pub scenery: bool,
    /// How many tiles out from the streaming centre this level reaches, in
    /// tile units (so a radius of 5 covers an 11x11 tile square).
    pub radius: i32,
    /// Half-extent, in world metres from the streaming centre, of a square
    /// region this level skips entirely - never built, never kept. `0.0` for
    /// a level with nothing finer layered inside it (LOD0). A coarser ring
    /// sets this to (approximately) the finer level's own coverage, so the
    /// two never draw overlapping ground: without it, every tile the coarse
    /// ring builds under the near ring would be pure waste - built,
    /// streamed, and drawn for geometry the finer tiles already cover and
    /// depth-occlude - and worse, on ground curved enough that the two
    /// levels' independently-interpolated surfaces disagree between their
    /// vertices, the coarse tile can win the depth test in patches and flash
    /// through the near, correct ground. Approximate on purpose: exact,
    /// gap-free stitching between the two grids is `#63`'s job (geomorphing
    /// the seam), not this filter's - this just needs to firmly favour a
    /// sliver of overlap over any gap.
    pub inner_exclude: f32,
    /// How much *smaller* a square a tile must retreat into before it is
    /// actually dropped, relative to [`Self::inner_exclude`] - a tile is
    /// skipped from building as soon as it is fully inside the `inner_exclude`
    /// square, but a tile that is already built stays built until it is fully
    /// inside the tighter `inner_exclude - inner_exclude_drop_margin` square.
    /// That gap is a dead zone a tile can sit in indefinitely without
    /// flipping: without it, a camera whose distance to a tile happens to
    /// sit right at the boundary can flip that same tile between built and
    /// dropped on consecutive frames as ordinary floating-point jitter in
    /// the streaming centre crosses back and forth over one single
    /// threshold - a real, if narrow, way to turn "0 hitches" into a
    /// build-every-frame stutter right at the one distance a player is most
    /// likely to be driving along. `0.0` for a level with no inner exclusion
    /// at all (LOD0).
    pub inner_exclude_drop_margin: f32,
    /// Whether tiles at this level get a downward skirt around their
    /// perimeter - see [`add_skirt`].
    ///
    /// Currently `false` on every spec, [`ChunkSpec::LOD1`] included - kept
    /// as a per-tile, all-four-edges knob rather than removed outright,
    /// because it is the wrong shape for the problem, not a dead idea: a
    /// tile's four edges are not equally in need of one. Only the outer
    /// face of the far ring's own last ring, and the inner face of tiles
    /// bordering LOD0, ever border a different tessellation - the other two
    /// (sometimes three, sometimes four) sides of most tiles border another
    /// LOD1 tile at the *same* resolution, which was never cracked to begin
    /// with. A first version skirted all four edges of every tile
    /// unconditionally; the result was a visible dark line tracing every
    /// internal LOD1-to-LOD1 boundary - the far ring's own 512 m grid,
    /// outlined across the whole horizon, which read as worse than any
    /// crack it might have covered. Making this actually per-edge needs
    /// each tile to know at build time whether its specific neighbour in
    /// each direction will also be built (the streaming centre, not just
    /// the tile's own id) - real, scoped follow-up work, not a same-ticket
    /// fix; `height_bias` alone is carrying the LOD0/LOD1 seam for now.
    pub skirt: bool,
    /// Metres subtracted from every vertex's height at this level. `0.0` for
    /// a level nothing else ever overlaps (LOD0).
    ///
    /// `inner_exclude` only skips a coarse tile once its *entire* footprint
    /// sits inside the exclusion square (see that field's doc comment) - a
    /// tile straddling the boundary is still built and drawn in full, so a
    /// thin band right at the seam has both levels' geometry covering the
    /// same ground at once. Independently interpolating the same height
    /// function at two different tessellation densities does not generally
    /// agree between grid points, so that band is exactly where two nearly-
    /// coincident surfaces fight over which one the depth buffer keeps -
    /// worse the harder the depth buffer already has to work (see
    /// `camera::NEAR_CLIP`'s doc comment on why a far `z_far` alone makes
    /// this more likely). Dropping the coarser level's height by a small,
    /// fixed amount settles every tie in the finer level's favour
    /// deterministically, everywhere, without needing to know where the
    /// overlap band actually falls - see the draw order in
    /// `Game::draw_world`, which relies on the coarser level going down
    /// first for the same reason. The one thing this trades away is a
    /// bias-deep step at the tile's true edge wherever it is *not*
    /// overlapping anything - visually negligible next to the skirt already
    /// sitting there, and nowhere near what the seam looked like fighting.
    pub height_bias: f32,
    /// Extra metres of [`Self::height_bias`], multiplied by local steepness
    /// (`0` flat, `1` a vertical wall - see `Terrain::steepness`) and added
    /// on top of the flat `height_bias` at each vertex. `0.0` for a level
    /// with no coarser overlap to hide from (LOD0).
    ///
    /// A single flat `height_bias` assumes the two levels' independently
    /// interpolated surfaces stay close together everywhere, which held for
    /// the metre-scale depth-buffer noise it was first written for but not
    /// for genuine geometric disagreement: measured directly (bilinear
    /// height across one far-ring cell vs. the true heightfield at the same
    /// point, scanned across ten seeds' worth of terrain within the far
    /// ring's first couple of rings), flat ground deviates well under a
    /// metre, but the far ring's coarse 16 m lattice can sit over ten
    /// metres *above* the true surface on a steep ridge - an order of
    /// magnitude past the flat `height_bias` that was tuned for jitter, not
    /// this. That is what used to read as low-res geometry poking through
    /// the real terrain in mountains: a flat `height_bias` large enough to
    /// cover it would instead push a visible step into every flat stretch
    /// of the seam, which the ridge never had a problem with. Scaling the
    /// extra bias by local steepness keeps flat ground exactly as before
    /// while only pushing the coarse mesh down harder where it actually
    /// needs to be - real per-vertex geomorphing (`#63`) is still the only
    /// way to remove the underlying disagreement rather than hide it deeper.
    pub height_bias_steepness_scale: f32,
    /// How far from the streaming centre, in world metres, scenery is still
    /// scattered - a *separate*, usually shorter leash than [`Self::radius`]
    /// itself, so decoration density can be tuned independently of terrain
    /// fidelity. `f32::INFINITY` for a level where nothing ever cuts it
    /// short (LOD1, which never scatters scenery at all - see
    /// [`Self::scenery`] - and LOD0's own compile-time default, matching
    /// this field's behaviour before it existed).
    pub scenery_radius: f32,
    /// Whether a road-corridor cell at this level gets the extra interior
    /// tessellation [`subdivide_corridor_cell`] adds - see that function's
    /// own doc comment for the mechanism. `true` for [`Self::LOD0`], `false`
    /// for [`Self::LOD1`]: the far ring is coarse, terrain-only geometry
    /// meant to be glanced at from a distance, never driven on directly, so
    /// smoothing a road corridor there buys nothing a player would get close
    /// enough to see - the same reasoning [`Self::scenery`] already applies
    /// to boulders and trees, kept as its own field rather than reusing that
    /// one so a caller can build a scenery-free LOD0 tile (as
    /// `chunks::tests::terrain_only_vertex_count` does, to isolate a road's
    /// own contribution from scenery's) without also losing the corridor
    /// tessellation it is trying to measure around.
    pub corridor_tessellation: bool,
}

impl ChunkSpec {
    /// The original, unique level of detail: every tile within `CHUNK_RADIUS`
    /// tessellated at `CHUNK_CELLS`, full scenery.
    pub(crate) const LOD0: ChunkSpec = ChunkSpec {
        tile_size: CHUNK_SIZE,
        cells: CHUNK_CELLS,
        lightmap_step: LIGHTMAP_STEP,
        scenery: true,
        radius: CHUNK_RADIUS,
        inner_exclude: 0.0,
        inner_exclude_drop_margin: 0.0,
        skirt: false,
        height_bias: 0.0,
        height_bias_steepness_scale: 0.0,
        scenery_radius: f32::INFINITY,
        corridor_tessellation: true,
    };

    /// The far ring: coarse, terrain-only tiles reaching well past LOD0's own
    /// streaming radius, for "ultra long distance visibility" - the ground
    /// is visible for kilometres, just not tessellated finely or scattered
    /// with scenery once LOD0 would rather keep that budget for what is
    /// actually close enough to drive on.
    pub(crate) const LOD1: ChunkSpec = ChunkSpec {
        tile_size: FAR_TILE_SIZE,
        cells: FAR_TILE_CELLS,
        // A coarser lattice than LOD0's: shadows and sky occlusion at this
        // distance are read as a silhouette, not inspected up close.
        lightmap_step: 8,
        scenery: false,
        radius: FAR_RADIUS,
        inner_exclude: CHUNK_RADIUS as f32 * CHUNK_SIZE,
        // A quarter far tile: wide enough to absorb ordinary
        // streaming-centre jitter, narrow enough that a tile dropped late is
        // still comfortably inside LOD0's own guaranteed coverage - see
        // `the_far_rings_exclusion_never_exceeds_lod0s_guaranteed_minimum_reach`,
        // which this margin must stay under too.
        inner_exclude_drop_margin: FAR_TILE_SIZE * 0.25,
        // Not skirted - see `skirt`'s doc comment for why a tile's own
        // internal (LOD1-to-LOD1) edges must never get one, and why that
        // ruled out unconditional per-tile skirting rather than just this
        // one field.
        skirt: false,
        // Comfortably past what floating-point noise or depth-buffer
        // precision could plausibly close back up at this distance, on flat
        // ground - see `height_bias_steepness_scale` for the far larger
        // gap this alone leaves open on steep terrain.
        height_bias: 2.0,
        // Covers the worst measured coarse-vs-true divergence (~12.8 m,
        // scanned across ten seeds - see that field's doc comment) with
        // margin, scaled down to nothing on flat ground by steepness so it
        // never shows up as a step where the flat `height_bias` above
        // already had no problem.
        height_bias_steepness_scale: 20.0,
        scenery_radius: 0.0,
        corridor_tessellation: false,
    };

    /// [`Self::LOD1`] with its view distance, seam-hiding bias and exclusion
    /// boundary swapped for whatever the tuning panel's `far_view_radius`,
    /// `far_height_bias`, `far_height_bias_steep` and (via `near_reach`)
    /// `near_view_radius` sliders currently say, so those are actually live
    /// rather than baked in at compile time.
    ///
    /// `near_reach` is the near ring's own *current* world-metre reach
    /// (`near_view_radius` tiles × `CHUNK_SIZE`, live - not the compile-time
    /// `CHUNK_RADIUS`), set directly as `inner_exclude`: the far ring's
    /// exclusion boundary is *defined* to sit exactly at the near ring's own
    /// edge, so the two can never drift apart into a gap no matter how
    /// either radius is tuned - see
    /// `the_far_ring_always_excludes_up_to_exactly_the_live_near_reach`.
    /// Tessellation, tile size and `inner_exclude_drop_margin` stay fixed:
    /// those are geometry the rest of the far ring's invariants are checked
    /// against, not things a slider should be able to move.
    pub(crate) fn lod1_tuned(
        radius: i32,
        height_bias: f32,
        height_bias_steepness_scale: f32,
        near_reach: f32,
    ) -> ChunkSpec {
        ChunkSpec {
            radius,
            height_bias,
            height_bias_steepness_scale,
            inner_exclude: near_reach,
            ..Self::LOD1
        }
    }

    /// [`Self::LOD0`] with its view distance and decoration distance swapped
    /// for the tuning panel's `near_view_radius` and `scenery_view_radius`,
    /// live rather than baked in at compile time. `radius` is in tile units
    /// like [`Self::radius`] itself; `scenery_radius` is in world metres,
    /// independent of it (see that field's doc comment) - typically shorter,
    /// so decoration density can be dialled back without also coarsening the
    /// terrain you are actually driving on.
    pub(crate) fn lod0_tuned(radius: i32, scenery_radius: f32) -> ChunkSpec {
        ChunkSpec {
            radius,
            scenery_radius,
            ..Self::LOD0
        }
    }

    /// Whether the tile `id` sits entirely within a square of half-extent
    /// `threshold` world metres around `centre` - the shared test behind
    /// both the build and drop sides of [`Self::inner_exclude`]'s hysteresis
    /// band; see [`ChunkCache::update`] for which threshold each side uses.
    fn excludes_within(&self, centre: Vec3, (tx, tz): ChunkId, threshold: f32) -> bool {
        if threshold <= 0.0 {
            return false;
        }
        let min_x = tx as f32 * self.tile_size;
        let min_z = tz as f32 * self.tile_size;
        let (max_x, max_z) = (min_x + self.tile_size, min_z + self.tile_size);
        min_x >= centre.x - threshold
            && max_x <= centre.x + threshold
            && min_z >= centre.z - threshold
            && max_z <= centre.z + threshold
    }

    /// Whether tile `id` should be built at all right now - the wider,
    /// easier-to-satisfy-as-"not excluded" of the two hysteresis thresholds.
    /// See [`Self::inner_exclude`].
    fn excludes(&self, centre: Vec3, id: ChunkId) -> bool {
        self.excludes_within(centre, id, self.inner_exclude)
    }

    /// Whether a *currently built* tile `id` has retreated deep enough
    /// inside the exclusion square to actually drop - the narrower, harder-
    /// to-satisfy threshold of the two: "fully inside a smaller square" is a
    /// strictly stronger claim than "fully inside `inner_exclude`", so a
    /// tile that just started satisfying [`Self::excludes`] does not
    /// immediately satisfy this too. That gap between the two thresholds is
    /// the dead zone - see [`Self::inner_exclude_drop_margin`].
    fn excludes_for_drop(&self, centre: Vec3, id: ChunkId) -> bool {
        let threshold = (self.inner_exclude - self.inner_exclude_drop_margin).max(0.0);
        self.excludes_within(centre, id, threshold)
    }
}

pub struct ChunkCache {
    spec: ChunkSpec,
    chunks: HashMap<ChunkId, Mesh>,
    /// Chunks are keyed by position alone, so a seed change invalidates all.
    seed: u64,
    /// Sun direction the cached chunks' baked sun term was last built against.
    sun: Vec3,
    /// Chunks whose baked sun term still reflects an earlier `sun`, nearest to
    /// the last known centre first. Drained a few at a time per
    /// [`ChunkCache::update`] so a moved sun relights the world gradually
    /// rather than pausing it - see [`relight_chunk`].
    relight_queue: Vec<ChunkId>,
    /// Which currently resident chunks were built with scenery included -
    /// see [`ChunkSpec::scenery_radius`]. Needed because that decision is
    /// baked into the mesh at build time (scenery shares one draw call with
    /// its tile's terrain, so it cannot be toggled at draw time the way
    /// [`ChunkCache::meshes_visible`] culls whole far-ring tiles), so
    /// [`ChunkCache::update`] has to know which tiles' baked answer might no
    /// longer match a live `scenery_radius` before it can decide which ones
    /// are worth rebuilding.
    scenery_included: std::collections::HashSet<ChunkId>,
    /// Rotates through resident chunks a few at a time per
    /// [`ChunkCache::update`], rechecking whether each one's baked scenery
    /// inclusion still matches `scenery_radius` at the current centre -
    /// the same reasoning `relight_queue` follows, but continuous rather
    /// than draining: a tile can drift into or back out of `scenery_radius`
    /// as the centre moves, not just once when it is first built.
    scenery_scan_cursor: usize,
}

impl ChunkCache {
    pub(crate) fn with_spec(seed: u64, sun: Vec3, spec: ChunkSpec) -> Self {
        Self {
            spec,
            chunks: HashMap::new(),
            seed,
            sun,
            relight_queue: Vec::new(),
            scenery_included: std::collections::HashSet::new(),
            scenery_scan_cursor: 0,
        }
    }

    /// Swaps in a different spec at the same LOD level - a tuning-panel
    /// change to a ring's radius, exclusion boundary or seam bias (see
    /// [`ChunkSpec::lod1_tuned`]/[`ChunkSpec::lod0_tuned`]) - clearing every
    /// cached tile so nothing built under the old spec's radius, exclusion
    /// square or height bias lingers. A no-op, cheap to call every frame,
    /// when nothing that actually needs a full rebuild changed - the same
    /// treatment a seed change gets in [`Self::update`], just triggered by a
    /// slider instead of a new world.
    ///
    /// `scenery_radius` is deliberately excluded from this comparison: a
    /// change there is handled gradually, a few chunks at a time, by
    /// [`Self::update`]'s own re-scan (see [`Self::scenery_scan_cursor`])
    /// rather than forcing every resident chunk's *terrain* to be rebuilt
    /// just because the *scenery* cutoff moved.
    pub(crate) fn set_spec(&mut self, spec: ChunkSpec) {
        if spec.radius == self.spec.radius
            && spec.inner_exclude == self.spec.inner_exclude
            && spec.height_bias == self.spec.height_bias
            && spec.height_bias_steepness_scale == self.spec.height_bias_steepness_scale
        {
            self.spec = spec;
            return;
        }
        self.spec = spec;
        self.chunks.clear();
        self.scenery_included.clear();
        self.scenery_scan_cursor = 0;
        self.relight_queue.clear();
    }

    /// Rebuilds the cache around `centre`, adding any chunk that has come into
    /// range and dropping the ones that have left it.
    ///
    /// To keep frame times even, at most a couple of chunks are built per call;
    /// the rest arrive over the following frames, hidden by the distance fog.
    pub fn update(&mut self, terrain: &Terrain, centre: Vec3, sun: Vec3) {
        const BUILDS_PER_FRAME: usize = 2;
        const RELIGHTS_PER_FRAME: usize = 6;
        const SCENERY_RESCANS_PER_FRAME: usize = 6;

        let (cx, cz) = world_to_chunk(self.spec.tile_size, centre);
        let radius = self.spec.radius;

        if self.seed != terrain.seed {
            self.chunks.clear();
            self.relight_queue.clear();
            self.scenery_included.clear();
            self.scenery_scan_cursor = 0;
            self.seed = terrain.seed;
            self.sun = sun;
        } else if self.sun.dot(sun) < 0.9999 {
            // A dot product near 1 means the sun has not moved enough to
            // matter; this keeps a slider being nudged by a rounding error
            // from queuing a relight every frame. Past that, every cached
            // chunk's baked sun term is stale, but its geometry, albedo and
            // sky term are not - so queue it for a relight rather than
            // dropping it.
            self.sun = sun;
            self.relight_queue = self.chunks.keys().copied().collect();
            self.relight_queue
                .sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
        }

        self.chunks.retain(|&(x, z), _| {
            (x - cx).abs() <= radius
                && (z - cz).abs() <= radius
                && !self.spec.excludes_for_drop(centre, (x, z))
        });
        // A chunk that just fell out of range has nothing left to relight or
        // rescan for scenery.
        let chunks = &self.chunks;
        self.relight_queue.retain(|id| chunks.contains_key(id));
        self.scenery_included.retain(|id| chunks.contains_key(id));

        // Build nearest-first so the ground under the buggy is never missing.
        // Anything the exclusion square already covers (see
        // ChunkSpec::inner_exclude) is skipped outright: a finer level is
        // going to draw over it anyway.
        let mut wanted: Vec<ChunkId> = Vec::new();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let id = (cx + dx, cz + dz);
                if !self.chunks.contains_key(&id) && !self.spec.excludes(centre, id) {
                    wanted.push(id);
                }
            }
        }
        wanted.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));

        for id in wanted.into_iter().take(BUILDS_PER_FRAME) {
            self.chunks
                .insert(id, build_chunk(terrain, self.spec, id, sun, centre));
            if scenery_here(self.spec, id, centre) {
                self.scenery_included.insert(id);
            }
        }

        // Relight a few more chunks towards the new sun, nearest first. A
        // chunk built just above already carries the current sun, so only
        // chunks left over from before it moved are ever in this queue.
        let pending = self.relight_queue.len().min(RELIGHTS_PER_FRAME);
        for id in self.relight_queue.drain(..pending) {
            if let Some(mesh) = self.chunks.get_mut(&id) {
                relight_chunk(mesh, terrain, self.spec, id, sun);
            }
        }

        // Re-check a rotating handful of already-resident chunks against the
        // *current* scenery_radius and centre - see ChunkSpec::scenery_radius
        // and ChunkCache::scenery_scan_cursor for why this has to be a
        // continuous scan rather than a one-shot check at build time: a
        // chunk can drift into or back out of scenery_radius purely from the
        // centre moving, with its own terrain untouched. Only chunks whose
        // baked answer no longer matches are actually rebuilt.
        let mut resident: Vec<ChunkId> = self.chunks.keys().copied().collect();
        if !resident.is_empty() {
            resident.sort_unstable();
            let take = SCENERY_RESCANS_PER_FRAME.min(resident.len());
            for offset in 0..take {
                let id = resident[(self.scenery_scan_cursor + offset) % resident.len()];
                let should_have = scenery_here(self.spec, id, centre);
                let has = self.scenery_included.contains(&id);
                if should_have != has {
                    self.chunks
                        .insert(id, build_chunk(terrain, self.spec, id, sun, centre));
                    if should_have {
                        self.scenery_included.insert(id);
                    } else {
                        self.scenery_included.remove(&id);
                    }
                }
            }
            self.scenery_scan_cursor = (self.scenery_scan_cursor + take) % resident.len();
        }
    }

    /// Forces every in-range chunk to exist right now. Used when a course is
    /// loaded, so the first frame is not a half-built world.
    pub fn prime(&mut self, terrain: &Terrain, centre: Vec3, sun: Vec3) {
        for _ in 0..(2 * self.spec.radius + 1).pow(2) {
            self.update(terrain, centre, sun);
        }
    }

    pub fn meshes(&self) -> impl Iterator<Item = &Mesh> {
        self.chunks.values()
    }

    /// The chunks that could plausibly be on screen from `eye` looking
    /// towards `forward` (horizontal, need not be normalised) - a coarse,
    /// horizontal-only cull: no pitch, no true frustum planes, just "is this
    /// tile's footprint within a generous cone in front of the camera."
    ///
    /// Cheap because it is a handful of scalar ops per resident tile, not
    /// per vertex, and it matters once a cache's own radius gets large
    /// enough that most of what it keeps loaded, at any one heading, sits
    /// behind the camera rather than in front of it - true of the far ring
    /// at its doubled `far_view_radius` default (625 tiles resident, a
    /// handful actually on screen at once), and, since `near_view_radius`
    /// became tunable, of the near ring too at the top of its own range:
    /// unlike the far ring's coarse, scenery-free tiles, a near-ring tile
    /// carries full tessellation and scenery, so drawing its whole resident
    /// area unconditionally at a widened radius measured as a real
    /// double-digit-millisecond hit - both draw calls reach for this now.
    /// [`Self::meshes`] is still what everything else (including tests, and
    /// the reflection pass, which looks a different direction this cull was
    /// not built to reason about) uses.
    pub fn meshes_visible(&self, eye: Vec3, forward: Vec2) -> impl Iterator<Item = &Mesh> {
        let forward = forward.normalize_or(Vec2::X);
        let tile_size = self.spec.tile_size;
        // Half the tile's diagonal: the radius of a circle guaranteed to
        // contain the whole tile, so the angular test below only ever
        // under-culls (draws a tile it did not need to), never over-culls.
        let bounding_radius = tile_size * std::f32::consts::SQRT_2 * 0.5;
        self.chunks
            .iter()
            .filter(move |(&(tx, tz), _)| {
                let centre =
                    Vec2::new((tx as f32 + 0.5) * tile_size, (tz as f32 + 0.5) * tile_size);
                let to_tile = centre - Vec2::new(eye.x, eye.z);
                let dist = to_tile.length();
                // The camera is inside (or right next to) this tile's own
                // footprint - direction is meaningless at that range, and it
                // is almost certainly on screen anyway.
                if dist <= bounding_radius {
                    return true;
                }
                let half_angle = FAR_RING_CULL_HALF_ANGLE + (bounding_radius / dist).atan();
                to_tile.normalize_or(forward).dot(forward) >= half_angle.cos()
            })
            .map(|(_, mesh)| mesh)
    }

    /// The chunks within `radius` metres of `centre`, for the shadow pass.
    ///
    /// The shadow volume only covers the ground near the buggy, so feeding it
    /// the whole visible world would double the frame's geometry for nothing.
    pub fn meshes_near(&self, centre: Vec3, radius: f32) -> impl Iterator<Item = &Mesh> {
        let (cx, cz) = world_to_chunk(self.spec.tile_size, centre);
        // Chunk coordinates are corners, so allow one extra ring for overlap.
        let reach = (radius / self.spec.tile_size).ceil() as i32 + 1;
        self.chunks
            .iter()
            .filter(move |((x, z), _)| (x - cx).abs() <= reach && (z - cz).abs() <= reach)
            .map(|(_, mesh)| mesh)
    }

    /// Bilinearly samples this cache's own baked terrain height at an
    /// arbitrary world `(x, z)`, reading straight out of whichever cached
    /// tile's vertex grid covers that point - `None` if that tile is not
    /// currently resident (streamed out, or not streamed in yet).
    ///
    /// This reads the vertex data exactly as built - already carrying
    /// whatever `height_bias`/`height_bias_steepness_scale` it was built
    /// with - rather than recomputing an idealised height from `Terrain`
    /// directly, which is the whole point: [`geomorph_seam`] uses this to
    /// blend a neighbouring level's edge towards what this cache is
    /// *actually drawing* at that point, not towards a value that could
    /// drift from it.
    pub(crate) fn sample_height(&self, x: f32, z: f32) -> Option<f32> {
        let tile_size = self.spec.tile_size;
        let cells = self.spec.cells;
        let tx = (x / tile_size).floor() as i32;
        let tz = (z / tile_size).floor() as i32;
        let mesh = self.chunks.get(&(tx, tz))?;
        let stride = cells + 1;

        let cell = tile_size / cells as f32;
        let local_x = (x - tx as f32 * tile_size) / cell;
        let local_z = (z - tz as f32 * tile_size) / cell;
        let col = (local_x.floor() as i32).clamp(0, cells as i32 - 1) as usize;
        let row = (local_z.floor() as i32).clamp(0, cells as i32 - 1) as usize;
        let fx = (local_x - col as f32).clamp(0.0, 1.0);
        let fz = (local_z - row as f32).clamp(0.0, 1.0);

        let at = |row: usize, col: usize| mesh.vertices[row * stride + col].position.y;
        let h00 = at(row, col);
        let h10 = at(row, col + 1);
        let h01 = at(row + 1, col);
        let h11 = at(row + 1, col + 1);
        Some(
            h00 * (1.0 - fx) * (1.0 - fz)
                + h10 * fx * (1.0 - fz)
                + h01 * (1.0 - fx) * fz
                + h11 * fx * fz,
        )
    }
}

fn world_to_chunk(tile_size: f32, p: Vec3) -> ChunkId {
    (
        (p.x / tile_size).floor() as i32,
        (p.z / tile_size).floor() as i32,
    )
}

/// Spacing of the baked lightmap lattice, in terrain cells.
///
/// Terrain shadows and sky occlusion vary over tens of metres, so they are
/// marched on a coarse grid and interpolated across the vertices in between.
/// Evaluating them per vertex would be dozens of times the work for no visible
/// difference. The lattice is aligned to world coordinates, so neighbouring
/// chunks share their edge samples and the result is seamless.
const LIGHTMAP_STEP: usize = 4;

/// One baked scalar term over a chunk's coarse lattice, bilinearly resampled
/// per vertex.
///
/// Sky openness and sun visibility are both this shape; only what fills them
/// differs, and - since sky openness is a property of the terrain's shape
/// alone while sun visibility depends on where the sun is - only the latter
/// ever needs rebuilding after the chunk itself exists. Keeping them as two
/// separate lattices rather than one is what makes [`relight_chunk`] cheap: it
/// rebuilds only the one that can have changed.
struct Lattice {
    samples: Vec<f32>,
    stride: usize,
}

impl Lattice {
    /// Builds a lattice covering one `spec`-sized tile at `(origin_x,
    /// origin_z)` by evaluating `sample` at each lattice point's world
    /// position.
    fn build(
        spec: ChunkSpec,
        origin_x: f32,
        origin_z: f32,
        mut sample: impl FnMut(f32, f32) -> f32,
    ) -> Self {
        let stride = spec.cells / spec.lightmap_step + 1;
        let spacing = spec.tile_size / (stride - 1) as f32;

        let mut samples = Vec::with_capacity(stride * stride);
        for row in 0..stride {
            for column in 0..stride {
                let x = origin_x + column as f32 * spacing;
                let z = origin_z + row as f32 * spacing;
                samples.push(sample(x, z));
            }
        }

        Self { samples, stride }
    }

    /// Bilinearly samples the lattice at a fractional cell position.
    fn sample(&self, u: f32, v: f32) -> f32 {
        let last = (self.stride - 1) as f32;
        let (u, v) = (u.clamp(0.0, last), v.clamp(0.0, last));
        let (x0, z0) = (u.floor() as usize, v.floor() as usize);
        let (x1, z1) = (x0.min(self.stride - 2) + 1, z0.min(self.stride - 2) + 1);
        let (fx, fz) = (u - x0 as f32, v - z0 as f32);

        let at = |x: usize, z: usize| self.samples[z * self.stride + x];
        let top = at(x0, z0) + (at(x1, z0) - at(x0, z0)) * fx;
        let bottom = at(x0, z1) + (at(x1, z1) - at(x0, z1)) * fx;
        top + (bottom - top) * fz
    }
}

/// Whether tile `id` is close enough to `centre` for scenery to be worth
/// scattering on it at all - `false` outright when `spec.scenery` itself is
/// `false` (LOD1), so callers checking this do not also need to check that
/// separately. Euclidean, not the square/Chebyshev metric `ChunkSpec`'s own
/// exclusion tests use: streaming radii are about which *tiles* exist at
/// all, a structural, grid-shaped question, while this is "how far can you
/// actually see a tree," which reads as a circle, not a square, the same way
/// fog and the shadow volume are both plain distances rather than squares.
fn scenery_here(spec: ChunkSpec, (cx, cz): ChunkId, centre: Vec3) -> bool {
    if !spec.scenery {
        return false;
    }
    let tile_centre_x = (cx as f32 + 0.5) * spec.tile_size;
    let tile_centre_z = (cz as f32 + 0.5) * spec.tile_size;
    let dx = tile_centre_x - centre.x;
    let dz = tile_centre_z - centre.z;
    (dx * dx + dz * dz).sqrt() <= spec.scenery_radius
}

/// Tessellates one chunk of the heightfield into a lit, indexed mesh, at the
/// tile size and tessellation `spec` describes. `centre` only matters when
/// `spec.scenery` is set - see [`scenery_here`] - and is otherwise ignored.
/// Finite-difference epsilon [`road_smoothed_normal`] probes the analytic
/// heightfield at - wide enough to average out the terrain's own fine
/// "chatter" grain rather than resolve it, unlike
/// [`crate::terrain::Terrain::normal`]'s own small, fixed epsilon (tuned to
/// resolve exactly that grain for open ground). Roughly one grid cell
/// (`CHUNK_SIZE / CHUNK_CELLS`, ~1.6 m): a real graded road is levelled at
/// about that scale, not smoother, so this does not iron out genuine
/// medium-scale terrain shape (a hillside the road climbs, a saddle it
/// threads) - only the same short-wavelength roughness a road grader would
/// have already flattened.
const ROAD_NORMAL_EPS: f32 = 1.6;

/// The shading normal a road-corridor vertex gets instead of
/// [`crate::terrain::Terrain::normal`]'s own chatter-sensitive one - a
/// finite difference at [`ROAD_NORMAL_EPS`] instead of that function's own
/// small, fixed one.
///
/// # Why this exists
///
/// `subdivide_corridor_cell` packs several independent normal samples into
/// the same ~1.6 m cell a plain grid vertex alone used to cover; each one is
/// still a finite-difference probe of the exact same analytic heightfield
/// dune ripples, rock strata and every other short-wavelength shape term
/// live in, at the exact same small epsilon `Terrain::normal` always uses.
/// Spread across one large, two-triangle cell, that chatter reads as the
/// same fine grain the terrain shader already relies on for open ground
/// (see `shaders.rs`'s `NOISE` and `surface_noise`); packed into many small
/// subdivided triangles instead, the same absolute variation is
/// interpolated over a much shorter distance, so adjacent triangles can
/// disagree sharply enough to catch a specular highlight independently -
/// confirmed by screenshot (`--road-shot`) as a field of glinting facets
/// across the road surface, not present on the same terrain immediately
/// beside it. Averaging *every* corridor vertex's normal at a wider,
/// road-appropriate scale - the grid's own un-subdivided corners included,
/// not just the interior points subdivision adds - is what actually fixes
/// it: a first attempt that only smoothed the *new interior* vertices
/// (either by resampling them at this wider epsilon, or by averaging their
/// immediate parents) left the glinting exactly as visible, because most
/// subdivided triangles still carry at least one of the cell's four
/// *un-smoothed* corners, shared with every neighbouring cell whether or not
/// it is itself subdivided. This function is called for every corridor
/// vertex regardless of subdivision depth, so the corners themselves are
/// covered too - see `build_chunk`'s own `vertex_at` closure, the sole
/// caller, which every subdivided interior point also runs through via the
/// same closure.
///
/// This changes *shading* only. A corridor vertex's *position* still comes
/// from the true height field at its own exact point - full-resolution
/// curvature, which is the entire point of `subdivide_corridor_cell` - only
/// the normal that drives specular and diffuse lighting is pulled back to a
/// coarser, road-appropriate scale. A real graded road being levelled and
/// compacted relative to the rough natural ground either side of it is what
/// makes that the physically apt choice, not merely the convenient one.
fn road_smoothed_normal(terrain: &Terrain, x: f32, z: f32) -> Vec3 {
    let dx = terrain.height(x + ROAD_NORMAL_EPS, z) - terrain.height(x - ROAD_NORMAL_EPS, z);
    let dz = terrain.height(x, z + ROAD_NORMAL_EPS) - terrain.height(x, z - ROAD_NORMAL_EPS);
    Vec3::new(-dx, 2.0 * ROAD_NORMAL_EPS, -dz).normalize()
}

/// A road-corridor vertex's actual shading normal - the #75 fix:
/// [`road_smoothed_normal`] and [`Terrain::normal`] blended by the
/// overlay's own continuous `weight`, the same quantity
/// [`crate::terrain::Terrain::height`] already blends the *height* by
/// (`Overlay::sample`'s bilinear read, not `Overlay::get`'s
/// snap-to-nearest-cell one), so this stays exactly continuous with
/// `natural` in the limit `weight -> 0` and exactly `smoothed` at
/// `weight = 1`, with no point along the embankment's own fade ever having
/// to jump between the two.
fn blend_road_normal(smoothed: Vec3, natural: Vec3, weight: f32) -> Vec3 {
    (smoothed * weight + natural * (1.0 - weight)).normalize()
}

fn build_chunk(
    terrain: &Terrain,
    spec: ChunkSpec,
    (cx, cz): ChunkId,
    sun: Vec3,
    centre: Vec3,
) -> Mesh {
    let origin_x = cx as f32 * spec.tile_size;
    let origin_z = cz as f32 * spec.tile_size;
    let cell = spec.tile_size / spec.cells as f32;
    let stride = spec.cells + 1;

    let sky = Lattice::build(spec, origin_x, origin_z, |x, z| terrain.sky_openness(x, z));
    let sun_lattice = Lattice::build(spec, origin_x, origin_z, |x, z| {
        terrain.sun_visibility(x, z, sun)
    });

    // Builds one vertex at a fractional `(column, row)` grid position - `f32`
    // rather than `usize` so [`subdivide_corridor_cell`] can also call this
    // at a cell's interior centroid points, which fall between grid lines.
    // `Lattice::sample` already interpolates continuously, so a fractional
    // lattice coordinate is exactly as valid an input as an integer one.
    let lattice = 1.0 / spec.lightmap_step as f32;
    // `forced_road` lets a caller that already knows a point sits inside a
    // stamped corridor (a subdivided cell's own interior points - see
    // `subdivide_corridor_cell`) skip this closure's own `overlay.get`
    // lookup and supply the `(surface, weight)` it already resolved for the
    // whole cell, rather than re-querying the overlay at this exact
    // sub-metre position. That distinction matters here specifically
    // because it does *not* for the ordinary grid loop below (`None`
    // throughout): the fine overlay is itself a sparse ~0.5 m grid (see
    // `world::overlay::Overlay::key`'s rounding), stamped along the road's
    // own local direction rather than aligned to world axes, so its
    // footprint in world space is a slightly irregular tiling rather than a
    // perfectly filled band. A query 1.6 m from its neighbour (the ordinary
    // grid's own spacing) is in little danger of straddling one of that
    // tiling's rare gaps, but several independent queries packed into the
    // same sub-2 m cell (subdivision's own point) can - and did: an earlier
    // version queried every subdivided vertex independently and produced
    // exactly this, a handful of vertices per corridor cell silently missing
    // the stamp and falling back to natural ground colour *and* the natural
    // ground's own un-smoothed normal, scattered among their neighbours that
    // did not miss - confirmed by screenshot (`--road-shot`) as the same
    // field of glinting facets `road_smoothed_normal` alone did not fix,
    // because the normal was never actually the only thing disagreeing
    // between adjacent vertices. Every point strictly inside a cell already
    // classified as a corridor cell is unambiguously part of that road
    // regardless of exactly where the 0.5 m overlay grid happens to have a
    // stamp, so it should never re-litigate that classification vertex by
    // vertex.
    let mut vertex_at = |column: f32, row: f32, forced_road: Option<(u8, f32)>| -> Vertex {
        let x = origin_x + column * cell;
        let z = origin_z + row * cell;
        let height = terrain.height(x, z);
        let normal = terrain.normal(x, z);
        let sky_term = sky.sample(column * lattice, row * lattice);
        let sun_term = sun_lattice.sample(column * lattice, row * lattice);

        // Albedo only - the shader lights it. A faint chequer on an 8 m
        // grid gives the eye something to track at speed without reading as
        // a pattern when you are standing still.
        let grid = ((x / 8.0).floor() + (z / 8.0).floor()) as i32 & 1;
        let tint = if grid == 0 { 1.0 } else { 0.96 };
        let patch = terrain.patchiness(x, z);
        let mut albedo = terrain.surface_color(x, z, height, 1.0 - normal.y, patch) * tint;
        // Off the road the material code carries how sandy the ground is
        // (the dune archetype's weight), for the shader's wind ripples: see
        // `road_geometry::ground_material`.
        let sand = terrain
            .field()
            .biome()
            .sample_archetype_weight(biomes::DUNE as u8, x, z)
            .unwrap_or(0.0);
        let mut material = road_geometry::ground_material(sand);
        // A road corridor's stamp overrides the ground's own colour the
        // same way it already overrides height - see
        // `world::road_geometry::albedo_tint`. Checked directly against
        // the overlay rather than through `Terrain::surface_class`
        // (which doesn't exist): a second `overlay.get` here duplicates
        // the one `terrain.height` above already did internally, but
        // it's an O(log n) BTreeMap lookup against, at most, a few
        // hundred thousand stamped cells - not the per-vertex cost this
        // loop actually has to watch (see `Lattice`'s own budget notes
        // for what *does* matter here).
        // Bilinearly sampled (`Overlay::sample`), not `Overlay::get`'s
        // snap-to-nearest-cell lookup - see `road_smoothed_normal`'s own
        // doc comment (the "dark jagged shard" investigation, #75) for why
        // reading a continuous weight here matters, not just for height.
        let road = forced_road.or_else(|| {
            let sample = terrain.field().overlay().sample(x, z);
            (sample.weight > 0.0).then_some((sample.surface, sample.weight))
        });
        let mut shading_normal = normal;
        if let Some((surface, weight)) = road {
            if let Some(road_tint) = road_geometry::albedo_tint(surface) {
                // The worked earth of the embankment gives way to the
                // ground's own cover towards its outer edge, so the verge
                // does not end in a hard band of bare earth.
                let worked = smoothstep(0.25, 0.9, weight);
                albedo = albedo.lerp(road_tint, worked);
            }
            // Packed into the vertex's own alpha channel for
            // `world_fragment` to unpack - see
            // `road_geometry::material_code`'s doc comment for why that
            // channel is free on a lit vertex like this one.
            material = road_geometry::material_code(surface, weight);
            // A real graded road is levelled and compacted, so it should
            // not carry the natural ground's own fine-scale roughness
            // into its shading normal - see `road_smoothed_normal`'s own
            // doc comment for what happens (a field of glinting facets,
            // confirmed by screenshot) when every corridor vertex,
            // subdivided or not, keeps sampling the analytic heightfield
            // at `Terrain::normal`'s small, chatter-sensitive epsilon.
            //
            // Blended by the same `weight` the height itself blends by
            // (see `Terrain::height`), not switched on outright the moment
            // any stamp at all covers this point - see this closure's own
            // `road` binding's doc comment for why a hard switch here was
            // the actual #75 bug: at the embankment's outer edge, where
            // weight is fading smoothly towards zero, a hard switch to
            // `Terrain::normal`'s own chatter-sensitive normal the instant
            // weight touched zero disagreed sharply with this smoothed
            // normal on the still-fully-stamped side, right where the
            // *height* itself stayed perfectly continuous - a
            // shading-only seam that reads as a dark, jagged facet on
            // steep ground, not a real geometry hole.
            let smoothed = road_smoothed_normal(terrain, x, z);
            shading_normal = blend_road_normal(smoothed, normal, weight);
        }

        // The texture coordinate carries the baked lighting: sky openness
        // in u, sun visibility in v. Colour, normal and lighting all
        // still come from the true height - only the position actually
        // dips by `height_bias` (more, on steep ground - see
        // `height_bias_steepness_scale`), so the tile keeps its correct
        // shading and only ever wins or loses a depth tie against
        // whatever it might be overlapping, never reads as shaded wrong.
        let steepness = 1.0 - normal.y.clamp(0.0, 1.0);
        let bias = spec.height_bias + spec.height_bias_steepness_scale * steepness;
        let mut vertex = Vertex::new(
            x,
            height - bias,
            z,
            sky_term,
            sun_term,
            Color::new(albedo.x, albedo.y, albedo.z, material),
        );
        vertex.normal = shading_normal.extend(0.0);
        vertex
    };

    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            vertices.push(vertex_at(column as f32, row as f32, None));
        }
    }

    // The road ribbon and the terrain cells it cuts - see `ribbon::corridor`.
    // Skipped for a tile whose corridor geometry would not fit `u16`
    // indices alongside the grid (none in practice; see `MAX_VERTICES`).
    let corridor = spec
        .corridor_tessellation
        .then(|| {
            if !ribbon::enabled() {
                return None;
            }
            let margin = Vec2::splat(cell);
            let ribbons = terrain.road_ribbons_in(
                Vec2::new(origin_x, origin_z) - margin,
                Vec2::new(origin_x + spec.tile_size, origin_z + spec.tile_size) + margin,
            );
            ribbon::corridor(
                &ribbons,
                &ribbon::Grid {
                    origin: Vec2::new(origin_x, origin_z),
                    cell,
                    cells: spec.cells,
                },
            )
        })
        .flatten()
        .filter(|corridor| vertices.len() + corridor.built.vertices.len() < MAX_VERTICES);

    let mut indices = Vec::with_capacity(spec.cells * spec.cells * 6);
    for row in 0..spec.cells {
        for column in 0..spec.cells {
            // The ribbon draws this cell (cut around the road) instead.
            if corridor
                .as_ref()
                .is_some_and(|corridor| corridor.replaced[row * spec.cells + column])
            {
                continue;
            }
            let top_left = (row * stride + column) as u16;
            let top_right = top_left + 1;
            let bottom_left = top_left + stride as u16;
            let bottom_right = bottom_left + 1;

            // A road corridor's stamp asks for finer geometry than this
            // grid's ordinary ~1.6 m cell (`CHUNK_SIZE / CHUNK_CELLS`) gives
            // it - see `subdivide_corridor_cell`'s own doc comment for why
            // this check and the subdivision it triggers can never crack
            // against a neighbouring, un-subdivided cell. The overlay is
            // read at the cell's own centre: cheap (one more BTreeMap probe,
            // once per cell rather than once per vertex), and close enough
            // to the corridor's own smoothstepped-margin fade that the odd
            // cell right at the fringe being classified either way costs
            // nothing visible.
            // Gated on `spec.corridor_tessellation` - see that field's own
            // doc comment for why the far ring opts out.
            let centre_x = origin_x + (column as f32 + 0.5) * cell;
            let centre_z = origin_z + (row as f32 + 0.5) * cell;
            let cell_road = spec
                .corridor_tessellation
                .then(|| terrain.field().overlay().get(centre_x, centre_z))
                .flatten()
                .filter(|overlay_cell| overlay_cell.weight > 0.0)
                .map(|overlay_cell| (overlay_cell.surface, overlay_cell.weight));

            if let Some(forced_road) = cell_road {
                let tangent =
                    nearest_road_tangent(terrain.road_centrelines(), Vec2::new(centre_x, centre_z));
                subdivide_corridor_cell(
                    &mut vertices,
                    &mut indices,
                    &mut vertex_at,
                    forced_road,
                    [
                        (top_left, column as f32, row as f32),
                        (top_right, column as f32 + 1.0, row as f32),
                        (bottom_left, column as f32, row as f32 + 1.0),
                        (bottom_right, column as f32 + 1.0, row as f32 + 1.0),
                    ],
                    tangent,
                    CORRIDOR_SUBDIVISION_DEPTH,
                );
            } else {
                indices.extend_from_slice(&[top_left, bottom_left, top_right]);
                indices.extend_from_slice(&[top_right, bottom_left, bottom_right]);
            }
        }
    }

    if let Some(corridor) = &corridor {
        emit_corridor(
            &mut vertices,
            &mut indices,
            &mut vertex_at,
            terrain,
            corridor,
            terrain
                .road_ribbons_in(
                    Vec2::new(origin_x, origin_z),
                    Vec2::new(origin_x + spec.tile_size, origin_z + spec.tile_size),
                )
                .into_iter()
                .find(|r| r.is_race()),
            (origin_x, origin_z),
            (cell, spec.cells),
        );
    }

    if spec.skirt {
        add_skirt(&mut vertices, &mut indices, stride);
    }

    if scenery_here(spec, (cx, cz), centre) {
        let mut scenery = scenery(terrain, spec, (cx, cz));
        bake_static_lighting(&mut scenery, terrain, sun);
        append(&mut vertices, &mut indices, scenery);
    }
    Mesh {
        vertices,
        indices,
        texture: None,
    }
}

/// Vertices a mesh may hold before its `u16` indices run out, less headroom
/// for scenery appended afterwards.
const MAX_VERTICES: usize = 60_000;

/// Emits a chunk's [`ribbon::Corridor`] into its mesh: one vertex per welded
/// position (grid corners reuse the vertex the main grid already made, so
/// untouched neighbouring cells share it), each sampled from the same
/// terrain functions as any other vertex.
///
/// A road vertex is always the drivable surface - packed gravel, or a deck
/// where the ground beneath was water - never the cut/fill classes the
/// stamp records: those describe the *embankment*, and drawn along the road
/// itself they read as bands of rock and earth striping the carriageway.
#[allow(clippy::too_many_arguments)]
fn emit_corridor(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u16>,
    vertex_at: &mut impl FnMut(f32, f32, Option<(u8, f32)>) -> Vertex,
    terrain: &Terrain,
    corridor: &ribbon::Corridor,
    race: Option<&ribbon::Ribbon>,
    (origin_x, origin_z): (f32, f32),
    (cell, cells): (f32, usize),
) {
    let stride = cells + 1;
    let origin = Vec2::new(origin_x, origin_z);
    // Race ribbon rows anywhere near this tile, for placing track vertices.
    let race_rows = race
        .map(|r| r.rows_near(origin, origin + Vec2::splat(cell * cells as f32), 20.0))
        .unwrap_or_default();
    let index_of: Vec<u16> = corridor
        .built
        .vertices
        .iter()
        .map(|v| {
            let (column, row) = (v.pos.x / cell, v.pos.y / cell);
            if v.kind == Kind::Terrain {
                let (nearest_column, nearest_row) = (column.round(), row.round());
                let on_corner = (column - nearest_column).abs() < 1e-3
                    && (row - nearest_row).abs() < 1e-3
                    && (0.0..=cells as f32).contains(&nearest_column)
                    && (0.0..=cells as f32).contains(&nearest_row);
                if on_corner {
                    return (nearest_row as usize * stride + nearest_column as usize) as u16;
                }
            }
            let forced = (v.kind == Kind::Road).then(|| {
                let under = terrain
                    .field()
                    .overlay()
                    .sample(origin_x + v.pos.x, origin_z + v.pos.y);
                let surface = if under.surface == road_geometry::ROAD_BRIDGE {
                    road_geometry::ROAD_BRIDGE
                } else {
                    road_geometry::ROAD_FLAT
                };
                (surface, 1.0)
            });
            if let (Kind::Track(second_half), Some(race)) = (v.kind, race) {
                let mut vertex = vertex_at(column, row, Some((road_geometry::ROAD_FLAT, 1.0)));
                let world = origin + v.pos;
                if let Some(at) = race.locate(world, &race_rows) {
                    vertex = track_vertex(vertex, at, race.length(), second_half);
                }
                vertices.push(vertex);
                return (vertices.len() - 1) as u16;
            }
            vertices.push(vertex_at(column, row, forced));
            (vertices.len() - 1) as u16
        })
        .collect();

    // The ribbon module winds counter-clockwise in `(x, z)`; the terrain
    // grid's front faces are clockwise there.
    for [a, b, c] in &corridor.built.triangles {
        indices.extend_from_slice(&[
            index_of[*a as usize],
            index_of[*c as usize],
            index_of[*b as usize],
        ]);
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Turns an ordinary road vertex into a race-track one: see the vertex
/// conventions in [`crate::shaders`]. The texture coordinate - normally
/// baked sky and sun - carries the point's lateral offset and arc length,
/// so the shader can paint lines, kerbs and the start grid; the sun
/// visibility moves into the normal's `w` (as `-1 - sun`, which also flags
/// the vertex as track); sky openness is taken as open. The colour carries
/// the road's signed curvature in green, for where kerbs go.
fn track_vertex(
    mut vertex: Vertex,
    at: ribbon::TrackPoint,
    length: f32,
    second_half: bool,
) -> Vertex {
    let sun = vertex.uv.y;
    // Keep each half of the lap's arc length continuous: see `Kind::Track`.
    let s = if second_half && at.s < length * 0.25 {
        at.s + length
    } else if !second_half && at.s > length * 0.75 {
        at.s - length
    } else {
        at.s
    };
    vertex.uv = Vec2::new(at.lateral, s);
    vertex.normal.w = -1.0 - sun.clamp(0.0, 1.0);
    let curvature = (0.5 + at.curvature * 12.0).clamp(0.0, 1.0);
    vertex.color = [
        vertex.color[0],
        (curvature * 255.0).round() as u8,
        vertex.color[2],
        vertex.color[3],
    ];
    vertex
}

/// How many extra rounds of interior fanning [`subdivide_corridor_cell`]
/// applies inside a road-corridor cell, beyond the first quad-into-4-triangle
/// split every corridor cell already gets. `0` leaves that first split as the
/// whole of it (4 triangles instead of the ordinary 2, one new vertex at the
/// cell's own centre - a real, if modest, sharpening); `1` fans each of those
/// 4 again about its own centroid (12 triangles, 5 new vertices per cell) -
/// see that function's own doc comment for why any depth here is exactly as
/// crack-safe as depth `0`. Picked by hand against `--geom-stats`: depth `1`
/// roughly triples a corridor tile's vertex count over depth `0` while
/// staying a small fraction of the near ring's total budget (see this
/// module's own `corridor_subdivision_stays_within_the_per_mesh_vertex_and_index_budget`
/// test), and reads as meaningfully rounder in a screenshot where depth `0`
/// still shows a facet on the tightest curves.
const CORRIDOR_SUBDIVISION_DEPTH: u32 = 1;

/// One grid vertex, carried alongside its own fractional `(column, row)`
/// position so [`subdivide_corridor_cell`] can compute a new interior
/// point's position as a plain average of its parents' - the same
/// `vertex_at` closure `build_chunk` already threads through this function
/// then re-derives the world position from.
type CellVertex = (u16, f32, f32);

/// Replaces one grid cell's ordinary 2-triangle diagonal split with a finer
/// fan, for cells the road corridor overlay stamps - see
/// `CORRIDOR_SUBDIVISION_DEPTH`'s own doc comment for the resulting triangle
/// and vertex counts.
///
/// # Why this can never crack against an un-subdivided neighbour
///
/// Every new vertex this function adds is a *strict interior* point: the
/// cell's own four corners (`top_left`/`top_right`/`bottom_left`/
/// `bottom_right`, already pushed into `vertices` by `build_chunk`'s main
/// grid loop) are the only vertices ever shared with a neighbouring cell,
/// and this function never moves or duplicates them. The first split adds
/// one centre point and forms four triangles, each keeping exactly one of
/// the cell's own four boundary edges (`top_left`-`bottom_left` etc.)
/// unbroken - not one of those edges gains a vertex in the middle, so a
/// neighbouring cell that still draws its own ordinary, unsplit diagonal
/// across that same edge sees the identical straight line this cell does.
/// Recursing further (see `fan_triangle`) preserves that guarantee at every
/// depth for the same reason: each recursive step only ever adds a new
/// vertex at the average of a triangle's *current* three corners and keeps
/// each of the original boundary edges as a single edge of one of the three
/// new triangles - the boundary edge is never one of the two edges that meet
/// at the new interior point, so it is never the one split. This is what
/// lets a road corridor's tessellation vary cell-by-cell with no bookkeeping
/// about which neighbouring cells are also subdivided, unlike the LOD0/LOD1
/// seam (`ChunkSpec::skirt`'s own doc comment), which needs exactly that
/// bookkeeping and does not have it yet.
///
/// # Why every point here is forced onto the same road classification
///
/// Every vertex this function (and `fan_triangle`, recursively) creates is
/// passed `Some(forced_road)` rather than being left to make its own
/// `overlay.get` query at its own position - see `vertex_at`'s own doc
/// comment on `forced_road` for why an independent per-vertex query, at the
/// sub-metre spacing subdivision packs into one cell, could inconsistently
/// miss the overlay's own sparse ~0.5 m stamp and silently fall back to
/// natural ground colour and normal for a scattered few vertices - the bug
/// (confirmed by screenshot, `--road-shot`) this was written to fix.
fn subdivide_corridor_cell(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u16>,
    vertex_at: &mut impl FnMut(f32, f32, Option<(u8, f32)>) -> Vertex,
    // The `(surface, weight)` this whole cell was already classified under -
    // see `build_chunk`'s own `cell_road` and the `vertex_at` doc comment on
    // why every point this function creates is forced to it rather than
    // re-querying the overlay at its own slightly-offset position.
    forced_road: (u8, f32),
    // `[top_left, top_right, bottom_left, bottom_right]` - grouped into one
    // array (rather than four separate parameters) purely to stay under
    // clippy's `too_many_arguments` lint; the corners are still addressed by
    // name below for clarity.
    corners: [CellVertex; 4],
    // The local road direction at this cell (world `(dx, dz)`, zero if
    // unknown) - see [`tangent_biased_split`], which every recursive
    // interior split below uses instead of a plain corner-average centroid.
    tangent: Vec2,
    depth: u32,
) {
    let [top_left, top_right, bottom_left, bottom_right] = corners;
    let centre_column = (top_left.1 + top_right.1 + bottom_left.1 + bottom_right.1) * 0.25;
    let centre_row = (top_left.2 + top_right.2 + bottom_left.2 + bottom_right.2) * 0.25;
    let centre_index = vertices.len() as u16;
    vertices.push(vertex_at(centre_column, centre_row, Some(forced_road)));
    let centre: CellVertex = (centre_index, centre_column, centre_row);

    // Four triangles, each carrying exactly one of the cell's own boundary
    // edges - see this function's own doc comment for why that is what makes
    // every recursion depth crack-safe. Wound the same way the ordinary
    // 2-triangle split above is (`top_left, bottom_left, top_right` /
    // `top_right, bottom_left, bottom_right`), so a subdivided cell's
    // silhouette still faces the same way as an unsubdivided one.
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        top_left,
        bottom_left,
        centre,
        tangent,
        depth,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        bottom_left,
        bottom_right,
        centre,
        tangent,
        depth,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        bottom_right,
        top_right,
        centre,
        tangent,
        depth,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        top_right,
        top_left,
        centre,
        tangent,
        depth,
    );
}

/// The interior split point [`fan_triangle`] uses instead of a plain
/// corner-average centroid, when `tangent` is a real road direction - see
/// `nearest_road_tangent`. Zero `tangent` (no road found, or the whole
/// network is empty) falls back to the exact centroid, identical to what
/// this replaced.
///
/// Barycentric, not clamped: each vertex's weight is `(1 - BIAS)/3` plus up
/// to `BIAS` extra, redistributed by how *little* its own opposite edge
/// already aligns with the road direction - an edge already running along
/// the road pulls weight away from the vertex facing it, since a new edge
/// from the split point out to that vertex would otherwise cut roughly
/// *across* the road instead of with it. The point this produces still
/// tends to make the interior edges leaving it run more nearly along/across
/// the corridor than an arbitrary grid-diagonal-driven centroid would - the
/// issue's own "diagonal roads waste triangles" complaint, addressed at the
/// one place this mesher can safely vary tessellation shape without
/// touching a cell's own shared boundary (see `subdivide_corridor_cell`'s
/// doc comment on why that boundary can never move).
///
/// Every weight stays at or above `(1.0 - BIAS) / 3.0`, strictly positive
/// for *any* tangent angle whatsoever (each raw alignment term is bounded
/// in `[0, 1]`, so its normalized share can shrink towards `0` but never
/// below it) - the split point is therefore always strictly interior to the
/// triangle, at every recursion depth, exactly the property crack-safety
/// actually needs from whichever point gets chosen here (see
/// `fan_triangle`'s own doc comment).
fn tangent_biased_split(a: (f32, f32), b: (f32, f32), c: (f32, f32), tangent: Vec2) -> (f32, f32) {
    const BIAS: f32 = 0.6;
    let plain = ((a.0 + b.0 + c.0) / 3.0, (a.1 + b.1 + c.1) / 3.0);
    if tangent.length_squared() < 1e-8 {
        return plain;
    }
    let t = tangent.normalize();
    let verts = [a, b, c];
    let mut raw = [0.0f32; 3];
    for (i, r) in raw.iter_mut().enumerate() {
        let p = verts[(i + 1) % 3];
        let q = verts[(i + 2) % 3];
        let edge = Vec2::new(q.0 - p.0, q.1 - p.1);
        let alignment = if edge.length_squared() < 1e-8 {
            0.0
        } else {
            edge.normalize().dot(t).abs()
        };
        *r = 1.0 - alignment;
    }
    let sum: f32 = raw.iter().sum();
    if sum < 1e-6 {
        return plain;
    }
    let weight = [
        (1.0 - BIAS) / 3.0 + BIAS * raw[0] / sum,
        (1.0 - BIAS) / 3.0 + BIAS * raw[1] / sum,
        (1.0 - BIAS) / 3.0 + BIAS * raw[2] / sum,
    ];
    (
        verts[0].0 * weight[0] + verts[1].0 * weight[1] + verts[2].0 * weight[2],
        verts[0].1 * weight[0] + verts[1].1 * weight[1] + verts[2].1 * weight[2],
    )
}

/// The local road direction at world position `pos` - the unit tangent of
/// whichever segment, across every edge in `centrelines` (see
/// [`crate::terrain::Terrain::road_centrelines`]), sits nearest to it.
/// Zero vector if `centrelines` is empty (a seed with no road network).
///
/// Brute-force over every edge's every segment rather than any spatial
/// index: called once per road-corridor *cell* (see `build_chunk`'s own
/// call site), not per vertex, and a corridor cell is already a tiny
/// fraction of a chunk's cells - a few thousand segment-distance checks at
/// worst, nowhere near a per-frame or even a per-chunk-build cost worth
/// indexing against.
fn nearest_road_tangent(centrelines: &[Vec<Vec2>], pos: Vec2) -> Vec2 {
    let mut best_dist = f32::INFINITY;
    let mut best_dir = Vec2::ZERO;
    for line in centrelines {
        for pair in line.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let seg = b - a;
            let len = seg.length();
            if len < 1e-6 {
                continue;
            }
            let dir = seg / len;
            let along = (pos - a).dot(dir).clamp(0.0, len);
            let closest = a + dir * along;
            let dist = pos.distance(closest);
            if dist < best_dist {
                best_dist = dist;
                best_dir = dir;
            }
        }
    }
    best_dir
}

/// Recursively fans one triangle about an interior split point `depth`
/// times, emitting `3^depth` leaf triangles - see `subdivide_corridor_cell`'s
/// doc comment for why this never touches (and so never cracks) whichever
/// one of `a`/`b`/`c` is a shared cell-boundary vertex pair. `forced_road` is
/// threaded straight through to every `vertex_at` call this makes, the same
/// way `subdivide_corridor_cell` itself uses it. The split point itself is
/// [`tangent_biased_split`], not a plain corner-average centroid - see that
/// function's own doc comment for why biasing it towards the local road
/// direction is still exactly as crack-safe as the centroid it replaced.
#[allow(clippy::too_many_arguments)]
fn fan_triangle(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u16>,
    vertex_at: &mut impl FnMut(f32, f32, Option<(u8, f32)>) -> Vertex,
    forced_road: (u8, f32),
    a: CellVertex,
    b: CellVertex,
    c: CellVertex,
    tangent: Vec2,
    depth: u32,
) {
    if depth == 0 {
        indices.extend_from_slice(&[a.0, b.0, c.0]);
        return;
    }
    let (split_column, split_row) =
        tangent_biased_split((a.1, a.2), (b.1, b.2), (c.1, c.2), tangent);
    let index = vertices.len() as u16;
    vertices.push(vertex_at(split_column, split_row, Some(forced_road)));
    let split = (index, split_column, split_row);

    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        a,
        b,
        split,
        tangent,
        depth - 1,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        b,
        c,
        split,
        tangent,
        depth - 1,
    );
    fan_triangle(
        vertices,
        indices,
        vertex_at,
        forced_road,
        c,
        a,
        split,
        tangent,
        depth - 1,
    );
}

/// Drops a vertical skirt from every edge vertex of a tile's terrain grid,
/// down to `SKIRT_DEPTH` below its own height, and walls it in with a quad
/// per edge segment.
///
/// This is what stands in for real geomorphing (`#63`'s harder half, still
/// open) at the seam between this tile's tessellation and whatever borders
/// it at a different one: a T-junction crack there is a gap straight through
/// to the sky or the chunk beneath, and a skirt below the true edge means
/// that gap - wherever it actually falls, and however wide - looks like a
/// shadowed drop rather than a hole in the world. Deliberately crude next to
/// a fitted stitch or a height-blended edge: it costs one tile's perimeter
/// in extra quads, needs nothing known about whatever tile is on the other
/// side of the seam, and is never wrong in a way that reads as more broken
/// than the crack it is hiding would have.
///
/// Each skirt vertex's albedo is darkened from its edge vertex's own colour
/// rather than resampling anything - a few metres of vertical drop is not
/// worth another `Terrain` query - but its normal and baked lighting are
/// deliberately *not* carried over too. Both were authored for a horizontal,
/// sun-facing surface; kept on a vertical wall verbatim, the world shader's
/// own lighting can read the wall as *brighter* than the ground it exists to
/// hide, not darker - a lit-up wedge poking out of a hillside is worse than
/// the crack it replaces. Facing every skirt vertex straight down instead
/// guarantees the direct sun term reads as zero no matter where the sun
/// actually sits, so only the (already darkened) albedo and ambient light
/// show through - a flat shadowed drop, which is the entire point.
fn add_skirt(vertices: &mut Vec<Vertex>, indices: &mut Vec<u16>, stride: usize) {
    /// How far below the true surface the skirt hangs. Comfortably past the
    /// height difference two independently-sampled analytic surfaces a few
    /// tens of metres apart could plausibly disagree by - see
    /// `AnalyticParams`'s hill amplitude and the chatter octave in
    /// `analytic_height` for the terrain's own bound on that.
    const SKIRT_DEPTH: f32 = 6.0;
    /// Fraction of the true edge's albedo a skirt vertex keeps.
    const DARKEN: f32 = 0.45;

    let darken = |mut vertex: Vertex| -> Vertex {
        for channel in &mut vertex.color[..3] {
            *channel = (*channel as f32 * DARKEN) as u8;
        }
        vertex.normal = Vec3::NEG_Y.extend(0.0);
        vertex
    };

    let mut wall = |vertices: &mut Vec<Vertex>, a: usize, b: usize| {
        let top_a = darken(vertices[a]);
        let top_b = darken(vertices[b]);
        let mut bottom_a = top_a;
        bottom_a.position.y -= SKIRT_DEPTH;
        let mut bottom_b = top_b;
        bottom_b.position.y -= SKIRT_DEPTH;

        let first = vertices.len() as u16;
        vertices.extend_from_slice(&[top_a, top_b, bottom_b, bottom_a]);
        indices.extend_from_slice(&[first, first + 1, first + 2, first, first + 2, first + 3]);
    };

    for column in 0..stride - 1 {
        wall(vertices, column, column + 1); // Near edge (row 0).
        let far = (stride - 1) * stride;
        wall(vertices, far + column + 1, far + column); // Far edge, last row.
    }
    for row in 0..stride - 1 {
        wall(vertices, (row + 1) * stride, row * stride); // Left edge (column 0).
        let right = stride - 1;
        wall(vertices, row * stride + right, (row + 1) * stride + right); // Right edge.
    }
}

/// Writes each vertex's own baked sky openness and sun visibility into its
/// `uv`, the same convention [`build_chunk`] uses for the terrain mesh - u for
/// sky, v for sun.
///
/// This is what makes a rock or a shrub sitting in a ridge's shadow read as
/// shaded rather than glowing against a dark slope behind it: unlike the
/// buggy or the flags, which [`MeshBuilder::push_face`] leaves fully open to
/// the sky because the dynamic shadow map already covers them, static scenery
/// never moves, so it can - and should - carry the same baked terrain
/// lighting the ground under it does.
///
/// Sampled per vertex rather than once per object, and at each vertex's own
/// world height rather than the ground's: [`scenery`] only scatters boulders
/// and shrubs today, both short enough that this barely matters, but a taller
/// prop added later (a building, a tree) would have its canopy or roofline
/// wrongly pinned to its base's shadow otherwise - a tall object's top can
/// clear a ridge shadow its foot sits inside. Doing it right now, while it is
/// cheap, is what lets that later code reuse this function unchanged.
fn bake_static_lighting(builder: &mut MeshBuilder, terrain: &Terrain, sun: Vec3) {
    for vertex in &mut builder.vertices {
        let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
        vertex.uv.x = terrain.sky_openness_at(x, z, y);
        vertex.uv.y = terrain.sun_visibility_at(x, z, y, sun);
    }
}

/// Rewrites an already-built chunk's baked sun term for a new sun direction.
///
/// Everything else - height, normal, albedo, and sky openness - is left
/// exactly as it was: only the sun depends on where the sun is. That holds for
/// the scenery [`build_chunk`] appends after the terrain grid too, since
/// [`bake_static_lighting`] gives it the same two baked terms; its sun column
/// is redone here right alongside the terrain's, just sampled directly rather
/// than through the coarse lattice, since there are only a handful of prop
/// vertices per chunk. This is still the whole reason relighting is cheap next
/// to a rebuild: it recomputes one coarse lattice plus a few dozen point
/// samples instead of every terrain vertex's height, normal, patchiness and
/// albedo, and skips the scenery scatter - the expensive, RNG-driven part -
/// entirely.
fn relight_chunk(
    mesh: &mut Mesh,
    terrain: &Terrain,
    spec: ChunkSpec,
    (cx, cz): ChunkId,
    sun: Vec3,
) {
    let origin_x = cx as f32 * spec.tile_size;
    let origin_z = cz as f32 * spec.tile_size;
    let sun_lattice = Lattice::build(spec, origin_x, origin_z, |x, z| {
        terrain.sun_visibility(x, z, sun)
    });

    let stride = spec.cells + 1;
    let lattice = 1.0 / spec.lightmap_step as f32;
    // The first stride*stride vertices are the terrain grid, written in this
    // exact row-major order by build_chunk; anything past that is scenery.
    for (index, vertex) in mesh.vertices.iter_mut().enumerate() {
        if index < stride * stride {
            let (column, row) = (index % stride, index / stride);
            vertex.uv.y = sun_lattice.sample(column as f32 * lattice, row as f32 * lattice);
        } else {
            let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
            vertex.uv.y = terrain.sun_visibility_at(x, z, y, sun);
        }
    }
}

/// Width, in world metres, of the strip just inside the near ring's own
/// outer edge whose vertices blend towards the far ring instead of holding
/// their pure fine height right up to the boundary - see [`geomorph_seam`].
const GEOMORPH_BAND: f32 = 16.0;

/// Blends near-ring terrain vertices within [`GEOMORPH_BAND`] metres of the
/// near ring's own outer edge towards whatever the far ring is actually
/// drawing at that same point, so a straight run towards the seam sees a
/// smooth height ramp instead of the height popping the instant a tile drops
/// from the near ring to the (height-biased-down) far one.
///
/// `near` is expected to be built against [`ChunkSpec::LOD0`] and `far`
/// against a [`ChunkSpec::lod1_tuned`] variant of [`ChunkSpec::LOD1`] - call
/// this once per frame, after both caches' own [`ChunkCache::update`] has
/// run against the same `centre`.
///
/// Every candidate vertex is reprocessed from scratch on every call (the
/// true fine height outside the band, a blend inside it, unconditionally) -
/// **not** staggered across frames the way `ChunkCache::update`'s own
/// `BUILDS_PER_FRAME`/`RELIGHTS_PER_FRAME` budget their own work. An earlier
/// version did stagger this, processing only a handful of candidate tiles
/// per call on a rotating cursor - which is safe for those two (a chunk
/// either exists or does not, and a stale sun term is still a valid colour,
/// just an outdated one), but not for this: two tiles sharing an edge must
/// agree on that edge's height exactly, and staggering meant they could be
/// evaluated against a different, stale `centre` from whenever each was
/// last touched - a real, visible crack along the tile boundary, worse than
/// the pop this function exists to remove. Every vertex's height is a pure
/// function of `(x, z, centre)` regardless of which tile it is read from,
/// so as long as both neighbours are evaluated against the *same* `centre`
/// in the *same* call, they agree by construction - which requires doing
/// every candidate every time.
///
/// What keeps that affordable is two things together. `axis_band` below
/// narrows each candidate tile down to the columns/rows actually within
/// [`GEOMORPH_BAND`] of its outward-facing edge(s) before touching any
/// vertex, rather than visiting the full `(cells + 1)^2` grid and rejecting
/// most of it one vertex at a time - but because `GEOMORPH_BAND` is metres
/// wide while a tile is `tile_size` (64 m) across, and the near ring's own
/// radius lands exactly on a tile boundary, a candidate tile often still
/// qualifies along nearly its *entire* outward-facing edge, not a thin
/// strip - so the second, larger part of the fix is reading the fine side
/// of the blend off a coarse `Lattice` (see below) instead of calling
/// `Terrain::height` per vertex. Both were needed: with only the first, the
/// near ring's outermost shell still measured a real double-digit-
/// millisecond hit; see `--render-bench` in the `graphics-perf-benchmark`
/// skill.
///
/// The far ring's own vertex height is read directly via
/// [`ChunkCache::sample_height`] rather than recomputed, so the blend target
/// always matches what the far ring actually renders there, bias included -
/// and if that tile has not streamed in yet (a brief possibility right after
/// a seed change or a fast teleport), the vertex is simply left at its fine
/// height for one more call rather than blending towards nothing.
///
/// Height only: the vertex's baked normal, albedo and lighting terms are
/// left exactly as [`build_chunk`] wrote them. The band is thin and the
/// blend usually small, so the shading mismatch this leaves on the steepest
/// terrain is a smaller residue than the pop it replaces, not a fully
/// resolved seam - true per-vertex normal geomorphing is further polish on
/// top of this, not required to meet "no visible seam, no height pop."
pub(crate) fn geomorph_seam(
    near: &mut ChunkCache,
    far: &ChunkCache,
    terrain: &Terrain,
    centre: Vec3,
) {
    let half_extent = near.spec.radius as f32 * near.spec.tile_size;
    let band_start = half_extent - GEOMORPH_BAND;
    let cells = near.spec.cells;
    let stride = cells + 1;
    let tile_size = near.spec.tile_size;
    let cell = tile_size / cells as f32;

    // Chebyshev distance from `centre` to a world point - the same square,
    // per-axis-max metric `ChunkSpec::excludes_within` already uses for the
    // near/far exclusion boundary itself, so the blend reaches 1.0 right at
    // the same edge that boundary is defined against.
    let chebyshev = |x: f32, z: f32| (x - centre.x).abs().max((z - centre.z).abs());

    // Along one axis, a tile's `[0, stride)` grid indices split into at most
    // three stretches: a prefix within `band_start` of `axis_centre` on the
    // low side, a suffix within it on the high side, and (usually) a middle
    // stretch that is not in band from this axis at all. `prefix_end` is the
    // index just past the prefix (0 if there is none - `axis_min` itself is
    // already far enough on the low side to have no "still fine" prefix at
    // all); `suffix_start` is the index the suffix begins at (`stride` if
    // there is none). A linear scan rather than solving each cut point
    // algebraically: `stride` is only a few dozen, so the scan costs
    // nothing, and it cannot be off by one the way solving for a fractional
    // index and rounding it could - the exact thing that would reopen the
    // crack this function exists to close.
    let axis_band = |axis_min: f32, axis_centre: f32| -> (usize, usize) {
        let mut prefix_end = 0;
        while prefix_end < stride {
            let pos = axis_min + prefix_end as f32 * cell;
            if pos > axis_centre - band_start {
                break;
            }
            prefix_end += 1;
        }
        let mut suffix_start = stride;
        while suffix_start > 0 {
            let pos = axis_min + (suffix_start - 1) as f32 * cell;
            if pos < axis_centre + band_start {
                break;
            }
            suffix_start -= 1;
        }
        (prefix_end, suffix_start)
    };

    let lattice_step = 1.0 / near.spec.lightmap_step as f32;

    for (&(tx, tz), mesh) in near.chunks.iter_mut() {
        let min_x = tx as f32 * tile_size;
        let min_z = tz as f32 * tile_size;
        let max_x = min_x + tile_size;
        let max_z = min_z + tile_size;

        // Tile-level pre-filter, cheap (four corners, no vertex touched):
        // does this tile's footprint reach at all inside the band, and is
        // it still within the near ring's own edge at all. Chebyshev
        // distance is convex, so its extremes over an axis-aligned box are
        // always at a corner - checking all four is exact, not a heuristic.
        let corners = [
            (min_x, min_z),
            (max_x, min_z),
            (min_x, max_z),
            (max_x, max_z),
        ];
        let closest = corners
            .iter()
            .map(|&(x, z)| chebyshev(x, z))
            .fold(f32::INFINITY, f32::min);
        let farthest = corners
            .iter()
            .map(|&(x, z)| chebyshev(x, z))
            .fold(0.0, f32::max);
        if farthest < band_start || closest > half_extent {
            // Every vertex in this tile is either comfortably inside the
            // band's start (pure fine height, and was never touched to
            // begin with, so it is already correct) or already past the
            // near ring's own edge (about to be dropped by streaming).
            continue;
        }

        // Because `GEOMORPH_BAND` is metres wide but a tile is `tile_size`
        // (64 m) across, and the near ring's own radius lands on a tile
        // boundary, a tile that qualifies at all often qualifies almost
        // entirely along whichever axis faces outward - not just a thin
        // strip of it. Evaluating `Terrain::height` per vertex for that
        // much of the outermost ring measured as a real double-digit-
        // millisecond hit. So the fine side of the blend is read off a
        // coarse lattice instead, exactly the way `build_chunk` already
        // bakes sky openness and sun visibility (see [`Lattice`]) rather
        // than paying full per-vertex cost for a value that does not need
        // vertex-level precision - here, because it only feeds a blend
        // towards an even coarser far-ring target, not the mesh's real
        // geometry.
        let height_lattice = Lattice::build(near.spec, min_x, min_z, |x, z| terrain.height(x, z));

        let (col_prefix_end, col_suffix_start) = axis_band(min_x, centre.x);
        let (row_prefix_end, row_suffix_start) = axis_band(min_z, centre.z);
        // A column/row only needs visiting if it is NOT in the "definitely
        // fine" middle stretch on that axis - i.e. in the low-side prefix or
        // the high-side suffix.
        let col_in_band = |col: usize| col < col_prefix_end || col >= col_suffix_start;
        let row_in_band = |row: usize| row < row_prefix_end || row >= row_suffix_start;

        for row in 0..stride {
            let z = min_z + row as f32 * cell;
            let whole_row = row_in_band(row);
            for col in 0..stride {
                if !whole_row && !col_in_band(col) {
                    continue;
                }
                let x = min_x + col as f32 * cell;
                let vertex = &mut mesh.vertices[row * stride + col];
                let dist = chebyshev(x, z);
                let fine_y =
                    height_lattice.sample(col as f32 * lattice_step, row as f32 * lattice_step);
                if dist <= band_start {
                    vertex.position.y = fine_y;
                    continue;
                }
                let Some(coarse_y) = far.sample_height(x, z) else {
                    vertex.position.y = fine_y;
                    continue;
                };
                let weight = ((dist - band_start) / GEOMORPH_BAND).clamp(0.0, 1.0);
                // Smoothstep rather than a linear ramp, so the blend's own
                // slope reaches zero at both ends of the band instead of
                // kinking the surface where the band starts and ends.
                let weight = weight * weight * (3.0 - 2.0 * weight);
                vertex.position.y = fine_y + (coarse_y - fine_y) * weight;
            }
        }
    }
}

/// One archetype's tree character: what a tree rolled in that biome looks
/// like and how often greenery becomes one at all.
///
/// Indexed in parallel with [`biomes::ARCHETYPES`] by [`TREE_SPECIES`] - see
/// that table for why two of the six entries are `None`.
struct TreeSpecies {
    trunk_color: Vec3,
    canopy_color: Vec3,
    height: (f32, f32),
    /// How many recursive branch tiers past the trunk - see [`branch`]. Kept
    /// small (1-2) since every tier multiplies both the vertex cost and the
    /// child count; a chunk can carry several trees inside its shared
    /// `u16`-indexed mesh alongside its terrain grid and other scenery, so
    /// depth is the one knob most directly trading canopy complexity for
    /// that shared budget.
    branch_depth: u8,
    children: (usize, usize),
    lobes: usize,
}

/// Per-archetype tree character, in [`biomes::ARCHETYPES`] order (alpine,
/// mesa, savannah, boreal, dune, wetland).
///
/// Mesa and dune are `None`: both are already the driest niches on the
/// climate table (see `biomes::ARCHETYPES`'s `climate` field), and their
/// existing boulder/shrub scatter reads as the right kind of bare ground -
/// giving them trees would fight the aridity the archetype is there to
/// convey.
const TREE_SPECIES: [Option<TreeSpecies>; 6] = [
    // Alpine: sparse, gnarled, wind-bent - a single low branch tier.
    Some(TreeSpecies {
        trunk_color: Vec3::new(0.30, 0.26, 0.22),
        canopy_color: Vec3::new(0.28, 0.34, 0.30),
        height: (3.0, 5.5),
        branch_depth: 1,
        children: (2, 3),
        lobes: 2,
    }),
    None, // mesa
    // Savannah: a wide, flat-topped canopy on a tall bare trunk.
    Some(TreeSpecies {
        trunk_color: Vec3::new(0.33, 0.24, 0.16),
        canopy_color: Vec3::new(0.42, 0.40, 0.20),
        height: (4.5, 7.0),
        branch_depth: 1,
        children: (3, 4),
        lobes: 2,
    }),
    // Boreal: tall, dense-reading conifers.
    Some(TreeSpecies {
        trunk_color: Vec3::new(0.24, 0.17, 0.13),
        canopy_color: Vec3::new(0.10, 0.22, 0.14),
        height: (7.0, 11.0),
        branch_depth: 1,
        children: (3, 4),
        lobes: 2,
    }),
    None, // dune
    // Wetland: shorter, mossy, broad low canopy.
    Some(TreeSpecies {
        trunk_color: Vec3::new(0.26, 0.22, 0.15),
        canopy_color: Vec3::new(0.20, 0.32, 0.18),
        height: (4.0, 6.5),
        branch_depth: 1,
        children: (2, 3),
        lobes: 2,
    }),
];

/// Fraction of non-rocky, tree-capable greenery rolls that become a tree
/// rather than a shrub.
///
/// Tuned down from an initial `0.4` after `--geom-stats` showed the densest
/// chunks running 5x heavier than anything the game drew before trees - see
/// [`MeshBuilder::limb`] and `TreeSpecies::branch_depth`'s doc comment above
/// for the other half of that fix.
#[allow(dead_code)]
const TREE_CHANCE: f32 = 0.22;

/// The dominant archetype's index at a world position - see
/// `biomes::generate` for how [`crate::world::WorldField::biome`] is filled.
/// Falls back to alpine (index `0`) past the biome grid's edge, which only
/// ever happens a chunk or two beyond where the terrain itself is generated
/// meaningfully.
fn dominant_archetype(terrain: &Terrain, x: f32, z: f32) -> usize {
    let biome = terrain.field().biome();
    let Some((ix, iz)) = biome.index_at(x, z) else {
        return biomes::ALPINE;
    };
    biome.get_at(ix, iz)[0] as usize
}

/// One tapered limb of a tree's recursive branch structure - see [`branch`].
struct Limb {
    origin: Vec3,
    dir: Vec3,
    length: f32,
    radius: f32,
    depth: u8,
}

/// Adds one recursively-branched tree, trunk planted at `base`.
fn tree(builder: &mut MeshBuilder, rng: &mut Rng, base: Vec3, species: &TreeSpecies) {
    let trunk_height = rng.range(species.height.0, species.height.1);
    let trunk_radius = trunk_height * 0.045;
    branch(
        builder,
        rng,
        Limb {
            origin: base,
            dir: Vec3::Y,
            length: trunk_height,
            radius: trunk_radius,
            depth: species.branch_depth,
        },
        species,
    );
}

/// One segment of a tree's recursive branch structure: a tapered limb, either
/// forking into further, thinner limbs or - once `limb.depth` runs out -
/// terminating in a cluster of offset foliage lobes, the same
/// overlapping-box trick [`scenery`]'s shrubs use so foliage reads as foliage
/// rather than as a block stuck on a stick.
fn branch(builder: &mut MeshBuilder, rng: &mut Rng, limb: Limb, species: &TreeSpecies) {
    let Limb {
        origin,
        dir,
        length,
        radius,
        depth,
    } = limb;
    let dir = dir.normalize_or(Vec3::Y);
    let tip = origin + dir * length;
    // Tapered towards the tip even within one segment - what a child limb's
    // own radius will be, half again - so the trunk visibly narrows into its
    // branches rather than reading as a stack of equal-width tubes.
    builder.limb(origin, tip, radius, radius * 0.5, species.trunk_color);

    if depth == 0 {
        for lobe in 0..species.lobes {
            let spread = radius * 8.0 + length * 0.5;
            let offset = Vec3::new(
                rng.range(-0.5, 0.5) * spread,
                rng.range(0.0, 0.6) * spread,
                rng.range(-0.5, 0.5) * spread,
            );
            let lobe_size = spread * rng.range(0.7, 1.0);
            builder.blob(
                tip + offset,
                lobe_size * 0.6,
                lobe_size * 0.8,
                0.25,
                rng.next_u64() as u32,
                species.canopy_color * (0.9 + lobe as f32 * 0.06) * rng.range(0.9, 1.1),
            );
        }
        return;
    }

    let count = rng.range(species.children.0 as f32, species.children.1 as f32 + 1.0) as usize;
    for i in 0..count {
        let azimuth = (i as f32 / count as f32) * std::f32::consts::TAU + rng.range(-0.4, 0.4);
        let lean = rng.range(0.45, 0.85);
        let child_dir =
            (dir + Vec3::new(azimuth.cos(), 0.0, azimuth.sin()) * lean).normalize_or(Vec3::Y);
        let child_length = length * rng.range(0.55, 0.75);
        branch(
            builder,
            rng,
            Limb {
                origin: tip,
                dir: child_dir,
                length: child_length,
                radius: radius * 0.6,
                depth: depth - 1,
            },
            species,
        );
    }
}

/// What one scatter roll turns into.
#[derive(Clone, Copy)]
enum Prop {
    Boulder,
    Shrub,
    Tree,
    Conifer,
    Cactus,
    DryBush,
    GrassClump,
    Reeds,
}

/// Per-archetype scatter: the chance a roll places anything at all, and the
/// relative weight of each kind of prop, in [`biomes::ARCHETYPES`] order
/// (alpine, mesa, savannah, boreal, dune, wetland).
const BIOME_SCATTER: [(f32, &[(Prop, f32)]); 6] = [
    // Alpine: rock-strewn, with small wind-bent pines.
    (
        0.55,
        &[
            (Prop::Boulder, 0.45),
            (Prop::Conifer, 0.35),
            (Prop::Shrub, 0.2),
        ],
    ),
    // Mesa: boulders, cacti, scrub.
    (
        0.4,
        &[
            (Prop::Boulder, 0.4),
            (Prop::Cactus, 0.25),
            (Prop::DryBush, 0.35),
        ],
    ),
    // Savannah: grass in clumps, the odd flat-topped tree.
    (
        0.6,
        &[
            (Prop::GrassClump, 0.5),
            (Prop::Tree, 0.18),
            (Prop::DryBush, 0.17),
            (Prop::Boulder, 0.15),
        ],
    ),
    // Boreal: forest.
    (
        0.9,
        &[
            (Prop::Conifer, 0.72),
            (Prop::Shrub, 0.18),
            (Prop::Boulder, 0.1),
        ],
    ),
    // Dune: nearly bare.
    (
        0.22,
        &[
            (Prop::DryBush, 0.5),
            (Prop::Cactus, 0.3),
            (Prop::Boulder, 0.2),
        ],
    ),
    // Wetland: reeds, broadleaf trees, bushes.
    (
        0.75,
        &[(Prop::Reeds, 0.45), (Prop::Tree, 0.25), (Prop::Shrub, 0.3)],
    ),
];

fn pick_prop(rng: &mut Rng, table: &[(Prop, f32)]) -> Prop {
    let total: f32 = table.iter().map(|(_, w)| w).sum();
    let mut roll = rng.next_f32() * total;
    for &(prop, weight) in table {
        if roll < weight {
            return prop;
        }
        roll -= weight;
    }
    table[table.len() - 1].0
}

/// A conifer: a short trunk under three stacked cones, each narrower than
/// the one below, so it reads as a spruce from any side.
fn conifer(builder: &mut MeshBuilder, rng: &mut Rng, base: Vec3, scale: f32) {
    let height = rng.range(6.0, 12.0) * scale;
    let radius = height * rng.range(0.20, 0.26);
    let lean = Vec3::new(rng.range(-0.04, 0.04), 0.0, rng.range(-0.04, 0.04));
    let up = (Vec3::Y + lean).normalize();
    builder.limb(
        base - Vec3::Y * 0.3,
        base + up * height * 0.3,
        radius * 0.16,
        radius * 0.1,
        Vec3::new(0.25, 0.18, 0.13),
    );
    let shade = rng.range(0.85, 1.1);
    let needles = Vec3::new(0.07, 0.19, 0.11) * shade;
    for tier in 0..3 {
        let t = tier as f32;
        let bottom = base + up * height * (0.2 + t * 0.22);
        let top = base + up * height * (0.55 + t * 0.15 + if tier == 2 { 0.3 } else { 0.0 });
        let r = radius * (1.0 - t * 0.27);
        builder.limb(bottom, top, r, 0.05, needles * (1.0 + t * 0.07));
        // A floor under each cone, so it is not hollow from below.
        builder.limb(bottom, bottom + up * 0.01, 0.05, r, needles * 0.7);
    }
}

/// A saguaro-like cactus: a trunk and one or two arms that turn upwards.
fn cactus(builder: &mut MeshBuilder, rng: &mut Rng, base: Vec3) {
    let height = rng.range(2.2, 4.8);
    let r = rng.range(0.2, 0.3);
    let green = Vec3::new(0.22, 0.38, 0.20) * rng.range(0.85, 1.1);
    builder.limb(
        base - Vec3::Y * 0.2,
        base + Vec3::Y * height,
        r,
        r * 0.85,
        green,
    );
    builder.limb(
        base + Vec3::Y * height,
        base + Vec3::Y * (height + r * 0.6),
        r * 0.85,
        0.05,
        green,
    );
    let arms = 1 + (rng.next_f32() < 0.55) as usize;
    let first = rng.range(0.0, std::f32::consts::TAU);
    for arm in 0..arms {
        let angle = first + arm as f32 * std::f32::consts::PI * rng.range(0.8, 1.2);
        let out = Vec3::new(angle.cos(), 0.0, angle.sin());
        let at = base + Vec3::Y * height * rng.range(0.35, 0.6);
        let elbow = at + out * rng.range(0.6, 0.9);
        let tip = elbow + Vec3::Y * rng.range(0.8, 1.6);
        let ar = r * 0.65;
        builder.limb(at, elbow, ar, ar, green);
        builder.limb(elbow - Vec3::Y * ar, tip, ar, ar * 0.8, green);
        builder.limb(tip, tip + Vec3::Y * ar * 0.5, ar * 0.8, 0.04, green);
    }
}

/// A tuft of thin blades fanned out from one point, for dry grass and reeds.
fn blades(
    builder: &mut MeshBuilder,
    rng: &mut Rng,
    base: Vec3,
    count: usize,
    height: (f32, f32),
    spread: f32,
    colour: Vec3,
) {
    for _ in 0..count {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let out = Vec3::new(angle.cos(), 0.0, angle.sin());
        let h = rng.range(height.0, height.1);
        let foot = base + out * rng.range(0.0, spread * 0.4) - Vec3::Y * 0.05;
        let tip = foot + out * spread * rng.range(0.3, 1.0) + Vec3::Y * h;
        let width = Vec3::new(-out.z, 0.0, out.x) * h * 0.045;
        let tint = colour * rng.range(0.8, 1.15);
        builder.triangle(foot - width, foot + width, tip, tint, 1.0);
    }
}

/// Scatters props over one chunk, by biome: see [`BIOME_SCATTER`].
///
/// Scenery has no collision - it is kept small or out of the way enough to
/// drive through without noticing - and exists to give each kind of country
/// its own look and the eye something to measure speed against.
fn scenery(terrain: &Terrain, spec: ChunkSpec, (cx, cz): ChunkId) -> MeshBuilder {
    /// Rolls per chunk. Many are rejected for the biome's density, for being
    /// wet or on a cliff, so the number that survive varies with the ground,
    /// which is the point.
    const ATTEMPTS: usize = 46;
    const MAX_STEEPNESS: f32 = 0.45;

    // Seeding from the chunk coordinates keeps scenery in place as chunks are
    // dropped and rebuilt while driving around.
    let mut rng = Rng::new(
        terrain.seed
            ^ (cx as i64 as u64).wrapping_mul(0x9E37_79B9)
            ^ (cz as i64 as u64).wrapping_mul(0x85EB_CA6B),
    );
    let mut builder = MeshBuilder::new();

    for _ in 0..ATTEMPTS {
        let x = cx as f32 * spec.tile_size + rng.range(0.0, spec.tile_size);
        let z = cz as f32 * spec.tile_size + rng.range(0.0, spec.tile_size);
        // Every roll draws the same numbers whatever happens to it, so one
        // prop's rejection never reshuffles the ones after it.
        let mut own = Rng::new(rng.next_u64());
        let height = terrain.height(x, z);
        let steepness = terrain.steepness(x, z);
        let archetype = dominant_archetype(terrain, x, z);
        let (density, table) = BIOME_SCATTER[archetype];
        if own.next_f32() > density {
            continue;
        }
        if height < WATER_LEVEL + 0.6 || steepness > MAX_STEEPNESS {
            continue;
        }
        // Nothing grows or lies on a road or its embankment. Checked at the
        // point and a couple of metres either way, since a boulder (the
        // largest low thing placed here) reaches that far from its centre.
        let overlay = terrain.field().overlay();
        const CLEARANCE: f32 = 2.5;
        let on_road = [
            (0.0, 0.0),
            (CLEARANCE, 0.0),
            (-CLEARANCE, 0.0),
            (0.0, CLEARANCE),
            (0.0, -CLEARANCE),
        ]
        .iter()
        .any(|&(dx, dz)| overlay.sample(x + dx, z + dz).weight > 0.0);
        if on_road {
            continue;
        }

        let base = Vec3::new(x, height, z);
        let spin = Quat::from_rotation_y(own.range(0.0, std::f32::consts::TAU));
        let roll = Quat::from_rotation_x(own.range(-0.25, 0.25));

        // Rock on steep ground whatever the biome; reeds only by water.
        let mut prop = pick_prop(&mut own, table);
        if steepness > 0.25 {
            prop = Prop::Boulder;
        }
        if matches!(prop, Prop::Reeds) && height > WATER_LEVEL + 4.0 {
            prop = Prop::GrassClump;
        }
        match prop {
            Prop::Boulder => {
                // Three overlapping tilted blocks, so it does not read as a
                // crate the way a single box does. Tinted by the biome's own
                // ground: red in mesa country, pale in the desert.
                let size = own.range(0.7, 2.3);
                let grey = own.range(0.34, 0.48);
                let tint = biomes::ARCHETYPES[archetype].color;
                let stone = Vec3::new(grey, grey * 0.98, grey * 0.93).lerp(tint * 0.8, 0.35);
                // A main stone, half sunk, and a smaller one leaning on it.
                builder.blob(
                    base + Vec3::Y * size * 0.2,
                    size * 0.65,
                    size * 0.9,
                    0.35,
                    own.next_u64() as u32,
                    stone,
                );
                let beside = spin * Vec3::new(size * 0.6, 0.0, 0.0);
                if own.next_f32() < 0.45 {
                    builder.blob(
                        base + beside + Vec3::Y * size * 0.05,
                        size * 0.35,
                        size * 0.5,
                        0.4,
                        own.next_u64() as u32,
                        stone * 0.92,
                    );
                }
                let _ = roll;
            }
            Prop::Tree => {
                if let Some(species) = TREE_SPECIES[archetype].as_ref() {
                    tree(&mut builder, &mut own, base, species);
                }
            }
            Prop::Conifer => {
                let scale = if archetype == biomes::ALPINE {
                    0.6
                } else {
                    1.0
                };
                conifer(&mut builder, &mut own, base, scale);
            }
            Prop::Cactus => cactus(&mut builder, &mut own, base),
            Prop::GrassClump => {
                let straw = Vec3::new(0.62, 0.55, 0.30);
                blades(&mut builder, &mut own, base, 9, (0.5, 1.0), 0.7, straw);
            }
            Prop::Reeds => {
                let reed = Vec3::new(0.30, 0.40, 0.18);
                blades(&mut builder, &mut own, base, 12, (1.2, 2.2), 0.5, reed);
            }
            Prop::DryBush => {
                // A tangle of bare twigs with a few dusty leaves.
                let twig = Vec3::new(0.36, 0.30, 0.22);
                for _ in 0..5 {
                    let dir = Vec3::new(
                        own.range(-1.0, 1.0),
                        own.range(0.5, 1.2),
                        own.range(-1.0, 1.0),
                    );
                    builder.limb(base, base + dir * own.range(0.5, 1.0), 0.05, 0.015, twig);
                }
                let leaf = Vec3::new(0.42, 0.42, 0.26);
                builder.box_at(
                    base + Vec3::Y * 0.45,
                    spin * roll,
                    Vec3::ZERO,
                    Vec3::new(0.45, 0.25, 0.4),
                    leaf * own.range(0.8, 1.1),
                    1.0,
                );
            }
            Prop::Shrub => {
                // Three offset lobes, which reads as foliage where a single
                // block reads as a crate.
                let size = own.range(0.6, 1.5);
                let green = own.range(0.20, 0.32);
                let leaf = Vec3::new(green * 0.55, green, green * 0.38);
                for lobe in 0..3 {
                    let offset = Vec3::new(
                        own.range(-0.5, 0.5) * size,
                        size * (0.3 + lobe as f32 * 0.2),
                        own.range(-0.5, 0.5) * size,
                    );
                    let lobe_size = size * (0.8 - lobe as f32 * 0.16);
                    builder.blob(
                        base + offset,
                        lobe_size * 0.6,
                        lobe_size * 0.8,
                        0.3,
                        own.next_u64() as u32,
                        leaf * (1.0 + lobe as f32 * 0.18),
                    );
                }
            }
        }
    }

    builder
}

/// Merges a builder's triangles into an existing vertex and index buffer.
fn append(vertices: &mut Vec<Vertex>, indices: &mut Vec<u16>, extra: MeshBuilder) {
    let offset = vertices.len() as u16;
    vertices.extend(extra.vertices);
    indices.extend(extra.indices.into_iter().map(|index| index + offset));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::sun_direction;

    #[test]
    fn a_tiny_sun_nudge_does_not_disturb_the_cache() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        let mut cache = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD0);
        cache.prime(&terrain, Vec3::ZERO, sun);
        let built = cache.chunks.len();
        assert!(built > 0, "prime built nothing");

        // Not a real change - the kind of drift a slider produces just from
        // being read back after a save and reload.
        let nudged = sun_direction(34.0001, 60.0);
        cache.update(&terrain, Vec3::ZERO, nudged);

        assert_eq!(
            cache.chunks.len(),
            built,
            "a sub-threshold nudge dropped chunks"
        );
        assert!(
            cache.relight_queue.is_empty(),
            "a sub-threshold nudge queued a relight"
        );
    }

    #[test]
    fn moving_the_sun_relights_without_clearing_the_cache() {
        let terrain = Terrain::new(7);
        let dawn = sun_direction(10.0, 60.0);
        let noon = sun_direction(60.0, 60.0);

        let mut cache = ChunkCache::with_spec(terrain.seed, dawn, ChunkSpec::LOD0);
        cache.prime(&terrain, Vec3::ZERO, dawn);
        let before: HashMap<ChunkId, Vec<f32>> = cache
            .chunks
            .iter()
            .map(|(&id, mesh)| (id, mesh.vertices.iter().map(|v| v.uv.y).collect()))
            .collect();

        cache.update(&terrain, Vec3::ZERO, noon);

        // The cache was not cleared: every chunk that existed before still
        // does, under the same key - a real rebuild would have dropped and
        // reinserted them, which this cannot tell apart from "never left" but
        // the vertex-count and content checks below can.
        for id in before.keys() {
            assert!(
                cache.chunks.contains_key(id),
                "chunk {id:?} was dropped instead of relit"
            );
        }

        // Draining the relight queue should not need anything like a full
        // rebuild's worth of calls.
        cache.prime(&terrain, Vec3::ZERO, noon);
        assert!(
            cache.relight_queue.is_empty(),
            "relight queue never drained"
        );

        // And the baked sun term actually changed - a relight that leaves the
        // lighting untouched is a bug in the sun term specifically, not just a
        // dropped chunk.
        let mut any_changed = false;
        for (id, mesh) in &cache.chunks {
            let Some(old) = before.get(id) else { continue };
            for (new_vertex, old_v) in mesh.vertices.iter().zip(old) {
                if (new_vertex.uv.y - old_v).abs() > 1e-4 {
                    any_changed = true;
                }
            }
        }
        assert!(
            any_changed,
            "sun visibility did not change after moving the sun"
        );
    }

    /// [`ChunkCache::sample_height`] at a point sitting exactly on the
    /// cache's own vertex lattice must return that vertex's own baked
    /// height verbatim - `fx`/`fz` are both zero there, so any bilinear
    /// blending at all would only be able to get this wrong, not right.
    #[test]
    fn sample_height_at_a_lattice_point_matches_the_vertex_exactly() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
        far.prime(&terrain, Vec3::ZERO, sun);

        let cell = ChunkSpec::LOD1.tile_size / ChunkSpec::LOD1.cells as f32;
        // A handful of cells in from the tile's own corner, comfortably
        // inside a tile `prime` is guaranteed to have built around the
        // origin.
        let (x, z) = (cell * 3.0, cell * 3.0);
        let mesh = far.chunks.get(&(0, 0)).expect("tile (0, 0) not primed");
        let stride = ChunkSpec::LOD1.cells + 1;
        let expected = mesh.vertices[3 * stride + 3].position.y;

        let sampled = far.sample_height(x, z).expect("point should be resident");
        assert!(
            (sampled - expected).abs() < 1e-3,
            "sample_height({x}, {z}) = {sampled}, expected the vertex's own height {expected}"
        );
    }

    /// A point in a tile that was never built (far outside anything `prime`
    /// loaded) must come back `None`, not panic or silently return zero -
    /// `geomorph_seam` relies on this to fall back to the fine height
    /// gracefully when the far ring has not streamed a tile in yet.
    #[test]
    fn sample_height_is_none_outside_the_resident_area() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
        far.prime(&terrain, Vec3::ZERO, sun);

        let far_away = ChunkSpec::LOD1.tile_size * (ChunkSpec::LOD1.radius as f32 + 50.0);
        assert!(far.sample_height(far_away, far_away).is_none());
    }

    /// A near-ring vertex well inside the geomorph band's start must end up
    /// at its exact fine height, untouched by the far ring at all - the
    /// blend only exists right at the seam, not in the interior LOD0 is
    /// solely responsible for.
    #[test]
    fn a_vertex_deep_inside_lod0_keeps_its_pure_fine_height() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        let mut near = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD0);
        near.prime(&terrain, Vec3::ZERO, sun);
        let far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);

        geomorph_seam(&mut near, &far, &terrain, Vec3::ZERO);

        let mesh = near.chunks.get(&(0, 0)).expect("tile (0, 0) not primed");
        // Near the tile's own origin corner - about as far from LOD0's
        // outer edge (hundreds of metres away) as a point can be.
        let vertex = &mesh.vertices[0];
        let expected = terrain.height(vertex.position.x, vertex.position.z);
        assert!(
            (vertex.position.y - expected).abs() < 1e-3,
            "an interior vertex drifted from its fine height: {} vs {expected}",
            vertex.position.y
        );
    }

    /// A near-ring vertex sitting right at LOD0's own outer edge - where
    /// [`ChunkSpec::LOD1`]'s exclusion boundary is defined - must land on
    /// (or extremely close to) the far ring's own actual rendered height
    /// there, once the blend has fully settled: that is the entire point of
    /// geomorphing the seam, a continuous surface with no pop at the
    /// boundary the two rings hand off at.
    #[test]
    fn a_vertex_at_lod0s_outer_edge_matches_the_far_rings_rendered_height() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        let half_extent = ChunkSpec::LOD0.radius as f32 * ChunkSpec::LOD0.tile_size;

        let mut near = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD0);
        near.prime(&terrain, Vec3::ZERO, sun);
        let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
        far.prime(&terrain, Vec3::ZERO, sun);

        geomorph_seam(&mut near, &far, &terrain, Vec3::ZERO);

        let stride = ChunkSpec::LOD0.cells + 1;
        let mut checked = 0;
        for mesh in near.chunks.values() {
            for vertex in &mesh.vertices[..stride * stride] {
                let (x, z) = (vertex.position.x, vertex.position.z);
                let dist = x.abs().max(z.abs());
                // Right at the edge, within one geomorph band's worth of
                // slack for floating point / grid alignment.
                if (dist - half_extent).abs() > 1.0 {
                    continue;
                }
                let Some(far_y) = far.sample_height(x, z) else {
                    continue;
                };
                checked += 1;
                assert!(
                    (vertex.position.y - far_y).abs() < 0.5,
                    "edge vertex at ({x}, {z}) sits {} above true ground vs. the far ring's \
                     {far_y} - the seam has not fully closed",
                    vertex.position.y
                );
            }
        }
        assert!(checked > 0, "no edge vertex was actually found to check");
    }

    /// [`build_chunk`]'s scenery - appended after the terrain grid's
    /// `stride * stride` vertices - must never be touched by
    /// `geomorph_seam`: blending a boulder or a tree's own local geometry
    /// vertex-by-vertex independently of its neighbours would tear the
    /// model apart, not smooth a seam.
    #[test]
    fn geomorph_seam_never_touches_scenery_vertices() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        let mut near = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD0);
        near.prime(&terrain, Vec3::ZERO, sun);
        let far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);

        let stride = ChunkSpec::LOD0.cells + 1;
        let before: HashMap<ChunkId, Vec<Vec3>> = near
            .chunks
            .iter()
            .map(|(&id, mesh)| {
                (
                    id,
                    mesh.vertices[stride * stride..]
                        .iter()
                        .map(|v| v.position)
                        .collect(),
                )
            })
            .collect();

        geomorph_seam(&mut near, &far, &terrain, Vec3::ZERO);

        for (id, mesh) in &near.chunks {
            let expected = &before[id];
            let actual: Vec<Vec3> = mesh.vertices[stride * stride..]
                .iter()
                .map(|v| v.position)
                .collect();
            assert_eq!(&actual, expected, "chunk {id:?}'s scenery moved");
        }
    }

    /// The actual bug an earlier, staggered version of `geomorph_seam` had:
    /// two adjacent tiles share their edge vertices' `(x, z)` exactly, so
    /// whatever height each side computes for that edge must agree, or the
    /// seam between them shows as a visible crack - independent of, and on
    /// top of, the near/far seam this function exists to smooth in the
    /// first place. Staggering which tiles got reprocessed each call broke
    /// this: a tile touched this frame and its untouched neighbour could
    /// end up evaluated against different `centre` values, disagreeing at
    /// the shared edge. A single, un-staggered pass cannot have this
    /// problem - every vertex `geomorph_seam` writes this call is a pure
    /// function of `(x, z, centre)`, the same `centre` for the whole cache -
    /// but this pins that down directly rather than trusting the reasoning.
    #[test]
    fn geomorph_seam_agrees_with_neighbours_at_shared_edges() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        // A centre away from the origin, so the geomorph band actually
        // falls across some of the resident tiles rather than sitting
        // entirely past the edge of a cache primed around the origin.
        let centre = Vec3::new(120.0, 0.0, 80.0);
        let mut near = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD0);
        near.prime(&terrain, centre, sun);
        let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
        far.prime(&terrain, centre, sun);

        geomorph_seam(&mut near, &far, &terrain, centre);

        let stride = ChunkSpec::LOD0.cells + 1;
        let mut checked_edges = 0;
        for (&(tx, tz), mesh) in &near.chunks {
            // Right edge against the tile one step over in +x.
            if let Some(neighbour) = near.chunks.get(&(tx + 1, tz)) {
                for row in 0..stride {
                    let here = mesh.vertices[row * stride + (stride - 1)].position.y;
                    let there = neighbour.vertices[row * stride].position.y;
                    assert!(
                        (here - there).abs() < 1e-3,
                        "tiles ({tx}, {tz}) and ({}, {tz}) disagree at row {row}: {here} vs {there}",
                        tx + 1
                    );
                    checked_edges += 1;
                }
            }
            // Bottom edge against the tile one step over in +z.
            if let Some(neighbour) = near.chunks.get(&(tx, tz + 1)) {
                for col in 0..stride {
                    let here = mesh.vertices[(stride - 1) * stride + col].position.y;
                    let there = neighbour.vertices[col].position.y;
                    assert!(
                        (here - there).abs() < 1e-3,
                        "tiles ({tx}, {tz}) and ({tx}, {}) disagree at col {col}: {here} vs {there}",
                        tz + 1
                    );
                    checked_edges += 1;
                }
            }
        }
        assert!(
            checked_edges > 0,
            "no adjacent tile pair was actually checked"
        );
    }

    /// Finds a chunk near the seed's origin whose scenery scatter actually
    /// produced something, since [`scenery`] is attempt-and-reject and an
    /// unlucky chunk can come back empty.
    fn a_chunk_with_scenery(terrain: &Terrain) -> MeshBuilder {
        for radius in 0..8 {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let builder = scenery(terrain, ChunkSpec::LOD0, (dx, dz));
                    if !builder.vertices.is_empty() {
                        return builder;
                    }
                }
            }
        }
        panic!("no scenery found within 8 chunks of the origin");
    }

    #[test]
    fn static_scenery_carries_the_terrains_own_baked_lighting() {
        // The acceptance test for the plumbing itself: a static prop's
        // vertices must actually be sampled from the terrain's own
        // sun_visibility/sky_openness, at that vertex's own position and
        // height - not left at MeshBuilder::push_face's fully-open (1, 1)
        // default, which is what a mover like the buggy or the flags keeps.
        let terrain = Terrain::new(7);
        let sun = sun_direction(20.0, 55.0);
        let mut builder = a_chunk_with_scenery(&terrain);
        bake_static_lighting(&mut builder, &terrain, sun);

        let mut any_shaded = false;
        for vertex in &builder.vertices {
            let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
            let expected_sky = terrain.sky_openness_at(x, z, y);
            let expected_sun = terrain.sun_visibility_at(x, z, y, sun);
            assert!(
                (vertex.uv.x - expected_sky).abs() < 1e-5,
                "sky term at ({x}, {y}, {z}) was not sampled from the terrain"
            );
            assert!(
                (vertex.uv.y - expected_sun).abs() < 1e-5,
                "sun term at ({x}, {y}, {z}) was not sampled from the terrain"
            );
            if expected_sun < 0.999 || expected_sky < 0.999 {
                any_shaded = true;
            }
        }
        assert!(
            any_shaded,
            "every sampled scenery vertex came back fully open - the test terrain or sun \
             picked did not actually exercise shading"
        );
    }

    /// Finds a chunk id near the seed's origin whose scenery scatter
    /// actually produces something, mirroring [`a_chunk_with_scenery`] but
    /// returning the id itself rather than the built scenery - needed by
    /// the `scenery_radius` tests below, which rebuild the *same* tile
    /// under different specs and compare the results.
    fn a_chunk_id_with_scenery(terrain: &Terrain) -> ChunkId {
        for radius in 0..8 {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let builder = scenery(terrain, ChunkSpec::LOD0, (dx, dz));
                    if !builder.vertices.is_empty() {
                        return (dx, dz);
                    }
                }
            }
        }
        panic!("no scenery found within 8 chunks of the origin");
    }

    /// A tile's vertex count with scenery switched off entirely, at whatever
    /// spec and id are given - not necessarily `(cells + 1)^2`, since a road
    /// corridor crossing the tile (see `subdivide_corridor_cell`) adds a few
    /// more of its own regardless of scenery. The scenery tests below need
    /// this rather than the bare grid formula precisely because their own
    /// fixed test seed happens to route a road through the tile
    /// [`a_chunk_id_with_scenery`] finds - this isolates "how many vertices
    /// scenery itself added" from that incidental overlap instead of
    /// assuming a corridor never touches the tile under test.
    fn terrain_only_vertex_count(
        terrain: &Terrain,
        spec: ChunkSpec,
        id: ChunkId,
        sun: Vec3,
    ) -> usize {
        let no_scenery = ChunkSpec {
            scenery: false,
            ..spec
        };
        build_chunk(terrain, no_scenery, id, sun, Vec3::ZERO)
            .vertices
            .len()
    }

    /// `scenery_here` gates purely on `spec.scenery` before it ever looks at
    /// distance - a far ring spec handed an unrestricted (or even zero)
    /// `scenery_radius` must still never scatter anything, since it never
    /// scatters at all.
    #[test]
    fn scenery_here_is_false_for_a_spec_with_no_scenery_regardless_of_radius() {
        let spec = ChunkSpec {
            scenery_radius: f32::INFINITY,
            ..ChunkSpec::LOD1
        };
        assert!(!scenery_here(spec, (0, 0), Vec3::ZERO));
    }

    /// A tile whose footprint sits outside `scenery_radius` must build with
    /// no scenery at all - checked against a tile confirmed, via
    /// [`a_chunk_id_with_scenery`], to actually carry scenery once nothing
    /// cuts it short, so this is testing the radius cutting it off, not
    /// coincidentally landing on an empty tile.
    #[test]
    fn a_tile_beyond_scenery_radius_builds_with_no_scenery() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(20.0, 55.0);
        let id = a_chunk_id_with_scenery(&terrain);
        let terrain_only = terrain_only_vertex_count(&terrain, ChunkSpec::LOD0, id, sun);

        let restricted = ChunkSpec {
            scenery_radius: 0.0,
            ..ChunkSpec::LOD0
        };
        let mesh = build_chunk(&terrain, restricted, id, sun, Vec3::ZERO);
        assert_eq!(
            mesh.vertices.len(),
            terrain_only,
            "tile {id:?} still carried scenery past a scenery_radius of zero"
        );
    }

    /// The entire reason [`ChunkCache::scenery_scan_cursor`] has to be a
    /// continuous scan rather than a one-shot decision at build time: a
    /// tile built without scenery because it was outside `scenery_radius`
    /// must still gain scenery once the streaming centre drives close
    /// enough to it, even though the tile itself never left the near
    /// ring's own (much larger) streaming radius the whole time - so
    /// nothing else would ever have rebuilt it.
    #[test]
    fn a_chunk_gains_scenery_once_the_centre_moves_close_enough() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(20.0, 55.0);
        let id = a_chunk_id_with_scenery(&terrain);
        let (tx, tz) = id;
        let tile_centre = Vec3::new(
            (tx as f32 + 0.5) * CHUNK_SIZE,
            0.0,
            (tz as f32 + 0.5) * CHUNK_SIZE,
        );

        let spec = ChunkSpec {
            radius: 10,
            scenery_radius: 10.0,
            ..ChunkSpec::LOD0
        };
        let terrain_only = terrain_only_vertex_count(&terrain, spec, id, sun);
        let mut cache = ChunkCache::with_spec(terrain.seed, sun, spec);
        // Comfortably within the near ring's own 10-tile radius of `id`, but
        // hundreds of metres outside the 10 m scenery_radius.
        let far_centre = tile_centre + Vec3::new(300.0, 0.0, 300.0);
        cache.prime(&terrain, far_centre, sun);
        let before = cache
            .chunks
            .get(&id)
            .expect("tile not resident")
            .vertices
            .len();
        assert_eq!(
            before, terrain_only,
            "tile {id:?} already carried scenery before the centre ever approached it"
        );

        // Right on top of the tile's own centre, well inside scenery_radius.
        // `prime` runs `update` enough times on its own for the continuous
        // re-scan to reach every resident tile at least once.
        cache.prime(&terrain, tile_centre, sun);
        let after = cache
            .chunks
            .get(&id)
            .expect("tile not resident")
            .vertices
            .len();
        assert!(
            after > terrain_only,
            "tile {id:?} still carried no scenery after the centre moved inside \
             scenery_radius of it"
        );
    }

    /// The other direction of the same mechanism: a tile that already has
    /// scenery baked in loses it again once the centre retreats past
    /// `scenery_radius` - without this, decreasing the tuning panel's
    /// `scenery_view_radius` slider would only ever thin out scenery the
    /// player has not yet driven near, not scenery already loaded nearby.
    #[test]
    fn a_chunk_loses_scenery_once_the_centre_moves_away_again() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(20.0, 55.0);
        let id = a_chunk_id_with_scenery(&terrain);
        let (tx, tz) = id;
        let tile_centre = Vec3::new(
            (tx as f32 + 0.5) * CHUNK_SIZE,
            0.0,
            (tz as f32 + 0.5) * CHUNK_SIZE,
        );

        let spec = ChunkSpec {
            radius: 10,
            scenery_radius: 10.0,
            ..ChunkSpec::LOD0
        };
        let terrain_only = terrain_only_vertex_count(&terrain, spec, id, sun);
        let mut cache = ChunkCache::with_spec(terrain.seed, sun, spec);
        cache.prime(&terrain, tile_centre, sun);
        let with_scenery = cache
            .chunks
            .get(&id)
            .expect("tile not resident")
            .vertices
            .len();
        assert!(
            with_scenery > terrain_only,
            "test setup: tile {id:?} should already carry scenery this close to it"
        );

        let far_centre = tile_centre + Vec3::new(300.0, 0.0, 300.0);
        cache.prime(&terrain, far_centre, sun);
        let after = cache
            .chunks
            .get(&id)
            .expect("tile not resident")
            .vertices
            .len();
        assert_eq!(
            after, terrain_only,
            "tile {id:?} kept its scenery after the centre retreated past scenery_radius"
        );
    }

    /// #78 gap 6: the road the buggy drives on is `Terrain::height`, so the
    /// ribbon that draws it must not drift from that. Every vertex is sampled
    /// from it, which leaves only the flat facets between vertices - checked
    /// here by comparing the interpolated mesh surface to the true height at
    /// scattered points inside every road triangle of a real chunk.
    #[test]
    fn the_drawn_road_surface_matches_the_height_physics_reads() {
        let terrain = Terrain::new(1000);
        let spec = ChunkSpec::LOD0;
        let cell = spec.tile_size / spec.cells as f32;
        let id = (10, 10);
        let (origin_x, origin_z) = (id.0 as f32 * spec.tile_size, id.1 as f32 * spec.tile_size);
        let margin = Vec2::splat(cell);
        let ribbons = terrain.road_ribbons_in(
            Vec2::new(origin_x, origin_z) - margin,
            Vec2::new(origin_x + spec.tile_size, origin_z + spec.tile_size) + margin,
        );
        let corridor = ribbon::corridor(
            &ribbons,
            &ribbon::Grid {
                origin: Vec2::new(origin_x, origin_z),
                cell,
                cells: spec.cells,
            },
        )
        .expect("chunk (10, 10) is crossed by a road");

        let height_at = |p: Vec2| terrain.height(origin_x + p.x, origin_z + p.y);
        let mut worst = 0.0f32;
        let mut samples = 0;
        for tri in &corridor.built.triangles {
            let v = tri.map(|i| corridor.built.vertices[i as usize]);
            if v.iter().any(|v| v.kind != Kind::Road) {
                continue;
            }
            for (a, b) in [
                (0.2, 0.3),
                (0.5, 0.25),
                (0.1, 0.1),
                (0.33, 0.33),
                (0.6, 0.2),
            ] {
                let c = 1.0 - a - b;
                let p = v[0].pos * a + v[1].pos * b + v[2].pos * c;
                let surface =
                    height_at(v[0].pos) * a + height_at(v[1].pos) * b + height_at(v[2].pos) * c;
                let err = (surface - height_at(p)).abs();
                worst = worst.max(err);
                samples += 1;
            }
        }
        assert!(samples > 500, "only {samples} samples");
        // Physics and rendering agree to well under a wheel's contact patch
        // (a few centimetres in practice; the bound leaves room for where two
        // roads' stamps overlap at a junction).
        assert!(
            worst < 0.10,
            "ribbon surface strays {worst:.3} m from Terrain::height"
        );
    }

    /// Two neighbouring chunks share a seam edge, and each builds its own
    /// mesh: a vertex one puts on it that the other lacks is a T-junction,
    /// which opens a hairline hole to whatever is beneath (the water plane,
    /// in the field). A cell cut at the road outline puts vertices on its
    /// edges, so every chunk also cuts the ring of cells just outside it -
    /// the way its neighbour will - to learn what to expect there. Checked
    /// over a block of chunks a road runs through; every vertex on a seam must
    /// have a partner on the other side.
    #[test]
    fn neighbouring_chunks_put_the_same_vertices_on_their_shared_seam() {
        let terrain = Terrain::new(1000);
        let sun = sun_direction(20.0, 55.0);
        let spec = ChunkSpec {
            scenery: false,
            ..ChunkSpec::LOD0
        };
        let size = spec.tile_size;
        let mut checked = 0;
        for cx in 0..6 {
            for cz in 18..23 {
                let a = build_chunk(&terrain, spec, (cx, cz), sun, Vec3::ZERO);
                for (dx, dz) in [(1, 0), (0, 1)] {
                    let b = build_chunk(&terrain, spec, (cx + dx, cz + dz), sun, Vec3::ZERO);
                    let seam = |mesh: &Mesh| -> Vec<f32> {
                        mesh.vertices
                            .iter()
                            .map(|v| v.position)
                            .filter(|p| {
                                if dx == 1 {
                                    (p.x - (cx + 1) as f32 * size).abs() < 0.003
                                } else {
                                    (p.z - (cz + 1) as f32 * size).abs() < 0.003
                                }
                            })
                            .map(|p| if dx == 1 { p.z } else { p.x })
                            .collect()
                    };
                    let (sa, sb) = (seam(&a), seam(&b));
                    for (from, to) in [(&sa, &sb), (&sb, &sa)] {
                        for &v in from {
                            let nearest = to
                                .iter()
                                .map(|&w| (w - v).abs())
                                .fold(f32::INFINITY, f32::min);
                            assert!(
                                nearest < 0.006,
                                "chunk ({cx},{cz}) -> ({},{}): seam vertex at {v} has no partner                                  (nearest {nearest:.3} m)",
                                cx + dx,
                                cz + dz
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 1000, "only {checked} seam vertices checked");
    }

    /// Timing tool (see `docs/performance.md`); run alone with `--ignored`.
    #[test]
    #[ignore]
    fn time_build_phases() {
        let terrain = Terrain::new(1000);
        let sun = sun_direction(20.0, 55.0);
        let spec = ChunkSpec::LOD0;
        let (mut lat, mut scen, mut total) = (0.0, 0.0, 0.0);
        let mut n = 0;
        for cx in 0..6 {
            for cz in 18..22 {
                let (ox, oz) = (cx as f32 * spec.tile_size, cz as f32 * spec.tile_size);
                let t = std::time::Instant::now();
                let _ = Lattice::build(spec, ox, oz, |x, z| terrain.sky_openness(x, z));
                let _ = Lattice::build(spec, ox, oz, |x, z| terrain.sun_visibility(x, z, sun));
                lat += t.elapsed().as_secs_f64() * 1000.0;
                let t = std::time::Instant::now();
                let mut sc = scenery(&terrain, spec, (cx, cz));
                bake_static_lighting(&mut sc, &terrain, sun);
                scen += t.elapsed().as_secs_f64() * 1000.0;
                let t = std::time::Instant::now();
                let _ = build_chunk(&terrain, spec, (cx, cz), sun, Vec3::ZERO);
                total += t.elapsed().as_secs_f64() * 1000.0;
                n += 1;
            }
        }
        let n = n as f64;
        eprintln!(
            "per chunk: lattices {:.1} ms, scenery+bake {:.1} ms, whole build {:.1} ms",
            lat / n,
            scen / n,
            total / n
        );
    }

    /// Timing tool (see `docs/performance.md`). Flips the process-global
    /// `ribbon::set_enabled`, so run it alone: `cargo test --release --
    /// --ignored time_road_chunks --nocapture`, never with other tests.
    #[test]
    #[ignore]
    fn time_road_chunks() {
        let terrain = Terrain::new(1000);
        let sun = sun_direction(20.0, 55.0);
        let spec = ChunkSpec::LOD0;
        for enabled in [false, true] {
            ribbon::set_enabled(enabled);
            let mut times = Vec::new();
            let mut verts = 0;
            for cx in 0..8 {
                for cz in 18..24 {
                    let t = std::time::Instant::now();
                    let mesh = build_chunk(&terrain, spec, (cx, cz), sun, Vec3::ZERO);
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                    verts += mesh.vertices.len();
                }
            }
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mean = times.iter().sum::<f64>() / times.len() as f64;
            eprintln!(
                "ribbon {enabled}: mean {mean:.1} ms  median {:.1}  p90 {:.1}  max {:.1}  ({} chunks, {verts} verts)",
                times[times.len() / 2], times[times.len() * 9 / 10], times[times.len() - 1], times.len()
            );
        }
        ribbon::set_enabled(true);
    }

    /// No boulder, shrub or tree is placed on a road or its embankment.
    #[test]
    fn scenery_keeps_off_the_road() {
        let terrain = Terrain::new(1000);
        let spec = ChunkSpec::LOD0;
        let overlay = terrain.field().overlay();
        let mut vertices_checked = 0;
        for cx in 0..6 {
            for cz in 18..23 {
                let builder = scenery(&terrain, spec, (cx, cz));
                for v in builder.vertices.iter().map(|v| v.position) {
                    // Only what touches the ground: a canopy may overhang.
                    if v.y - terrain.height(v.x, v.z) > 0.6 {
                        continue;
                    }
                    vertices_checked += 1;
                    assert!(
                        overlay.sample(v.x, v.z).weight == 0.0,
                        "scenery vertex at ({:.1}, {:.1}) sits on a road (chunk {cx},{cz})",
                        v.x,
                        v.z
                    );
                }
            }
        }
        assert!(
            vertices_checked > 100,
            "only {vertices_checked} scenery vertices"
        );
    }

    /// The road ribbon cuts the terrain grid along its outline; wherever a
    /// cut cell meets an uncut one, every triangle edge must still be shared
    /// by two triangles *by position*. A cell edge with one triangle is a
    /// T-junction, and on a steep cut face its height error is decimetres -
    /// a visible hairline crack. Matched at 2 mm; edges under 25 cm are
    /// slivers where the outline crosses a grid line at a shallow angle (a
    /// millimetre or so of position, ~1 mm of height) and are not cracks.
    #[test]
    fn a_road_corridor_leaves_no_t_junctions_in_the_real_mesh() {
        use std::collections::HashMap;
        type Cell = (i64, i64);
        let terrain = Terrain::new(1000);
        let sun = sun_direction(20.0, 55.0);
        let spec = ChunkSpec {
            scenery: false,
            ..ChunkSpec::LOD0
        };
        let key =
            |v: Vec3| -> Cell { ((v.x * 500.0).round() as i64, (v.z * 500.0).round() as i64) };
        let mut corridor_cells = 0;
        for id in [(10, 10), (10, 9), (9, 10)] {
            let mesh = build_chunk(&terrain, spec, id, sun, Vec3::ZERO);
            let (origin_x, origin_z) = (id.0 as f32 * spec.tile_size, id.1 as f32 * spec.tile_size);
            let mut edges: HashMap<(Cell, Cell), (u32, Vec3, Vec3)> = HashMap::new();
            for tri in mesh.indices.chunks(3) {
                for k in 0..3 {
                    let a = mesh.vertices[tri[k] as usize].position;
                    let b = mesh.vertices[tri[(k + 1) % 3] as usize].position;
                    let (ka, kb) = (key(a), key(b));
                    if ka != kb {
                        edges.entry((ka.min(kb), ka.max(kb))).or_insert((0, a, b)).0 += 1;
                    }
                }
            }
            let on_border = |v: Vec3| {
                let (dx, dz) = (v.x - origin_x, v.z - origin_z);
                let edge = spec.tile_size;
                dx.abs() < 0.01
                    || dz.abs() < 0.01
                    || (dx - edge).abs() < 0.01
                    || (dz - edge).abs() < 0.01
            };
            for (count, a, b) in edges.values() {
                let long = (*a - *b).length() > 0.25;
                assert!(
                    *count == 2 || !long || (on_border(*a) && on_border(*b)),
                    "chunk {id:?}: edge {a:?} -> {b:?} is used by {count} triangle(s)"
                );
            }
            corridor_cells += mesh.vertices.iter().filter(|v| v.color[3] < 230).count();
        }
        assert!(
            corridor_cells > 100,
            "the chosen chunks should contain a road"
        );
    }

    #[test]
    fn build_chunk_bakes_lighting_into_its_scenery_not_just_its_terrain_grid() {
        // build_chunk must actually call the baking step above on the scenery
        // it appends, rather than leaving it at the MeshBuilder default -
        // this pins that wiring down, since a chunk that forgot to call
        // bake_static_lighting would still compile and look identical to a
        // reviewer skimming build_chunk's terrain-grid loop.
        let terrain = Terrain::new(7);
        let sun = sun_direction(20.0, 55.0);

        let mut found_prop = false;
        for radius in 0..8 {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let id = (dx, dz);
                    // Not the bare `(cells + 1)^2` grid formula: a road
                    // corridor crossing this tile (see
                    // `subdivide_corridor_cell`) can add its own extra
                    // terrain vertices before scenery is ever appended, and
                    // those are lit the ordinary lattice-sampled way, not
                    // the direct per-vertex way this test checks scenery
                    // against - skipping only past the true terrain/scenery
                    // boundary is what keeps this test about scenery lighting
                    // specifically.
                    let terrain_only =
                        terrain_only_vertex_count(&terrain, ChunkSpec::LOD0, id, sun);
                    let mesh = build_chunk(&terrain, ChunkSpec::LOD0, id, sun, Vec3::ZERO);
                    for vertex in mesh.vertices.iter().skip(terrain_only) {
                        found_prop = true;
                        let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
                        let expected_sun = terrain.sun_visibility_at(x, z, y, sun);
                        assert!(
                            (vertex.uv.y - expected_sun).abs() < 1e-5,
                            "a scenery vertex in the built chunk still carried an \
                             unbaked sun term"
                        );
                    }
                    if found_prop {
                        return;
                    }
                }
            }
        }
        panic!("no scenery found within 8 chunks of the origin");
    }

    #[test]
    fn relighting_a_chunk_also_updates_its_scenerys_sun_term() {
        // relight_chunk exists so a moved sun does not force a full rebuild;
        // now that scenery carries a baked sun term too, leaving it behind on
        // relight would mean a rock or shrub keeps yesterday's shadow forever
        // after the first relight, silently drifting out of sync with the
        // ground under it.
        let terrain = Terrain::new(7);
        let dawn = sun_direction(10.0, 60.0);
        let noon = sun_direction(60.0, 60.0);
        let stride = CHUNK_CELLS + 1;

        let mut id = None;
        let mut mesh = None;
        for radius in 0..8 {
            'search: for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let candidate =
                        build_chunk(&terrain, ChunkSpec::LOD0, (dx, dz), dawn, Vec3::ZERO);
                    if candidate.vertices.len() > stride * stride {
                        id = Some((dx, dz));
                        mesh = Some(candidate);
                        break 'search;
                    }
                }
            }
            if mesh.is_some() {
                break;
            }
        }
        let id = id.expect("no chunk with scenery found within 8 chunks of the origin");
        let mut mesh = mesh.unwrap();
        let before: Vec<f32> = mesh.vertices[stride * stride..]
            .iter()
            .map(|v| v.uv.y)
            .collect();

        relight_chunk(&mut mesh, &terrain, ChunkSpec::LOD0, id, noon);

        let after: Vec<f32> = mesh.vertices[stride * stride..]
            .iter()
            .map(|v| v.uv.y)
            .collect();
        assert_ne!(
            before, after,
            "relighting left every scenery vertex's sun term untouched"
        );

        for (vertex, expected) in mesh.vertices[stride * stride..].iter().zip(&after) {
            let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
            let recomputed = terrain.sun_visibility_at(x, z, y, noon);
            assert!(
                (expected - recomputed).abs() < 1e-5,
                "relit scenery sun term did not match a fresh sample"
            );
        }
    }

    /// A single tree must actually build real geometry, and every index it
    /// emits must point at one of its own vertices - the recursive branch
    /// structure is the one part of `scenery` complex enough that an
    /// off-by-one in the child count or depth could plausibly emit a dangling
    /// index instead of just drawing wrong.
    #[test]
    fn a_tree_produces_well_indexed_geometry() {
        let species = TREE_SPECIES
            .iter()
            .find_map(|s| s.as_ref())
            .expect("at least one archetype should grow trees");
        let mut rng = Rng::new(1234);
        let mut builder = MeshBuilder::new();
        tree(&mut builder, &mut rng, Vec3::ZERO, species);

        assert!(!builder.vertices.is_empty(), "tree produced no geometry");
        assert!(
            !builder.indices.is_empty(),
            "tree produced vertices but no triangles"
        );
        for &index in &builder.indices {
            assert!(
                (index as usize) < builder.vertices.len(),
                "tree emitted an index past its own vertex buffer"
            );
        }
    }

    /// Mesa and dune are the driest niches on the climate table - see
    /// `TREE_SPECIES`'s doc comment - and must never grow a tree no matter
    /// how the density roll lands.
    #[test]
    fn arid_archetypes_have_no_tree_species() {
        assert!(TREE_SPECIES[biomes::ARCHETYPES
            .iter()
            .position(|a| a.name == "mesa")
            .unwrap()]
        .is_none());
        assert!(TREE_SPECIES[biomes::ARCHETYPES
            .iter()
            .position(|a| a.name == "dune")
            .unwrap()]
        .is_none());
    }

    /// `height_bias_steepness_scale` exists because a flat `height_bias`
    /// alone was measured to leave a real, large gap: the far ring's coarse
    /// bilinear surface can sit more than ten metres *above* the true
    /// heightfield on steep ground - see that field's doc comment for the
    /// full reasoning. This pins that measurement down as a regression
    /// test: if a future terrain change (a wider amplitude range, a new
    /// archetype's ridge term) pushes the worst-case divergence past what
    /// LOD1's bias budget (`height_bias` at zero steepness up to
    /// `height_bias + height_bias_steepness_scale` at a vertical wall)
    /// actually covers, the far ring would start poking through the near
    /// ring again exactly like it did before this fix - silently, since
    /// nothing else here would catch it.
    #[test]
    fn lod1s_height_bias_budget_covers_the_worst_measured_terrain_divergence() {
        let cell = ChunkSpec::LOD1.tile_size / ChunkSpec::LOD1.cells as f32;
        let lod1 = ChunkSpec::LOD1;
        let mut overall_max = 0.0f32;
        for seed in [1000u64, 7, 42, 99, 12345, 8675309, 2, 500000, 777, 55555] {
            let terrain = Terrain::new(seed);
            let extent = 900.0f32;
            let step = 3.0f32;
            let mut x = -extent;
            while x <= extent {
                let mut z = -extent;
                while z <= extent {
                    let gx0 = (x / cell).floor() * cell;
                    let gz0 = (z / cell).floor() * cell;
                    let h00 = terrain.height(gx0, gz0);
                    let h10 = terrain.height(gx0 + cell, gz0);
                    let h01 = terrain.height(gx0, gz0 + cell);
                    let h11 = terrain.height(gx0 + cell, gz0 + cell);
                    let tx = (x - gx0) / cell;
                    let tz = (z - gz0) / cell;
                    let interp = h00 * (1.0 - tx) * (1.0 - tz)
                        + h10 * tx * (1.0 - tz)
                        + h01 * (1.0 - tx) * tz
                        + h11 * tx * tz;
                    // Positive: the far ring's coarse surface sits above the
                    // true ground, which is the only direction that can
                    // poke through LOD0.
                    let dev = interp - terrain.height(x, z);
                    if dev > overall_max {
                        overall_max = dev;
                    }
                    z += step;
                }
                x += step;
            }
        }
        let bias_budget = lod1.height_bias + lod1.height_bias_steepness_scale;
        assert!(
            overall_max < bias_budget,
            "far ring's coarse surface diverged {overall_max}m above true ground, past LOD1's \
             {bias_budget}m bias budget (height_bias {} + height_bias_steepness_scale {}) - \
             it will poke through the near ring again",
            lod1.height_bias,
            lod1.height_bias_steepness_scale
        );
    }

    /// A whole chunk's scenery - terrain grid plus boulders, shrubs and any
    /// trees rolled into it - must stay within the `u16` index space
    /// `MeshBuilder` and `append` both rely on; see `mesh.rs`'s doc comment
    /// on why chunk meshes share one buffer instead of one per feature.
    #[test]
    fn a_built_chunks_geometry_never_overflows_its_u16_index_space() {
        let terrain = Terrain::new(11);
        for radius in 0..6 {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let mesh = build_chunk(
                        &terrain,
                        ChunkSpec::LOD0,
                        (dx, dz),
                        sun_direction(30.0, 60.0),
                        Vec3::ZERO,
                    );
                    assert!(
                        mesh.vertices.len() <= u16::MAX as usize + 1,
                        "chunk ({dx}, {dz}) built {} vertices, past the u16 index ceiling",
                        mesh.vertices.len()
                    );
                }
            }
        }
    }

    /// Finds a chunk id, within `radius` tiles of the origin, whose terrain
    /// overlay actually stamps a road corridor through it - the fixture the
    /// corridor-tessellation and material-code tests below both need,
    /// mirroring how [`a_chunk_id_with_scenery`] finds one with scenery.
    fn a_chunk_id_with_a_road(terrain: &Terrain, radius: i32) -> ChunkId {
        for r in 0..=radius {
            for dz in -r..=r {
                for dx in -r..=r {
                    let min_x = dx as f32 * CHUNK_SIZE;
                    let min_z = dz as f32 * CHUNK_SIZE;
                    let step = CHUNK_SIZE / 8.0;
                    for i in 0..8 {
                        for j in 0..8 {
                            let x = min_x + i as f32 * step;
                            let z = min_z + j as f32 * step;
                            if terrain
                                .field()
                                .overlay()
                                .get(x, z)
                                .is_some_and(|cell| cell.weight > 0.0)
                            {
                                return (dx, dz);
                            }
                        }
                    }
                }
            }
        }
        panic!("no road corridor found within {radius} chunks of the origin");
    }

    /// #33's own tessellation ask, checked directly: a road-corridor cell
    /// must come out of `build_chunk` with more geometry than the plain
    /// `2`-triangle diagonal split every ordinary cell gets, and the extra
    /// vertices must stay strictly interior (never renumbering, moving or
    /// duplicating one of the grid's own shared corners) - see
    /// `subdivide_corridor_cell`'s own doc comment for why that is what
    /// keeps this crack-free against an un-subdivided neighbour.
    #[test]
    fn a_road_corridor_gets_finer_tessellation_than_open_ground() {
        let terrain = Terrain::new(11);
        let sun = sun_direction(30.0, 60.0);
        let stride = CHUNK_CELLS + 1;
        let base_vertices = stride * stride;
        let base_triangles = CHUNK_CELLS * CHUNK_CELLS * 2;

        let road_id = a_chunk_id_with_a_road(&terrain, 6);
        let spec = ChunkSpec {
            scenery: false,
            ..ChunkSpec::LOD0
        };
        let mesh = build_chunk(&terrain, spec, road_id, sun, Vec3::ZERO);

        assert!(
            mesh.vertices.len() > base_vertices,
            "chunk {road_id:?} carries a road but built exactly the bare grid's \
             {base_vertices} vertices - corridor cells were not subdivided"
        );
        assert_eq!(
            mesh.indices.len() % 3,
            0,
            "indices are not a whole number of triangles"
        );
        assert!(
            mesh.indices.len() / 3 > base_triangles,
            "chunk {road_id:?} carries a road but built exactly the bare grid's \
             {base_triangles} triangles"
        );

        // Every one of the base grid's own (cells+1)^2 corner vertices must
        // still be present, at its own exact grid position - subdivision
        // adds vertices, it never renumbers or displaces the ones a
        // neighbouring cell might share.
        let cell = CHUNK_SIZE / CHUNK_CELLS as f32;
        let (tx, tz) = road_id;
        let origin_x = tx as f32 * CHUNK_SIZE;
        let origin_z = tz as f32 * CHUNK_SIZE;
        for row in 0..stride {
            for column in 0..stride {
                let index = row * stride + column;
                let expected_x = origin_x + column as f32 * cell;
                let expected_z = origin_z + row as f32 * cell;
                let position = mesh.vertices[index].position;
                assert!(
                    (position.x - expected_x).abs() < 1e-3
                        && (position.z - expected_z).abs() < 1e-3,
                    "grid corner ({column}, {row}) moved from its expected position"
                );
            }
        }
    }

    /// A vertex the mesher actually stamped as a road (per its own overlay
    /// query) must carry a material code [`road_geometry::material_code`]
    /// recognises as "on road" - i.e. distinctly below
    /// [`road_geometry::NOT_ROAD_MATERIAL`], the value every other lit
    /// vertex in the game keeps writing to that same channel by default.
    /// This is the mesher-side half of #33's shader-switch ask: the
    /// fragment shader can only switch its grain on the code if the mesher
    /// actually writes something other than "no override" here.
    #[test]
    fn road_vertices_carry_a_material_code_distinct_from_ordinary_ground() {
        let terrain = Terrain::new(11);
        let sun = sun_direction(30.0, 60.0);
        let road_id = a_chunk_id_with_a_road(&terrain, 6);
        let spec = ChunkSpec {
            scenery: false,
            ..ChunkSpec::LOD0
        };
        let mesh = build_chunk(&terrain, spec, road_id, sun, Vec3::ZERO);

        let mut found_road_material = false;
        for vertex in &mesh.vertices {
            let (x, y, z) = (vertex.position.x, vertex.position.y, vertex.position.z);
            let on_overlay = terrain
                .field()
                .overlay()
                .get(x, z)
                .is_some_and(|cell| cell.weight > 0.0);
            let alpha = vertex.color[3] as f32 / 255.0;
            if on_overlay {
                found_road_material = true;
                assert!(
                    alpha < 0.9,
                    "vertex at ({x}, {y}, {z}) sits on a stamped road cell but its \
                     material code ({alpha}) reads as ordinary ground"
                );
            }
        }
        assert!(
            found_road_material,
            "no vertex in road chunk {road_id:?} landed on a stamped overlay cell - \
             test fixture did not actually exercise a road"
        );
    }

    /// LOD1's own vertex format and index safety are already covered by the
    /// mesher being fully parameterized over `ChunkSpec` - the same
    /// `build_chunk` path LOD0's test above exercises - but LOD1's *far
    /// larger* tile (`FAR_TILE_SIZE`, 8x LOD0's) is worth its own u16 check
    /// since a coarser cell count does not automatically mean a smaller
    /// mesh once scenery is added back in later; today it has none, but this
    /// pins down the terrain grid alone regardless.
    #[test]
    fn a_far_ring_tile_never_overflows_its_u16_index_space() {
        let terrain = Terrain::new(11);
        for dz in -2..=2 {
            for dx in -2..=2 {
                let mesh = build_chunk(
                    &terrain,
                    ChunkSpec::LOD1,
                    (dx, dz),
                    sun_direction(30.0, 60.0),
                    Vec3::ZERO,
                );
                assert!(
                    mesh.vertices.len() <= u16::MAX as usize + 1,
                    "far tile ({dx}, {dz}) built {} vertices, past the u16 index ceiling",
                    mesh.vertices.len()
                );
            }
        }
    }

    /// `ChunkSpec::LOD1` has `scenery: false` specifically so the far ring
    /// never scatters boulders, shrubs or trees - see that field's doc
    /// comment. A far tile's mesh should be exactly its terrain grid, with no
    /// extra vertices appended past `(cells + 1)^2` plus its skirt.
    #[test]
    fn a_far_ring_tile_carries_no_scenery() {
        let terrain = Terrain::new(11);
        let stride = ChunkSpec::LOD1.cells + 1;
        // Universal per-tile skirting is off (see ChunkSpec::skirt's doc
        // comment - it painted a visible dark line along every internal
        // LOD1-to-LOD1 boundary), so a far tile's mesh should be exactly its
        // terrain grid today. Revisit this alongside that field if it is
        // ever turned back on for specific edges.
        for radius in 0..4 {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let mesh = build_chunk(
                        &terrain,
                        ChunkSpec::LOD1,
                        (dx, dz),
                        sun_direction(30.0, 60.0),
                        Vec3::ZERO,
                    );
                    assert_eq!(
                        mesh.vertices.len(),
                        stride * stride,
                        "far tile ({dx}, {dz}) carried scenery past its terrain grid"
                    );
                }
            }
        }
    }

    /// A tile the far ring's own exclusion square (see
    /// `ChunkSpec::inner_exclude`) fully contains must never be built or
    /// kept - that ground is LOD0's job, and drawing both would waste a
    /// build for nothing the near ring does not already cover.
    #[test]
    fn the_far_ring_never_builds_inside_its_exclusion_square() {
        let terrain = Terrain::new(11);
        let sun = sun_direction(34.0, 60.0);
        let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
        far.prime(&terrain, Vec3::ZERO, sun);

        for &(tx, tz) in far.chunks.keys() {
            assert!(
                !ChunkSpec::LOD1.excludes(Vec3::ZERO, (tx, tz)),
                "far ring kept tile ({tx}, {tz}), which its own exclusion square should have skipped"
            );
        }
        assert!(!far.chunks.is_empty(), "far ring built nothing at all");
    }

    /// `ChunkSpec::lod1_tuned`'s whole safety argument, now that
    /// `near_view_radius` and `far_view_radius` are both live: the far
    /// ring's exclusion boundary is set *directly* from the near ring's own
    /// current reach (`near_reach`), not independently derived from a
    /// shared constant the way the compile-time `ChunkSpec::LOD1` still is -
    /// so the two structurally cannot drift apart into a gap no matter what
    /// either radius is tuned to, across the whole range the panel allows.
    #[test]
    fn the_far_ring_always_excludes_up_to_exactly_the_live_near_reach() {
        for near_reach in [2.0 * CHUNK_SIZE, 5.0 * CHUNK_SIZE, 10.0 * CHUNK_SIZE] {
            let far = ChunkSpec::lod1_tuned(12, 2.0, 20.0, near_reach);
            assert_eq!(
                far.inner_exclude, near_reach,
                "lod1_tuned's inner_exclude did not track near_reach exactly"
            );
        }
    }

    /// The drop-side threshold (`inner_exclude - inner_exclude_drop_margin`)
    /// must never go negative even at `near_view_radius`'s smallest tunable
    /// value - a negative threshold would mean `excludes_for_drop` clamps it
    /// to zero (see that method), collapsing the hysteresis band
    /// `inner_exclude_drop_margin` exists for and reopening the build-drop-
    /// build-drop flicker it was added to prevent.
    #[test]
    fn the_far_rings_drop_threshold_stays_non_negative_at_the_smallest_tunable_near_reach() {
        let smallest_near_reach = 2.0 * CHUNK_SIZE; // near_view_radius's own panel minimum
        let far = ChunkSpec::lod1_tuned(12, 2.0, 20.0, smallest_near_reach);
        let drop_threshold = far.inner_exclude - far.inner_exclude_drop_margin;
        assert!(
            drop_threshold >= 0.0,
            "drop threshold ({drop_threshold}) went negative at the smallest tunable near \
             reach ({smallest_near_reach}m)"
        );
    }

    /// The far ring's exclusion square must never be wider than LOD0's own
    /// guaranteed minimum reach from the streaming centre at the
    /// *compile-time default* - see `ChunkSpec::LOD1`'s `inner_exclude`
    /// value and the reasoning in its doc comment. The live game no longer
    /// reads this constant directly (see `lod1_tuned` and the coupling
    /// tests above), but plenty of other tests in this module still build
    /// against the bare `ChunkSpec::LOD1` for convenience, so this pins the
    /// constant itself down too: if this ever regresses (someone widens
    /// `ChunkSpec::LOD1.inner_exclude` without checking), a gap opens
    /// between the two rings that no test rendering the actual meshes would
    /// catch nearly as cheaply as this arithmetic does.
    #[test]
    fn the_far_rings_exclusion_never_exceeds_lod0s_guaranteed_minimum_reach() {
        let lod0_minimum_reach = CHUNK_RADIUS as f32 * CHUNK_SIZE;
        assert!(
            ChunkSpec::LOD1.inner_exclude <= lod0_minimum_reach,
            "far ring's inner_exclude ({}) exceeds LOD0's guaranteed minimum reach ({}) - \
             a gap between the two rings is now possible",
            ChunkSpec::LOD1.inner_exclude,
            lod0_minimum_reach
        );
        // The drop threshold (inner_exclude - inner_exclude_drop_margin) is
        // strictly smaller than inner_exclude itself, so if the build-side
        // threshold is already safe, the drop-side one - the one that
        // actually governs how close a tile is allowed to sit before it is
        // removed - is automatically safe too. Asserting it anyway pins the
        // *direction* of the margin down: a margin subtracted the wrong way
        // (added instead of subtracted) would silently widen this past
        // inner_exclude and reopen exactly the gap the test above rules out.
        let lod1 = ChunkSpec::LOD1;
        let drop_threshold = lod1.inner_exclude - lod1.inner_exclude_drop_margin;
        assert!(
            drop_threshold <= lod0_minimum_reach,
            "far ring's drop threshold ({drop_threshold}) exceeds LOD0's guaranteed minimum \
             reach ({lod0_minimum_reach}) - inner_exclude_drop_margin is applied the wrong way"
        );
    }

    /// The whole reason `inner_exclude_drop_margin` exists: a tile that has
    /// just become eligible to build (poking outside the tighter
    /// `inner_exclude` square) must not also already be eligible to drop -
    /// otherwise a camera sitting still at exactly that distance would
    /// build and drop the same tile every single frame. This is the bug an
    /// earlier version of `excludes_for_drop` actually had: it added the
    /// margin instead of subtracting it, which widened the drop threshold
    /// past the build one and made a freshly-built tile droppable on the
    /// very next call.
    #[test]
    fn a_freshly_buildable_far_tile_is_not_also_immediately_droppable() {
        let lod1 = ChunkSpec::LOD1;
        // Any tile that pokes outside the build threshold at this centre -
        // which one exactly does not matter, only that `excludes` agrees
        // it is buildable, so the second assertion below is checking the
        // real invariant rather than an assumption about which tile that is.
        let id = (0, 0);
        let centre = Vec3::ZERO;

        assert!(
            !lod1.excludes(centre, id),
            "test setup: tile {id:?} should already be buildable at this centre"
        );
        assert!(
            !lod1.excludes_for_drop(centre, id),
            "tile {id:?} became buildable and immediately droppable in the same instant - \
             the hysteresis dead zone between the two thresholds has collapsed to nothing"
        );
    }

    /// [`tangent_biased_split`]'s whole safety argument: whatever the
    /// tangent's angle, the resulting point's barycentric weights must stay
    /// strictly inside `(0, 1)` - see that function's own doc comment for
    /// why anything less (a weight touching `0`) would put the split point
    /// on the triangle's own boundary, exactly what would crack against an
    /// unsubdivided neighbour the way `subdivide_corridor_cell`'s doc
    /// comment warns against. Swept across a full turn rather than a
    /// handful of hand-picked angles, since the whole point of the bias
    /// formula is that it has no special-cased angle to get right.
    #[test]
    fn tangent_biased_split_always_stays_strictly_inside_the_triangle() {
        let (a, b, c) = ((0.0, 0.0), (1.0, 0.0), (0.0, 1.0));
        const STEPS: usize = 73; // an awkward, non-round divisor of 360 degrees
        for i in 0..STEPS {
            let angle = i as f32 / STEPS as f32 * std::f32::consts::TAU;
            let tangent = Vec2::new(angle.cos(), angle.sin());
            let (x, y) = tangent_biased_split(a, b, c, tangent);

            // Barycentric weights of (x, y) against (a, b, c): solve
            // x = w_a*a + w_b*b + w_c*c, w_a+w_b+w_c=1, for this
            // particular right-triangle choice of a/b/c that's just
            // w_b = x, w_c = y, w_a = 1 - x - y.
            let (w_b, w_c) = (x, y);
            let w_a = 1.0 - w_b - w_c;
            for (name, w) in [("a", w_a), ("b", w_b), ("c", w_c)] {
                assert!(
                    w > 1e-4 && w < 1.0 - 1e-4,
                    "angle {angle:.3}: weight {name} = {w} is not strictly \
                     interior - the split point would sit on or outside \
                     the triangle's own boundary"
                );
            }
        }
    }

    /// A zero tangent (no road segment found at all, e.g. an empty network)
    /// must fall back to exactly the plain corner-average centroid this
    /// replaced - the same point every corridor cell used before this
    /// module knew anything about road direction.
    #[test]
    fn tangent_biased_split_with_no_tangent_is_the_plain_centroid() {
        let (a, b, c) = ((0.0, 0.0), (2.0, 0.0), (1.0, 3.0));
        let (x, y) = tangent_biased_split(a, b, c, Vec2::ZERO);
        assert!((x - 1.0).abs() < 1e-5 && (y - 1.0).abs() < 1e-5);
    }

    /// [`nearest_road_tangent`] should return the unit direction of whichever
    /// segment is actually closest, not just the closest edge's first
    /// segment - a network with more than one edge, and a query point close
    /// to the second edge's own segment, is what would catch a version that
    /// forgot to compare across edges.
    #[test]
    fn nearest_road_tangent_picks_the_truly_closest_segment_across_edges() {
        let far_edge = vec![Vec2::new(-100.0, -100.0), Vec2::new(-90.0, -100.0)];
        let near_edge = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)];
        let centrelines = vec![far_edge, near_edge];

        let tangent = nearest_road_tangent(&centrelines, Vec2::new(5.0, 0.5));
        assert!(
            (tangent - Vec2::new(1.0, 0.0)).length() < 1e-4,
            "expected the near edge's own +X tangent, got {tangent:?}"
        );
    }

    #[test]
    fn nearest_road_tangent_is_zero_for_an_empty_network() {
        assert_eq!(nearest_road_tangent(&[], Vec2::new(1.0, 2.0)), Vec2::ZERO);
    }

    /// Regression test for #75, the "dark jagged shard" bug: a road-corridor
    /// vertex's shading normal must approach the natural, un-smoothed normal
    /// *continuously* as `weight` fades towards `0` at the embankment's
    /// outer edge, not switch to it the instant weight actually reaches
    /// zero. The bug was exactly that hard switch - `blend_road_normal` at
    /// `weight` just above zero must stay close to its own value at
    /// `weight = 0` (which is `natural` outright), even when `smoothed` and
    /// `natural` disagree sharply (steep, chattery ground is precisely
    /// where they do).
    #[test]
    fn blend_road_normal_is_continuous_as_weight_fades_to_zero() {
        let smoothed = Vec3::new(0.6, 0.7, -0.3).normalize();
        // A wildly different "natural" normal - the chattery, near-vertical
        // case that made the discontinuity visible on steep ground.
        let natural = Vec3::new(-0.8, 0.2, 0.5).normalize();

        let at_zero = blend_road_normal(smoothed, natural, 0.0);
        assert!(
            (at_zero - natural).length() < 1e-5,
            "weight 0 should read back as exactly the natural normal"
        );

        let just_above_zero = blend_road_normal(smoothed, natural, 0.01);
        assert!(
            (just_above_zero - at_zero).length() < 0.05,
            "a tiny weight above zero produced a shading normal far from \
             weight-zero's own value ({just_above_zero:?} vs {at_zero:?}) - \
             exactly the hard switch #75 was caused by"
        );

        let at_one = blend_road_normal(smoothed, natural, 1.0);
        assert!(
            (at_one - smoothed).length() < 1e-5,
            "weight 1 should read back as exactly the smoothed normal"
        );
    }
}
#[cfg(test)]
mod watertight {
    use super::*;
    use crate::gfx::sun_direction;
    use std::collections::{BTreeSet, HashMap};

    /// Every chunk any part of the race circuit's corridor touches.
    fn circuit_chunks(terrain: &Terrain, spec: ChunkSpec) -> BTreeSet<ChunkId> {
        let mut out = BTreeSet::new();
        let Some(circuit) = terrain.race_circuit() else {
            return out;
        };
        for pair in circuit.windows(2) {
            let steps = (pair[0].distance(pair[1]) / 4.0).ceil().max(1.0) as usize;
            for k in 0..steps {
                let p = pair[0].lerp(pair[1], k as f32 / steps as f32);
                for (dx, dz) in [
                    (0.0, 0.0),
                    (25.0, 0.0),
                    (-25.0, 0.0),
                    (0.0, 25.0),
                    (0.0, -25.0),
                ] {
                    out.insert(world_to_chunk(
                        spec.tile_size,
                        Vec3::new(p.x + dx, 0.0, p.y + dz),
                    ));
                }
            }
        }
        out
    }

    /// An undirected edge between two positions quantised to a millimetre.
    type EdgeKey = ((i64, i64), (i64, i64));

    /// Edges used by only one triangle that are not on the chunk's border,
    /// and edges used by more than two: holes and folds.
    fn defects(mesh: &Mesh, min: Vec2, max: Vec2) -> (Vec<(Vec2, Vec2)>, usize) {
        let key = |p: Vec3| ((p.x * 1000.0).round() as i64, (p.z * 1000.0).round() as i64);
        let mut edges: HashMap<EdgeKey, usize> = HashMap::new();
        let mut big: HashMap<EdgeKey, usize> = HashMap::new();
        for tri in mesh.indices.chunks(3) {
            let vs: Vec<&Vertex> = tri.iter().map(|&i| &mesh.vertices[i as usize]).collect();
            // Skirt walls hang straight down; they are not surface.
            if vs.iter().any(|v| v.normal.y < -0.99) {
                continue;
            }
            let flat = |v: &Vertex| Vec2::new(v.position.x, v.position.z);
            let (a, b, c) = (flat(vs[0]), flat(vs[1]), flat(vs[2]));
            let area = (b - a).perp_dot(c - a).abs() * 0.5;
            let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
            // Overlap only matters where it is wider than a sliver: two copies
            // of a hair-thin triangle over identical vertices cannot even
            // z-fight visibly.
            if area > 1e-4 && 2.0 * area / longest.max(1e-6) > 0.012 {
                for i in 0..3 {
                    let (a, b) = (key(vs[i].position), key(vs[(i + 1) % 3].position));
                    *big.entry((a.min(b), a.max(b))).or_default() += 1;
                }
            }
            for i in 0..3 {
                let (a, b) = (key(vs[i].position), key(vs[(i + 1) % 3].position));
                if a == b {
                    continue;
                }
                *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        let on_border = |k: (i64, i64)| {
            let p = Vec2::new(k.0 as f32 / 1000.0, k.1 as f32 / 1000.0);
            (
                (p.x - min.x).abs() < 0.003,
                (p.x - max.x).abs() < 0.003,
                (p.y - min.y).abs() < 0.003,
                (p.y - max.y).abs() < 0.003,
            )
        };
        let mut open = Vec::new();
        let mut folds = 0;
        for (&(a, b), &count) in &edges {
            let length = Vec2::new((a.0 - b.0) as f32, (a.1 - b.1) as f32).length() / 1000.0;
            if big.get(&(a, b)).copied().unwrap_or(0) > 2 && length > 0.01 {
                folds += 1;
            }
            if count == 1 {
                let (ba, bb) = (on_border(a), on_border(b));
                let same_side =
                    (ba.0 && bb.0) || (ba.1 && bb.1) || (ba.2 && bb.2) || (ba.3 && bb.3);
                if !same_side {
                    open.push((
                        Vec2::new(a.0 as f32 / 1000.0, a.1 as f32 / 1000.0),
                        Vec2::new(b.0 as f32 / 1000.0, b.1 as f32 / 1000.0),
                    ));
                }
            }
        }
        (open, folds)
    }

    fn check(seed: u64) {
        let terrain = Terrain::new(seed);
        let sun = sun_direction(20.0, 55.0);
        let spec = ChunkSpec {
            scenery: false,
            ..ChunkSpec::LOD0
        };
        let chunks = circuit_chunks(&terrain, spec);
        assert!(
            chunks.len() > 20,
            "seed {seed}: only {} circuit chunks",
            chunks.len()
        );
        let size = spec.tile_size;
        let mut meshes: HashMap<ChunkId, Mesh> = HashMap::new();
        let mut problems = Vec::new();
        for &id in &chunks {
            let mesh = build_chunk(&terrain, spec, id, sun, Vec3::ZERO);
            let min = Vec2::new(id.0 as f32 * size, id.1 as f32 * size);
            let (open, folds) = defects(&mesh, min, min + Vec2::splat(size));
            // Millimetre slivers at the weld tolerance are sub-pixel at any
            // distance; a crack a centimetre long is not.
            // A hairline crack opens between two vertices a hair apart that
            // just missed the weld (see `ribbon::WELD_TOLERANCE`): sub-pixel,
            // and unavoidable for any weld threshold. A real hole has no such
            // pair at its ends.
            let points: Vec<Vec2> = mesh
                .vertices
                .iter()
                .map(|v| Vec2::new(v.position.x, v.position.z))
                .collect();
            let hairline = |e: Vec2| {
                points
                    .iter()
                    .any(|&p| p.distance(e) > 1e-4 && p.distance(e) < 0.003)
            };
            let open: Vec<(Vec2, Vec2)> = open
                .into_iter()
                .filter(|&(a, b)| a.distance(b) > 0.01 && !hairline(a) && !hairline(b))
                .collect();
            if !open.is_empty() || folds > 0 {
                problems.push(format!(
                    "chunk {id:?}: {} open edges (first {:?}), {folds} folded",
                    open.len(),
                    open.first()
                ));
            }
            meshes.insert(id, mesh);
        }
        // Seams between neighbouring circuit chunks.
        for &(cx, cz) in &chunks {
            for (dx, dz) in [(1, 0), (0, 1)] {
                let other = (cx + dx, cz + dz);
                let (Some(a), Some(b)) = (meshes.get(&(cx, cz)), meshes.get(&other)) else {
                    continue;
                };
                // Vertices on the seam, and (as partners) every vertex within
                // a hair of it: a partner a millimetre inside its own chunk
                // still closes the seam to a sub-pixel hairline.
                let seam = |mesh: &Mesh, within: f32| -> Vec<Vec2> {
                    mesh.vertices
                        .iter()
                        .filter(|v| v.normal.y > -0.99)
                        .map(|v| v.position)
                        .filter(|p| {
                            if dx == 1 {
                                (p.x - (cx + 1) as f32 * size).abs() < within
                            } else {
                                (p.z - (cz + 1) as f32 * size).abs() < within
                            }
                        })
                        .map(|p| Vec2::new(p.x, p.z))
                        .collect()
                };
                for (from, to) in [
                    (seam(a, 0.0005), seam(b, 0.003)),
                    (seam(b, 0.0005), seam(a, 0.003)),
                ] {
                    for &v in &from {
                        let v_on = if dx == 1 { v.y } else { v.x };
                        let nearest = to
                            .iter()
                            .map(|w| w.distance(v))
                            .fold(f32::INFINITY, f32::min);
                        let v = v_on;
                        if nearest > 0.006 {
                            problems.push(format!(
                                "seam ({cx},{cz})-{other:?}: vertex at {v} unmatched (nearest {nearest:.3})"
                            ));
                        }
                    }
                }
            }
        }
        assert!(
            problems.is_empty(),
            "seed {seed}: {} defects:\n{}",
            problems.len(),
            problems
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    /// The race circuit's corridor is watertight: no hole inside any chunk it
    /// runs through, and every neighbouring pair agrees on its seam.
    #[test]
    fn the_circuit_corridor_has_no_holes() {
        check(1000);
    }

    /// The same over more seeds; slow, run with `--ignored`.
    #[test]
    #[ignore]
    fn the_circuit_corridor_has_no_holes_on_many_seeds() {
        for seed in [1, 2, 3, 7, 42, 4] {
            check(seed);
        }
    }
}
