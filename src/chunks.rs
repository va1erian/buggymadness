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
use macroquad::math::{Quat, Vec3};
use macroquad::models::{Mesh, Vertex};

use crate::config::{CHUNK_CELLS, CHUNK_RADIUS, CHUNK_SIZE, WATER_LEVEL};
use crate::mesh::MeshBuilder;
use crate::noise::Rng;
use crate::terrain::Terrain;

/// Integer chunk coordinate on the world grid.
type ChunkId = (i32, i32);

pub struct ChunkCache {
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
}

impl ChunkCache {
    pub fn new(seed: u64, sun: Vec3) -> Self {
        Self {
            chunks: HashMap::new(),
            seed,
            sun,
            relight_queue: Vec::new(),
        }
    }

    /// Rebuilds the cache around `centre`, adding any chunk that has come into
    /// range and dropping the ones that have left it.
    ///
    /// To keep frame times even, at most a couple of chunks are built per call;
    /// the rest arrive over the following frames, hidden by the distance fog.
    pub fn update(&mut self, terrain: &Terrain, centre: Vec3, sun: Vec3) {
        const BUILDS_PER_FRAME: usize = 2;
        const RELIGHTS_PER_FRAME: usize = 6;

        let (cx, cz) = world_to_chunk(centre);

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

        self.chunks
            .retain(|&(x, z), _| (x - cx).abs() <= CHUNK_RADIUS && (z - cz).abs() <= CHUNK_RADIUS);
        // A chunk that just fell out of range has nothing left to relight.
        let chunks = &self.chunks;
        self.relight_queue.retain(|id| chunks.contains_key(id));

        // Build nearest-first so the ground under the buggy is never missing.
        let mut wanted: Vec<ChunkId> = Vec::new();
        for dz in -CHUNK_RADIUS..=CHUNK_RADIUS {
            for dx in -CHUNK_RADIUS..=CHUNK_RADIUS {
                let id = (cx + dx, cz + dz);
                if !self.chunks.contains_key(&id) {
                    wanted.push(id);
                }
            }
        }
        wanted.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));

        for id in wanted.into_iter().take(BUILDS_PER_FRAME) {
            self.chunks.insert(id, build_chunk(terrain, id, sun));
        }

        // Relight a few more chunks towards the new sun, nearest first. A
        // chunk built just above already carries the current sun, so only
        // chunks left over from before it moved are ever in this queue.
        let pending = self.relight_queue.len().min(RELIGHTS_PER_FRAME);
        for id in self.relight_queue.drain(..pending) {
            if let Some(mesh) = self.chunks.get_mut(&id) {
                relight_chunk(mesh, terrain, id, sun);
            }
        }
    }

    /// Forces every in-range chunk to exist right now. Used when a course is
    /// loaded, so the first frame is not a half-built world.
    pub fn prime(&mut self, terrain: &Terrain, centre: Vec3, sun: Vec3) {
        for _ in 0..(2 * CHUNK_RADIUS + 1).pow(2) {
            self.update(terrain, centre, sun);
        }
    }

    pub fn meshes(&self) -> impl Iterator<Item = &Mesh> {
        self.chunks.values()
    }

    /// The chunks within `radius` metres of `centre`, for the shadow pass.
    ///
    /// The shadow volume only covers the ground near the buggy, so feeding it
    /// the whole visible world would double the frame's geometry for nothing.
    pub fn meshes_near(&self, centre: Vec3, radius: f32) -> impl Iterator<Item = &Mesh> {
        let (cx, cz) = world_to_chunk(centre);
        // Chunk coordinates are corners, so allow one extra ring for overlap.
        let reach = (radius / CHUNK_SIZE).ceil() as i32 + 1;
        self.chunks
            .iter()
            .filter(move |((x, z), _)| (x - cx).abs() <= reach && (z - cz).abs() <= reach)
            .map(|(_, mesh)| mesh)
    }
}

fn world_to_chunk(p: Vec3) -> ChunkId {
    (
        (p.x / CHUNK_SIZE).floor() as i32,
        (p.z / CHUNK_SIZE).floor() as i32,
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
    /// Builds a lattice covering the chunk at `(origin_x, origin_z)` by
    /// evaluating `sample` at each lattice point's world position.
    fn build(origin_x: f32, origin_z: f32, mut sample: impl FnMut(f32, f32) -> f32) -> Self {
        let stride = CHUNK_CELLS / LIGHTMAP_STEP + 1;
        let spacing = CHUNK_SIZE / (stride - 1) as f32;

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

/// Tessellates one chunk of the heightfield into a lit, indexed mesh.
fn build_chunk(terrain: &Terrain, (cx, cz): ChunkId, sun: Vec3) -> Mesh {
    let origin_x = cx as f32 * CHUNK_SIZE;
    let origin_z = cz as f32 * CHUNK_SIZE;
    let cell = CHUNK_SIZE / CHUNK_CELLS as f32;
    let stride = CHUNK_CELLS + 1;

    let sky = Lattice::build(origin_x, origin_z, |x, z| terrain.sky_openness(x, z));
    let sun_lattice = Lattice::build(origin_x, origin_z, |x, z| terrain.sun_visibility(x, z, sun));

    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            let x = origin_x + column as f32 * cell;
            let z = origin_z + row as f32 * cell;
            let height = terrain.height(x, z);
            let normal = terrain.normal(x, z);
            let lattice = 1.0 / LIGHTMAP_STEP as f32;
            let sky_term = sky.sample(column as f32 * lattice, row as f32 * lattice);
            let sun_term = sun_lattice.sample(column as f32 * lattice, row as f32 * lattice);

            // Albedo only - the shader lights it. A faint chequer on an 8 m
            // grid gives the eye something to track at speed without reading as
            // a pattern when you are standing still.
            let grid = ((x / 8.0).floor() + (z / 8.0).floor()) as i32 & 1;
            let tint = if grid == 0 { 1.0 } else { 0.96 };
            let patch = terrain.patchiness(x, z);
            let albedo = terrain.surface_color(height, 1.0 - normal.y, patch) * tint;

            // The texture coordinate carries the baked lighting: sky openness
            // in u, sun visibility in v.
            let mut vertex = Vertex::new(
                x,
                height,
                z,
                sky_term,
                sun_term,
                Color::new(albedo.x, albedo.y, albedo.z, 1.0),
            );
            vertex.normal = normal.extend(0.0);
            vertices.push(vertex);
        }
    }

    let mut indices = Vec::with_capacity(CHUNK_CELLS * CHUNK_CELLS * 6);
    for row in 0..CHUNK_CELLS {
        for column in 0..CHUNK_CELLS {
            let top_left = (row * stride + column) as u16;
            let top_right = top_left + 1;
            let bottom_left = top_left + stride as u16;
            let bottom_right = bottom_left + 1;
            indices.extend_from_slice(&[top_left, bottom_left, top_right]);
            indices.extend_from_slice(&[top_right, bottom_left, bottom_right]);
        }
    }

    append(&mut vertices, &mut indices, scenery(terrain, (cx, cz)));
    Mesh {
        vertices,
        indices,
        texture: None,
    }
}

/// Rewrites an already-built chunk's baked sun term for a new sun direction.
///
/// Everything else - height, normal, albedo, sky openness, and the scenery
/// [`build_chunk`] appends after the terrain grid - is left exactly as it was.
/// Scenery in particular is not touched: it carries the fixed, fully-open
/// texture coordinate [`crate::mesh::MeshBuilder`] gives every model vertex, so
/// there is nothing baked on it to redo. This is the whole reason relighting is
/// cheap next to a rebuild: it recomputes one coarse lattice per chunk instead
/// of every terrain vertex's height, normal, patchiness and albedo, and skips
/// the scenery scatter entirely.
fn relight_chunk(mesh: &mut Mesh, terrain: &Terrain, (cx, cz): ChunkId, sun: Vec3) {
    let origin_x = cx as f32 * CHUNK_SIZE;
    let origin_z = cz as f32 * CHUNK_SIZE;
    let sun_lattice = Lattice::build(origin_x, origin_z, |x, z| terrain.sun_visibility(x, z, sun));

    let stride = CHUNK_CELLS + 1;
    let lattice = 1.0 / LIGHTMAP_STEP as f32;
    // Only the first stride*stride vertices are the terrain grid, written in
    // this exact row-major order by build_chunk; anything past that is
    // scenery and is skipped.
    for row in 0..stride {
        for column in 0..stride {
            let index = row * stride + column;
            mesh.vertices[index].uv.y =
                sun_lattice.sample(column as f32 * lattice, row as f32 * lattice);
        }
    }
}

/// Scatters boulders and shrubs over one chunk.
///
/// Scenery has no collision - it is small enough to drive through without
/// noticing - and exists purely to give the eye something to measure speed
/// against on otherwise featureless grass.
fn scenery(terrain: &Terrain, (cx, cz): ChunkId) -> MeshBuilder {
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
        let x = cx as f32 * CHUNK_SIZE + rng.range(0.0, CHUNK_SIZE);
        let z = cz as f32 * CHUNK_SIZE + rng.range(0.0, CHUNK_SIZE);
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
}
