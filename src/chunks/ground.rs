//! [`Ground`]: one tile's ground vertices - height, albedo, normal and baked light.

use super::*;
use crate::world::settlements::Painter;

/// Everything a ground vertex of one `spec` tile is made from: the terrain,
/// the tile's baked lighting lattices and the outskirts' paint reaching into
/// it. [`build_chunk`] makes every grid, road and ribbon vertex through one of
/// these; [`FarPatch`] makes the far ring's vertices under a near tile
/// through another, so the two can never drift apart.
pub(super) struct Ground<'a> {
    terrain: &'a Terrain,
    spec: ChunkSpec,
    origin_x: f32,
    origin_z: f32,
    /// Metres between grid vertices.
    cell: f32,
    /// Lattice points per grid cell.
    lattice: f32,
    sky: Lattice,
    sun: Lattice,
    /// The outskirts' fields, lawns and car parks reaching into this tile.
    painter: Painter<'a>,
}

impl<'a> Ground<'a> {
    /// The ground of the whole tile `id`.
    pub(super) fn new(terrain: &'a Terrain, spec: ChunkSpec, id: ChunkId, sun: Vec3) -> Self {
        Self::window(terrain, spec, id, sun, (0, 0), spec.cells)
    }

    /// The ground of the square part of tile `id` spanning `cells` grid
    /// cells from grid vertex `first`: the same vertices [`Self::new`] gives
    /// there, without marching the lighting of the rest of the tile.
    pub(super) fn window(
        terrain: &'a Terrain,
        spec: ChunkSpec,
        (cx, cz): ChunkId,
        sun: Vec3,
        first: (usize, usize),
        cells: usize,
    ) -> Self {
        let origin_x = cx as f32 * spec.tile_size;
        let origin_z = cz as f32 * spec.tile_size;
        let cell = spec.tile_size / spec.cells as f32;
        let step = spec.lightmap_step;
        // The lattice points round those grid vertices, on both axes.
        let lattice_first = (first.0 / step, first.1 / step);
        let last = |from: usize| (from + cells).div_ceil(step);
        let stride = (last(first.0) - lattice_first.0).max(last(first.1) - lattice_first.1) + 1;
        let sky = Lattice::window(spec, origin_x, origin_z, lattice_first, stride, |x, z| {
            terrain.sky_openness(x, z)
        });
        let sun_lattice =
            Lattice::window(spec, origin_x, origin_z, lattice_first, stride, |x, z| {
                terrain.sun_visibility(x, z, sun)
            });
        let min = Vec2::new(origin_x, origin_z) + Vec2::new(first.0 as f32, first.1 as f32) * cell;
        let painter = terrain.painter(min, min + Vec2::splat(cells as f32 * cell), cell);
        Self {
            terrain,
            spec,
            origin_x,
            origin_z,
            cell,
            lattice: 1.0 / step as f32,
            sky,
            sun: sun_lattice,
            painter,
        }
    }

    /// The tile's baked sky openness and sun visibility at `(x, z)`.
    pub(super) fn baked_at(&self, x: f32, z: f32) -> Vec2 {
        let column = (x - self.origin_x) / self.cell * self.lattice;
        let row = (z - self.origin_z) / self.cell * self.lattice;
        Vec2::new(self.sky.sample(column, row), self.sun.sample(column, row))
    }

    /// The vertex of grid point `(column, row)`. The far ring draws no
    /// ribbon, so no cover either: its grid takes the natural ground over a
    /// tunnel and under a bridge, rather than the stamped road (an open
    /// cutting, a solid dam) from afar.
    pub(super) fn grid_vertex(&self, column: usize, row: usize) -> Vertex {
        let (x, z) = (
            self.origin_x + column as f32 * self.cell,
            self.origin_z + row as f32 * self.cell,
        );
        let far = !self.spec.corridor_tessellation;
        if far
            && self
                .terrain
                .structures()
                .footprint(Vec2::new(x, z))
                .is_some()
        {
            self.natural_at(column as f32, row as f32)
        } else {
            self.vertex_at(column as f32, row as f32, None)
        }
    }

    /// Builds one vertex at a fractional `(column, row)` grid position - `f32`
    /// rather than `usize` so [`subdivide_corridor_cell`] can also call this
    /// at a cell's interior centroid points, which fall between grid lines.
    /// `Lattice::sample` already interpolates continuously, so a fractional
    /// lattice coordinate is exactly as valid an input as an integer one.
    ///
    /// `forced_road` lets a caller that already knows a point sits inside a
    /// stamped corridor (a subdivided cell's own interior points - see
    /// `subdivide_corridor_cell`) skip this function's own `overlay.get`
    /// lookup and supply the `(surface, weight)` it already resolved for the
    /// whole cell, rather than re-querying the overlay at this exact
    /// sub-metre position. That distinction matters here specifically
    /// because it does *not* for the ordinary grid loop below (`None`
    /// throughout): the fine overlay is itself a sparse ~0.5 m grid (see
    /// `world::overlay::Overlay::key`'s rounding), stamped along the road's
    /// own local direction rather than aligned to world axes, so its
    /// footprint in world space is a slightly irregular tiling rather than a
    /// perfectly filled band. A query 1.6 m from its neighbour (the ordinary
    /// grid's own spacing) is in little danger of straddling one of that
    /// tiling's rare gaps, but several independent queries packed into the
    /// same sub-2 m cell (subdivision's own point) can - and did: an earlier
    /// version queried every subdivided vertex independently and produced
    /// exactly this, a handful of vertices per corridor cell silently missing
    /// the stamp and falling back to natural ground colour *and* the natural
    /// ground's own un-smoothed normal, scattered among their neighbours that
    /// did not miss - confirmed by screenshot (`--road-shot`) as the same
    /// field of glinting facets `road_smoothed_normal` alone did not fix,
    /// because the normal was never actually the only thing disagreeing
    /// between adjacent vertices. Every point strictly inside a cell already
    /// classified as a corridor cell is unambiguously part of that road
    /// regardless of exactly where the 0.5 m overlay grid happens to have a
    /// stamp, so it should never re-litigate that classification vertex by
    /// vertex.
    pub(super) fn vertex_at(
        &self,
        column: f32,
        row: f32,
        forced_road: Option<(u8, f32)>,
    ) -> Vertex {
        let x = self.origin_x + column * self.cell;
        let z = self.origin_z + row * self.cell;
        // A cave's floor is stamped under the hill, and drawn by `civil`:
        // the terrain draws the hill over it.
        if self.terrain.structures().cave_floor(Vec2::new(x, z)) {
            return self.natural_at(column, row);
        }
        let height = self.terrain.height(x, z);
        let normal = self.terrain.normal(x, z);
        let sky_term = self.sky.sample(column * self.lattice, row * self.lattice);
        let sun_term = self.sun.sample(column * self.lattice, row * self.lattice);

        // Albedo only - the shader lights it. A faint chequer on an 8 m
        // grid gives the eye something to track at speed without reading as
        // a pattern when you are standing still.
        let grid = ((x / 8.0).floor() + (z / 8.0).floor()) as i32 & 1;
        let tint = if grid == 0 { 1.0 } else { 0.96 };
        let patch = self.terrain.patchiness(x, z);
        let mut albedo = self
            .terrain
            .surface_color(x, z, height, 1.0 - normal.y, patch)
            * tint;
        // Nothing is painted under water: a lot's claim only samples the
        // ground every few metres, and may straddle a pond.
        if !self.painter.is_empty() && height >= WATER_LEVEL {
            albedo = self.painter.paint(Vec2::new(x, z), albedo);
        }
        // Off the road the material code carries how sandy the ground is
        // (the dune archetype's weight), for the shader's wind ripples: see
        // `road_geometry::ground_material`.
        let sand = self
            .terrain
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
        // the one `self.terrain.height` above already did internally, but
        // it's an O(log n) BTreeMap lookup against, at most, a few
        // hundred thousand stamped cells - not the per-vertex cost this
        // loop actually has to watch (see `Lattice`'s own budget notes
        // for what *does* matter here).
        // Bilinearly sampled (`Overlay::sample`), not `Overlay::get`'s
        // snap-to-nearest-self.cell lookup - see `road_smoothed_normal`'s own
        // doc comment (the "dark jagged shard" investigation, #75) for why
        // reading a continuous weight here matters, not just for height.
        let road = forced_road.or_else(|| {
            let sample = self.terrain.field().overlay().sample(x, z);
            (sample.weight > 0.0).then_some((sample.surface, sample.weight))
        });
        // A ring that scatters no trees wears their colour instead.
        if !self.spec.scenery && road.is_none() {
            let at = Vec2::new(x, z);
            if let Some((tint, cover)) = canopy(self.terrain, x, z, height, 1.0 - normal.y)
                .filter(|_| !self.terrain.in_built_up(at, 3.0) && !self.terrain.on_farmland(at))
            {
                albedo = albedo.lerp(tint, cover);
            }
        }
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
            let smoothed = road_smoothed_normal(self.terrain, x, z);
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
        let bias = self.spec.height_bias + self.spec.height_bias_steepness_scale * steepness;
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
    }

    /// The ground drawn under a stamp - a tunnel's hill, the valley floor
    /// under a bridge, the lower road under an overpass
    /// (`ribbon::Kind::Cover`): [`Self::vertex_at`] for open ground, reading
    /// [`Terrain::cover_height`] rather than the stamped height.
    pub(super) fn natural_at(&self, column: f32, row: f32) -> Vertex {
        let x = self.origin_x + column * self.cell;
        let z = self.origin_z + row * self.cell;
        let height = self.terrain.cover_height(x, z);
        let normal = self.terrain.cover_normal(x, z);
        let grid = ((x / 8.0).floor() + (z / 8.0).floor()) as i32 & 1;
        let tint = if grid == 0 { 1.0 } else { 0.96 };
        let patch = self.terrain.patchiness(x, z);
        let albedo = self
            .terrain
            .surface_color(x, z, height, 1.0 - normal.y, patch)
            * tint;
        let sand = self
            .terrain
            .field()
            .biome()
            .sample_archetype_weight(biomes::DUNE as u8, x, z)
            .unwrap_or(0.0);
        let steepness = 1.0 - normal.y.clamp(0.0, 1.0);
        let bias = self.spec.height_bias + self.spec.height_bias_steepness_scale * steepness;
        let mut vertex = Vertex::new(
            x,
            height - bias,
            z,
            self.sky.sample(column * self.lattice, row * self.lattice),
            self.sun.sample(column * self.lattice, row * self.lattice),
            Color::new(
                albedo.x,
                albedo.y,
                albedo.z,
                road_geometry::ground_material(sand),
            ),
        );
        vertex.normal = normal.extend(0.0);
        vertex
    }
}
