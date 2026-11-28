//! Baked sky/sun lighting: the coarse [`Lattice`], static scenery baking and relighting.

use super::*;

/// Spacing of the baked lightmap lattice, in terrain cells.
///
/// Terrain shadows and sky occlusion vary over tens of metres, so they are
/// marched on a coarse grid and interpolated across the vertices in between.
/// Evaluating them per vertex would be dozens of times the work for no visible
/// difference. The lattice is aligned to world coordinates, so neighbouring
/// chunks share their edge samples and the result is seamless.
pub(super) const LIGHTMAP_STEP: usize = 4;

/// One baked scalar term over a chunk's coarse lattice, bilinearly resampled
/// per vertex.
///
/// Sky openness and sun visibility are both this shape; only what fills them
/// differs, and - since sky openness is a property of the terrain's shape
/// alone while sun visibility depends on where the sun is - only the latter
/// ever needs rebuilding after the chunk itself exists. Keeping them as two
/// separate lattices rather than one is what makes [`relight_chunk`] cheap: it
/// rebuilds only the one that can have changed.
pub(super) struct Lattice {
    samples: Vec<f32>,
    stride: usize,
}

impl Lattice {
    /// Builds a lattice covering one `spec`-sized tile at `(origin_x,
    /// origin_z)` by evaluating `sample` at each lattice point's world
    /// position.
    pub(super) fn build(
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
    pub(super) fn sample(&self, u: f32, v: f32) -> f32 {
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
pub(super) fn bake_static_lighting(builder: &mut MeshBuilder, terrain: &Terrain, sun: Vec3) {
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
pub(super) fn relight_chunk(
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
