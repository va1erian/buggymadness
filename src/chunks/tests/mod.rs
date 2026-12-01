//! Unit tests for the chunk mesher, split by area, plus their shared fixtures.

use super::*;
use crate::gfx::sun_direction;
use crate::gpu::MorphVertex;

mod corridor;
mod far_ring;
mod impostors;
mod mesh;
mod morph;
mod scenery;
mod streaming;
mod tunnel;

/// A near-ring cache built to morph towards the default far ring,
/// primed round `centre`.
fn morphing_near(terrain: &Terrain, centre: Vec3) -> ChunkCache {
    let sun = sun_direction(34.0, 60.0);
    let mut near = ChunkCache::with_spec(terrain.seed, sun, ChunkSpec::LOD0);
    near.set_morph_target(Some(far_for_morph()));
    near.prime(terrain, centre, sun);
    near
}

/// The far ring the near one morphs towards in the game, at its default
/// tuning.
fn far_for_morph() -> ChunkSpec {
    let near = ChunkSpec::LOD0;
    ChunkSpec::lod1_tuned(
        ChunkSpec::LOD1.radius,
        ChunkSpec::LOD1.height_bias,
        ChunkSpec::LOD1.height_bias_steepness_scale,
        near.radius as f32 * near.tile_size,
    )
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
fn terrain_only_vertex_count(terrain: &Terrain, spec: ChunkSpec, id: ChunkId, sun: Vec3) -> usize {
    let no_scenery = ChunkSpec {
        scenery: false,
        ..spec
    };
    build_chunk(terrain, no_scenery, id, sun, Vec3::ZERO)
        .vertices
        .len()
}

/// Finds a chunk id, within `radius` tiles of the origin, whose terrain
/// overlay actually stamps a road corridor through it - the fixture the
/// corridor-tessellation and material-code tests below both need,
/// mirroring how [`a_chunk_id_with_scenery`] finds one with scenery.
fn a_chunk_id_with_a_road(terrain: &Terrain, radius: i32) -> ChunkId {
    // A road's own centreline, well inside the chunk - not merely an overlay
    // stamp (settlement pads stamp the overlay too) nor a ribbon's bounding
    // box, which a long winding road spreads over chunks it never touches.
    // The race circuit (listed first) is meshed as a track of its own, not
    // as a tessellated corridor, so only network roads count.
    let skip = usize::from(terrain.race_circuit().is_some());
    let network = &terrain.road_centrelines()[skip..];
    for r in 0..=radius {
        for dz in -r..=r {
            for dx in -r..=r {
                let min = Vec2::new(dx as f32, dz as f32) * CHUNK_SIZE;
                let max = min + Vec2::splat(CHUNK_SIZE);
                let crossed = network.iter().flatten().any(|p| {
                    p.x > min.x + 8.0 && p.y > min.y + 8.0 && p.x < max.x - 8.0 && p.y < max.y - 8.0
                });
                if crossed {
                    return (dx, dz);
                }
            }
        }
    }
    panic!("no road corridor found within {radius} chunks of the origin");
}
