//! Tests for the far ring's tree stand-ins.

use super::*;

/// A far tile's stand-ins are the near ring's own trees: one for each tree
/// the scatter stands on the near tiles it covers, on the same spot.
#[test]
fn a_far_tile_has_a_stand_in_for_every_near_tree() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let far = ChunkSpec::LOD1;
    let id = (0, -1);
    let ground = Ground::new(&terrain, far, id, sun);
    let (builder, stand_ins) = impostors(&terrain, far, id, &ground);
    assert!(
        !stand_ins.is_empty(),
        "no tree on far tile {id:?} of seed 7"
    );
    assert!(stand_ins.iter().all(|prop| prop.tree));
    assert!(builder.vertices.len() < MAX_VERTICES / 2);

    let across = (far.tile_size / CHUNK_SIZE) as i32;
    let mut trees = Vec::new();
    for dz in 0..across {
        for dx in 0..across {
            let near_id = (id.0 * across + dx, id.1 * across + dz);
            let (_, props) = scenery_props(&terrain, ChunkSpec::LOD0, near_id, Detail::Full);
            trees.extend(props.iter().filter(|p| p.tree).map(|p| p.foot));
        }
    }
    assert_eq!(stand_ins.len(), trees.len());
    for (stand_in, tree) in stand_ins.iter().zip(&trees) {
        assert_eq!(stand_in.foot, *tree);
    }
}

/// A near tile past the rest of its scenery's range keeps exactly its
/// trees, built as they are with everything round them.
#[test]
fn a_tile_with_trees_only_keeps_the_same_trees() {
    let terrain = Terrain::new(7);
    let mut seen = 0;
    for id in [(0, 0), (3, -2), (-5, 4), (8, 8), (-9, -20)] {
        let (full, all) = scenery_props(&terrain, ChunkSpec::LOD0, id, Detail::Full);
        let (only, trees) = scenery_props(&terrain, ChunkSpec::LOD0, id, Detail::Trees);
        let kept: Vec<_> = all.iter().filter(|p| p.tree).collect();
        assert_eq!(kept.len(), trees.len());
        for (a, b) in kept.iter().zip(&trees) {
            assert_eq!(a.foot, b.foot);
            let theirs = &full.vertices[a.vertices.clone()];
            let ours = &only.vertices[b.vertices.clone()];
            assert_eq!(theirs.len(), ours.len());
            assert!(theirs
                .iter()
                .zip(ours)
                .all(|(x, y)| x.position == y.position));
            seen += 1;
        }
    }
    assert!(seen > 0, "no tree on any of the tiles tried");
}

/// Trees outlast the rest of the scenery, out to the spec's tree radius,
/// on a ring with scenery and on one without.
#[test]
fn trees_are_carried_past_the_scenerys_range() {
    let near = ChunkSpec::lod0_tuned(7, 200.0).with_trees(2_000.0);
    assert_eq!(scatter_here(near, (0, 0), Vec3::ZERO), Scatter::All);
    assert_eq!(scatter_here(near, (5, 0), Vec3::ZERO), Scatter::Trees);
    assert_eq!(scatter_here(near, (40, 0), Vec3::ZERO), Scatter::Nothing);
    let without = ChunkSpec::lod0_tuned(7, 200.0);
    assert_eq!(scatter_here(without, (5, 0), Vec3::ZERO), Scatter::Nothing);

    let far = ChunkSpec::LOD1.with_trees(2_000.0);
    assert_eq!(scatter_here(far, (1, 1), Vec3::ZERO), Scatter::Trees);
    assert_eq!(scatter_here(far, (6, 0), Vec3::ZERO), Scatter::Nothing);
    assert_eq!(
        scatter_here(ChunkSpec::LOD1, (1, 1), Vec3::ZERO),
        Scatter::Nothing
    );
}

/// A tree has shrunk away before the far tile under its stand-in can lose
/// its stand-ins; and on a ring that carries trees on, a tree is marked to
/// shrink over that range rather than the scenery's.
#[test]
fn trees_shrink_over_their_own_range() {
    for radius in [700.0, 2_200.0, 4_000.0] {
        let (start, width) = tree_fade(radius, FAR_TILE_SIZE);
        let diagonal = FAR_TILE_SIZE * std::f32::consts::FRAC_1_SQRT_2;
        assert!(start > 0.0 && width > 0.0);
        assert!(start + width <= radius - diagonal);
    }

    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let id = a_chunk_id_with_scenery(&terrain);
    let chunk = build_chunk_parts(&terrain, ChunkSpec::LOD0, id, sun, Vec3::ZERO);
    for far_trees in [false, true] {
        let targets = morph_targets(&terrain, far_for_morph(), sun, &chunk, far_trees);
        for prop in &chunk.props {
            let expected = if prop.tree && far_trees {
                MorphVertex::TREE
            } else {
                MorphVertex::PROP
            };
            assert!(prop
                .vertices
                .clone()
                .all(|index| targets[index].offset[3] == expected));
        }
    }
}

/// Moving the sun relights a far tile's stand-ins to what a tile built
/// under the new sun carries, off the same lattice - not by a march per
/// vertex, of which a forested tile has thousands.
#[test]
fn relighting_a_far_tile_matches_building_it_under_the_new_sun() {
    let terrain = Terrain::new(7);
    let spec = ChunkSpec::LOD1.with_trees(1.0e6);
    let id = (0, -1);
    let (before, after) = (sun_direction(34.0, 60.0), sun_direction(18.0, 200.0));
    let mut relit = build_chunk(&terrain, spec, id, before, Vec3::ZERO);
    let fresh = build_chunk(&terrain, spec, id, after, Vec3::ZERO);
    let grid = (spec.cells + 1) * (spec.cells + 1);
    assert!(relit.vertices.len() > grid, "no stand-in on the tile");
    relight_chunk(&mut relit, &terrain, spec, id, after);
    for (ours, theirs) in relit.vertices.iter().zip(&fresh.vertices).skip(grid) {
        // A stand-in's corners are lit where they stand, a tile built
        // afresh at its foot: a metre or two apart on a 64 m lattice.
        assert!((ours.uv.y - theirs.uv.y).abs() < 0.08);
    }
}
