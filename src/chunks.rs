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
use crate::terrain::Terrain;
use crate::world::biomes;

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
    };

    /// [`Self::LOD1`] with its view distance and seam-hiding bias swapped
    /// for whatever the tuning panel's `far_view_radius`, `far_height_bias`
    /// and `far_height_bias_steep` sliders currently say, so those are
    /// actually live rather than baked in at compile time. Everything else
    /// (tile size, tessellation, the exclusion square against LOD0) stays
    /// fixed: those are geometry the rest of the far ring's invariants (see
    /// `the_far_rings_exclusion_never_exceeds_lod0s_guaranteed_minimum_reach`)
    /// are only checked against, not things a slider should be able to move.
    pub(crate) fn lod1_tuned(
        radius: i32,
        height_bias: f32,
        height_bias_steepness_scale: f32,
    ) -> ChunkSpec {
        ChunkSpec {
            radius,
            height_bias,
            height_bias_steepness_scale,
            ..Self::LOD1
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
    /// Rotates through [`geomorph_seam`]'s own candidate tile list a few at a
    /// time per call, the same reasoning `relight_queue` follows - only ever
    /// read and advanced by `geomorph_seam`, and meaningless (left at 0) for
    /// a cache nothing ever calls that against.
    geomorph_cursor: usize,
}

impl ChunkCache {
    pub fn new(seed: u64, sun: Vec3) -> Self {
        Self::with_spec(seed, sun, ChunkSpec::LOD0)
    }

    pub(crate) fn with_spec(seed: u64, sun: Vec3, spec: ChunkSpec) -> Self {
        Self {
            spec,
            chunks: HashMap::new(),
            seed,
            sun,
            relight_queue: Vec::new(),
            geomorph_cursor: 0,
        }
    }

    /// Swaps in a different spec at the same LOD level - a tuning-panel
    /// change to the far ring's radius or seam bias (see
    /// [`ChunkSpec::lod1_tuned`]) - clearing every cached tile so nothing
    /// built under the old spec's radius, exclusion square or height bias
    /// lingers. A no-op, cheap to call every frame, when nothing actually
    /// changed - the same treatment a seed change gets in [`Self::update`],
    /// just triggered by a slider instead of a new world.
    pub(crate) fn set_spec(&mut self, spec: ChunkSpec) {
        if spec.radius == self.spec.radius
            && spec.height_bias == self.spec.height_bias
            && spec.height_bias_steepness_scale == self.spec.height_bias_steepness_scale
        {
            return;
        }
        self.spec = spec;
        self.chunks.clear();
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

        let (cx, cz) = world_to_chunk(self.spec.tile_size, centre);
        let radius = self.spec.radius;

        if self.seed != terrain.seed {
            self.chunks.clear();
            self.relight_queue.clear();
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
        // A chunk that just fell out of range has nothing left to relight.
        let chunks = &self.chunks;
        self.relight_queue.retain(|id| chunks.contains_key(id));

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
                .insert(id, build_chunk(terrain, self.spec, id, sun));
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
    /// per vertex, and it only matters once a cache's own radius gets large
    /// enough that most of what it keeps loaded, at any one heading, sits
    /// behind the camera rather than in front of it - true of the far ring
    /// at its doubled `far_view_radius` default (625 tiles resident, a
    /// handful actually on screen at once), not of LOD0's much tighter
    /// radius, so only the far ring's draw call reaches for this.
    /// [`Self::meshes`] is still what everything else (including tests) uses.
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

/// Tessellates one chunk of the heightfield into a lit, indexed mesh, at the
/// tile size and tessellation `spec` describes.
fn build_chunk(terrain: &Terrain, spec: ChunkSpec, (cx, cz): ChunkId, sun: Vec3) -> Mesh {
    let origin_x = cx as f32 * spec.tile_size;
    let origin_z = cz as f32 * spec.tile_size;
    let cell = spec.tile_size / spec.cells as f32;
    let stride = spec.cells + 1;

    let sky = Lattice::build(spec, origin_x, origin_z, |x, z| terrain.sky_openness(x, z));
    let sun_lattice = Lattice::build(spec, origin_x, origin_z, |x, z| {
        terrain.sun_visibility(x, z, sun)
    });

    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            let x = origin_x + column as f32 * cell;
            let z = origin_z + row as f32 * cell;
            let height = terrain.height(x, z);
            let normal = terrain.normal(x, z);
            let lattice = 1.0 / spec.lightmap_step as f32;
            let sky_term = sky.sample(column as f32 * lattice, row as f32 * lattice);
            let sun_term = sun_lattice.sample(column as f32 * lattice, row as f32 * lattice);

            // Albedo only - the shader lights it. A faint chequer on an 8 m
            // grid gives the eye something to track at speed without reading as
            // a pattern when you are standing still.
            let grid = ((x / 8.0).floor() + (z / 8.0).floor()) as i32 & 1;
            let tint = if grid == 0 { 1.0 } else { 0.96 };
            let patch = terrain.patchiness(x, z);
            let albedo = terrain.surface_color(x, z, height, 1.0 - normal.y, patch) * tint;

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
                Color::new(albedo.x, albedo.y, albedo.z, 1.0),
            );
            vertex.normal = normal.extend(0.0);
            vertices.push(vertex);
        }
    }

    let mut indices = Vec::with_capacity(spec.cells * spec.cells * 6);
    for row in 0..spec.cells {
        for column in 0..spec.cells {
            let top_left = (row * stride + column) as u16;
            let top_right = top_left + 1;
            let bottom_left = top_left + stride as u16;
            let bottom_right = bottom_left + 1;
            indices.extend_from_slice(&[top_left, bottom_left, top_right]);
            indices.extend_from_slice(&[top_right, bottom_left, bottom_right]);
        }
    }

    if spec.skirt {
        add_skirt(&mut vertices, &mut indices, stride);
    }

    if spec.scenery {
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

/// How many candidate tiles [`geomorph_seam`] fully reprocesses per call.
///
/// Recomputing a whole tile costs one `Terrain::height` evaluation per
/// terrain vertex (`(CHUNK_CELLS + 1)^2`, ~1700 at today's tessellation) -
/// cheap for one tile, not for the ~40 tiles the near ring's outermost shell
/// can hold at once, which measured at a real double-digit millisecond hit
/// when every candidate was redone every frame. Budgeting a handful per
/// call, the same reasoning `ChunkCache::update`'s own `BUILDS_PER_FRAME`
/// and `RELIGHTS_PER_FRAME` already follow, spreads that cost thin enough
/// not to show up in `--render-bench` at all, at the price of the blend
/// lagging the true streaming centre by however many frames the full
/// candidate set takes to cycle through - a handful, imperceptible against
/// how slowly the candidate set itself actually changes while driving.
const GEOMORPH_TILES_PER_FRAME: usize = 4;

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
/// Only [`GEOMORPH_TILES_PER_FRAME`] candidate tiles are actually
/// reprocessed per call, cycling through the full candidate list via
/// `near`'s own [`ChunkCache::geomorph_cursor`] - see that constant's doc
/// comment for why. A tile that is reprocessed is done so from scratch (the
/// true fine height outside the band, a blend inside it, unconditionally),
/// so a vertex that has drifted back out of the band since it was last
/// touched is restored automatically rather than staying stuck mid-blend,
/// the next time its tile comes up in the rotation.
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
    let stride = near.spec.cells + 1;
    let terrain_vertex_count = stride * stride;

    // Chebyshev distance from `centre` to a world point - the same square,
    // per-axis-max metric `ChunkSpec::excludes_within` already uses for the
    // near/far exclusion boundary itself, so the blend reaches 1.0 right at
    // the same edge that boundary is defined against.
    let chebyshev = |x: f32, z: f32| (x - centre.x).abs().max((z - centre.z).abs());

    // Tile-level pre-filter, cheap (four corners, no vertex touched): which
    // resident tiles have any footprint at all inside the band. Sorted
    // nearest-first purely so a tile that just entered candidacy this frame
    // is more likely to be picked up soon rather than waiting a full cycle.
    let mut candidates: Vec<ChunkId> = near
        .chunks
        .keys()
        .copied()
        .filter(|&(tx, tz)| {
            let min_x = tx as f32 * near.spec.tile_size;
            let min_z = tz as f32 * near.spec.tile_size;
            let max_x = min_x + near.spec.tile_size;
            let max_z = min_z + near.spec.tile_size;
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
            // Excluded only if every vertex in the tile is either
            // comfortably inside the band's start (pure fine height, never
            // touched to begin with) or already past the near ring's own
            // edge (about to be dropped by streaming, not worth touching).
            farthest >= band_start && closest <= half_extent
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    candidates.sort_by_key(|&(tx, tz)| {
        let cx = (tx as f32 + 0.5) * near.spec.tile_size;
        let cz = (tz as f32 + 0.5) * near.spec.tile_size;
        chebyshev(cx, cz) as i64
    });

    let take = GEOMORPH_TILES_PER_FRAME.min(candidates.len());
    for offset in 0..take {
        let id = candidates[(near.geomorph_cursor + offset) % candidates.len()];
        let mesh = near
            .chunks
            .get_mut(&id)
            .expect("candidate came from near.chunks");
        for vertex in mesh.vertices[..terrain_vertex_count].iter_mut() {
            let x = vertex.position.x;
            let z = vertex.position.z;
            let dist = chebyshev(x, z);
            let fine_y = terrain.height(x, z);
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
    near.geomorph_cursor = (near.geomorph_cursor + take) % candidates.len();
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
        lobes: 3,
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
            let spread = radius * 6.0 + length * 0.35;
            let offset = Vec3::new(
                rng.range(-0.5, 0.5) * spread,
                rng.range(0.0, 0.6) * spread,
                rng.range(-0.5, 0.5) * spread,
            );
            let lobe_size = spread * rng.range(0.55, 0.85);
            let spin = Quat::from_rotation_y(rng.range(0.0, std::f32::consts::TAU));
            builder.box_at(
                tip + offset,
                spin,
                Vec3::ZERO,
                Vec3::splat(lobe_size * 0.5),
                species.canopy_color * (0.9 + lobe as f32 * 0.06),
                1.0,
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

/// Scatters boulders, shrubs and trees over one chunk.
///
/// Scenery has no collision - it is small enough to drive through without
/// noticing - and exists purely to give the eye something to measure speed
/// against on otherwise featureless grass.
fn scenery(terrain: &Terrain, spec: ChunkSpec, (cx, cz): ChunkId) -> MeshBuilder {
    /// Attempts per chunk. Many are rejected for being wet or on a cliff, so
    /// the number that survive varies with the ground, which is the point.
    const ATTEMPTS: usize = 15;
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
        let height = terrain.height(x, z);
        let steepness = terrain.steepness(x, z);
        if height < WATER_LEVEL + 1.0 || steepness > MAX_STEEPNESS {
            continue;
        }

        let base = Vec3::new(x, height, z);
        let spin = Quat::from_rotation_y(rng.range(0.0, std::f32::consts::TAU));
        let roll = Quat::from_rotation_x(rng.range(-0.25, 0.25));

        // Rock on steep or high ground, greenery on the flat and low.
        let rocky = steepness > 0.22 || rng.next_f32() < 0.30;
        if rocky {
            // Boulder: three overlapping tilted blocks, so it does not read as
            // a crate the way a single box does.
            let size = rng.range(0.8, 2.1);
            let grey = rng.range(0.34, 0.48);
            let stone = Vec3::new(grey, grey * 0.98, grey * 0.93);
            for i in 0..3 {
                let scale = 1.0 - i as f32 * 0.24;
                builder.box_at(
                    base + Vec3::Y * size * (0.35 + i as f32 * 0.28),
                    spin * Quat::from_rotation_y(i as f32 * 0.8) * roll,
                    Vec3::ZERO,
                    Vec3::splat(size * 0.5 * scale),
                    stone * (0.9 + i as f32 * 0.08),
                    1.0,
                );
            }
        } else if let Some(species) = TREE_SPECIES[dominant_archetype(terrain, x, z)]
            .as_ref()
            .filter(|_| rng.next_f32() < TREE_CHANCE)
        {
            tree(&mut builder, &mut rng, base, species);
        } else {
            // Shrub: three offset lobes, which reads as foliage where a single
            // block reads as a crate.
            let size = rng.range(0.6, 1.5);
            let green = rng.range(0.20, 0.32);
            let leaf = Vec3::new(green * 0.55, green, green * 0.38);
            for lobe in 0..3 {
                let offset = Vec3::new(
                    rng.range(-0.5, 0.5) * size,
                    size * (0.35 + lobe as f32 * 0.22),
                    rng.range(-0.5, 0.5) * size,
                );
                let lobe_size = size * (0.75 - lobe as f32 * 0.16);
                builder.box_at(
                    base + offset,
                    spin * Quat::from_rotation_y(lobe as f32 * 1.1) * roll,
                    Vec3::ZERO,
                    Vec3::new(lobe_size * 0.6, lobe_size * 0.42, lobe_size * 0.6),
                    leaf * (1.0 + lobe as f32 * 0.18),
                    1.0,
                );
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
        let mut cache = ChunkCache::new(terrain.seed, sun);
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

        let mut cache = ChunkCache::new(terrain.seed, dawn);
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

    /// Runs [`geomorph_seam`] enough times for its own per-frame budget
    /// (`GEOMORPH_TILES_PER_FRAME`) to have cycled through every candidate
    /// tile at least once - more than enough calls that a test relying on
    /// the whole candidate set being settled is not flaky about it.
    fn settle_geomorph(near: &mut ChunkCache, far: &ChunkCache, terrain: &Terrain, centre: Vec3) {
        for _ in 0..64 {
            geomorph_seam(near, far, terrain, centre);
        }
    }

    /// A near-ring vertex well inside the geomorph band's start must end up
    /// at its exact fine height, untouched by the far ring at all - the
    /// blend only exists right at the seam, not in the interior LOD0 is
    /// solely responsible for.
    #[test]
    fn a_vertex_deep_inside_lod0_keeps_its_pure_fine_height() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        let mut near = ChunkCache::new(terrain.seed, sun);
        near.prime(&terrain, Vec3::ZERO, sun);
        let far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);

        settle_geomorph(&mut near, &far, &terrain, Vec3::ZERO);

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

        let mut near = ChunkCache::new(terrain.seed, sun);
        near.prime(&terrain, Vec3::ZERO, sun);
        let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
        far.prime(&terrain, Vec3::ZERO, sun);

        settle_geomorph(&mut near, &far, &terrain, Vec3::ZERO);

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
        let mut near = ChunkCache::new(terrain.seed, sun);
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

        settle_geomorph(&mut near, &far, &terrain, Vec3::ZERO);

        for (id, mesh) in &near.chunks {
            let expected = &before[id];
            let actual: Vec<Vec3> = mesh.vertices[stride * stride..]
                .iter()
                .map(|v| v.position)
                .collect();
            assert_eq!(&actual, expected, "chunk {id:?}'s scenery moved");
        }
    }

    /// The whole reason [`GEOMORPH_TILES_PER_FRAME`] exists: without it,
    /// every candidate tile is fully reprocessed on every single call, which
    /// measured as a double-digit-millisecond hit with the near ring's
    /// outermost shell fully resident (see that constant's doc comment).
    /// This does not re-measure wall-clock time (too flaky for a unit test);
    /// it pins down the cheaper, deterministic half of the same claim: one
    /// call touches only a bounded slice of the candidate set, not all of
    /// it.
    #[test]
    fn geomorph_seam_only_touches_a_bounded_slice_of_candidates_per_call() {
        let terrain = Terrain::new(7);
        let sun = sun_direction(34.0, 60.0);
        let mut near = ChunkCache::new(terrain.seed, sun);
        near.prime(&terrain, Vec3::ZERO, sun);
        let mut far = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD1);
        far.prime(&terrain, Vec3::ZERO, sun);

        let stride = ChunkSpec::LOD0.cells + 1;
        let snapshot = |near: &ChunkCache| -> HashMap<ChunkId, Vec<f32>> {
            near.chunks
                .iter()
                .map(|(&id, mesh)| {
                    (
                        id,
                        mesh.vertices[..stride * stride]
                            .iter()
                            .map(|v| v.position.y)
                            .collect(),
                    )
                })
                .collect()
        };

        // Fully settle first, so every candidate's height already reflects
        // `centre = ZERO` exactly - recomputing the *same* geometry against
        // the *same* centre would reproduce bit-identical floats even for a
        // tile that genuinely got reprocessed, which would make "did this
        // tile's vertices change" vacuously true for nothing. Nudging
        // `centre` before the one call under test makes a reprocessed
        // tile's recomputed height actually differ from its stale one.
        settle_geomorph(&mut near, &far, &terrain, Vec3::ZERO);
        let before = snapshot(&near);
        let nudged_centre = Vec3::new(40.0, 0.0, 40.0);
        geomorph_seam(&mut near, &far, &terrain, nudged_centre);
        let after = snapshot(&near);

        let changed = before.keys().filter(|id| before[*id] != after[*id]).count();
        assert!(
            changed <= GEOMORPH_TILES_PER_FRAME,
            "one call changed {changed} tiles, past its own {GEOMORPH_TILES_PER_FRAME}-tile budget"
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

    #[test]
    fn build_chunk_bakes_lighting_into_its_scenery_not_just_its_terrain_grid() {
        // build_chunk must actually call the baking step above on the scenery
        // it appends, rather than leaving it at the MeshBuilder default -
        // this pins that wiring down, since a chunk that forgot to call
        // bake_static_lighting would still compile and look identical to a
        // reviewer skimming build_chunk's terrain-grid loop.
        let terrain = Terrain::new(7);
        let sun = sun_direction(20.0, 55.0);
        let stride = CHUNK_CELLS + 1;

        let mut found_prop = false;
        for radius in 0..8 {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let mesh = build_chunk(&terrain, ChunkSpec::LOD0, (dx, dz), sun);
                    for vertex in mesh.vertices.iter().skip(stride * stride) {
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
                    let candidate = build_chunk(&terrain, ChunkSpec::LOD0, (dx, dz), dawn);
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

    /// The far ring's exclusion square must never be wider than LOD0's own
    /// guaranteed minimum reach from the streaming centre - see
    /// `ChunkSpec::LOD1`'s `inner_exclude` value and the reasoning in its
    /// doc comment. If this ever regresses (someone widens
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
}
