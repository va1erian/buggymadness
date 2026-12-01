//! [`ChunkSpec`]: per-LOD tile size, tessellation, streaming radius and seam bias.

use super::*;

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
    ///
    /// The world shader has since learnt to cut the two rings to fit each
    /// other, so they no longer overlap wherever both are resident (see
    /// `Renderer::draw_retained_ground`). The bias is what is left for the
    /// moment a near tile has not arrived and the cut has drawn back - and
    /// for a machine without the retained pipeline, which draws both whole.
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
    /// How far from the streaming centre, in world metres, a tile still
    /// carries its trees after the rest of its scenery has stopped - on the
    /// near ring in full, on the far ring as stand-ins of a few triangles
    /// (see `impostors`). The same on both rings, so that a forest runs
    /// through the line between them. `0.0` for none: trees then stop with
    /// the rest, at [`Self::scenery_radius`].
    pub tree_radius: f32,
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
        tree_radius: 0.0,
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
        // A coarser lattice than LOD0's - 64 m against 6.4 m - since shadows
        // and sky occlusion at this distance are read as a silhouette. It
        // was 128 m, which lost a ridge's shadow altogether as the near ring
        // morphed into this one; halving it again costs four times the
        // marches for little more.
        lightmap_step: 4,
        scenery: false,
        radius: FAR_RADIUS,
        inner_exclude: (CHUNK_RADIUS - 1) as f32 * CHUNK_SIZE,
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
        // Small: the two rings are no longer drawn over each other (the
        // world shader cuts each to fit the other - see
        // `Renderer::draw_retained_ground`), so the bias only has to keep
        // the far ring under the near one where a near tile is still on its
        // way and the cut has drawn back. It used to carry the whole seam,
        // at 2 m and 26 m per unit of steepness, which the near ring then
        // had to sink by as it morphed into the far one.
        height_bias: 0.5,
        // On steep ground the coarse lattice strays furthest from the true
        // surface (over 20 m at worst on a massif's cliffs), so the bias
        // still grows there - enough for an ordinary hillside, not for the
        // worst case, which the cut-out covers now.
        height_bias_steepness_scale: 8.0,
        scenery_radius: 0.0,
        tree_radius: 0.0,
        corridor_tessellation: false,
    };

    /// [`Self::LOD1`] with its view distance, seam-hiding bias and exclusion
    /// boundary swapped for whatever the tuning panel's `far_view_radius`,
    /// `far_height_bias`, `far_height_bias_steep` and (via `near_reach`)
    /// `near_view_radius` sliders currently say, so those are actually live
    /// rather than baked in at compile time.
    ///
    /// `near_reach` is the near ring's own *current* world-metre reach
    /// (`near_view_radius` tiles x `CHUNK_SIZE`, live - not the compile-time
    /// `CHUNK_RADIUS`), and `inner_exclude` is set from it directly, so the
    /// two can never drift apart into a gap however either radius is tuned.
    /// It sits one near tile *inside* that reach: the near ring is drawn no
    /// further than its reach (see `Renderer::draw_retained_ground`), so a
    /// far tile has to be on its way before the ground it covers comes out
    /// from under the near ring, not as it does - see
    /// `a_far_tile_is_wanted_before_the_near_ring_stops_covering_it`.
    /// Tessellation, tile size and `inner_exclude_drop_margin` stay fixed:
    /// those are geometry the rest of the far ring's invariants are checked
    /// against, not things a slider should be able to move.
    pub(crate) fn lod1_tuned(
        radius: i32,
        height_bias: f32,
        height_bias_steepness_scale: f32,
        near_reach: f32,
    ) -> ChunkSpec {
        // Never under the drop margin, which would leave nothing between
        // building a tile and dropping it; a square that small holds no far
        // tile anyway.
        let inner_exclude = (near_reach - Self::LOD0.tile_size)
            .max(Self::LOD1.inner_exclude_drop_margin)
            .min(near_reach);
        ChunkSpec {
            radius,
            height_bias,
            height_bias_steepness_scale,
            inner_exclude,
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
    ///
    /// Scenery is kept inside the ring's reach whatever the slider says: a
    /// prop has shrunk away by then (see `seams::scenery_fade`), so a tile
    /// in a corner of the ring's square, further out than its side, would
    /// carry trees nobody can see.
    pub(crate) fn lod0_tuned(radius: i32, scenery_radius: f32) -> ChunkSpec {
        let reach = radius as f32 * Self::LOD0.tile_size;
        ChunkSpec {
            radius,
            scenery_radius: scenery_radius.min(reach + Self::LOD0.tile_size * 0.65),
            ..Self::LOD0
        }
    }

    /// This spec carrying trees out to `tree_radius` metres - see
    /// [`Self::tree_radius`].
    pub(crate) fn with_trees(self, tree_radius: f32) -> ChunkSpec {
        ChunkSpec {
            tree_radius,
            ..self
        }
    }

    /// Whether the tile `id` sits entirely within a square of half-extent
    /// `threshold` world metres around `centre` - the shared test behind
    /// both the build and drop sides of [`Self::inner_exclude`]'s hysteresis
    /// band; see [`ChunkCache::update`] for which threshold each side uses.
    pub(super) fn excludes_within(&self, centre: Vec3, (tx, tz): ChunkId, threshold: f32) -> bool {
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
    pub(super) fn excludes(&self, centre: Vec3, id: ChunkId) -> bool {
        self.excludes_within(centre, id, self.inner_exclude)
    }

    /// Whether a *currently built* tile `id` has retreated deep enough
    /// inside the exclusion square to actually drop - the narrower, harder-
    /// to-satisfy threshold of the two: "fully inside a smaller square" is a
    /// strictly stronger claim than "fully inside `inner_exclude`", so a
    /// tile that just started satisfying [`Self::excludes`] does not
    /// immediately satisfy this too. That gap between the two thresholds is
    /// the dead zone - see [`Self::inner_exclude_drop_margin`].
    pub(super) fn excludes_for_drop(&self, centre: Vec3, id: ChunkId) -> bool {
        let threshold = (self.inner_exclude - self.inner_exclude_drop_margin).max(0.0);
        self.excludes_within(centre, id, threshold)
    }
}
