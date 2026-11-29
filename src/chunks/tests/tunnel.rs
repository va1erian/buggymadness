//! Tests for how a race-track vertex under a tunnel is packed for the shader.

use super::*;

/// What `shaders::world`'s vertex stage takes back out of `normal.w`: the
/// sun visibility and the shade step.
fn unpack(w: f32) -> (f32, f32) {
    let packed = (-w - 1.0).max(0.0);
    let steps = (packed * 0.5 + 0.001).floor();
    (packed - 2.0 * steps, steps / 8.0)
}

#[test]
fn a_tunnel_vertex_carries_its_shade_and_what_sun_is_left() {
    for &(sun, shade) in &[
        (1.0f32, 0.0f32),
        (0.7, 0.25),
        (1.0, 0.5),
        (0.4, 1.0),
        (0.0, 0.875),
    ] {
        let mut vertex = Vertex::new(0.0, 0.0, 0.0, 0.0, 0.0, Color::new(1.0, 1.0, 1.0, 1.0));
        vertex.normal.w = -1.0 - sun;
        let packed = tunnel_vertex(vertex, shade);
        assert!(packed.normal.w <= -1.0, "no longer flagged as track");
        let (left, step) = unpack(packed.normal.w);
        assert!(
            (step - shade).abs() < 1e-4,
            "shade {shade} came back {step}"
        );
        let expected = (sun * (1.0 - shade)).min(0.99);
        assert!(
            (left - expected).abs() < 1e-3,
            "sun {expected} came back {left}"
        );
    }
}

/// On a seed with a bridge, the chunk under its deck draws the valley floor
/// as cover - so the ground is there beneath it - as well as the deck.
#[test]
fn the_ground_under_a_bridge_is_drawn() {
    let terrain = Terrain::new(3);
    let bridge = terrain
        .structures()
        .bridges()
        .next()
        .expect("seed 3 has a bridge");
    let mid = bridge.sections[bridge.sections.len() / 2].pos;
    let spec = ChunkSpec::LOD0;
    let id = (
        (mid.x / spec.tile_size).floor() as i32,
        (mid.y / spec.tile_size).floor() as i32,
    );
    let origin = Vec2::new(id.0 as f32, id.1 as f32) * spec.tile_size;
    let cell = spec.tile_size / spec.cells as f32;
    let ribbons = terrain.road_ribbons_in(
        origin - Vec2::splat(cell),
        origin + Vec2::splat(spec.tile_size + cell),
    );
    let corridor = ribbon::corridor(
        &ribbons,
        &ribbon::Grid {
            origin,
            cell,
            cells: spec.cells,
        },
    )
    .expect("the circuit crosses this chunk");
    let kinds = |kind: Kind| {
        corridor
            .built
            .vertices
            .iter()
            .filter(|v| v.kind == kind)
            .count()
    };
    assert!(kinds(Kind::Cover) > 20, "no ground under the deck");
    assert!(kinds(Kind::Track(false)) + kinds(Kind::Track(true)) > 20);
}
