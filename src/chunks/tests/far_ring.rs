//! Tests for the far ring's tiles and its exclusion-square hysteresis.

use super::*;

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
fn the_far_rings_exclusion_tracks_the_live_near_reach() {
    for near_reach in [2.0 * CHUNK_SIZE, 5.0 * CHUNK_SIZE, 10.0 * CHUNK_SIZE] {
        let far = ChunkSpec::lod1_tuned(12, 2.0, 20.0, near_reach);
        assert!(
            far.inner_exclude <= near_reach,
            "the far ring skips ground past the near ring's reach of {near_reach}"
        );
        assert!(far.inner_exclude >= near_reach - CHUNK_SIZE);
    }
}

/// The near ring is drawn no further than its reach, so the far ring must
/// already hold every tile that reaches past it - and must have wanted it
/// while the centre was still some way off, since a tile takes a few frames
/// to build and upload. Wherever the centre is, a far tile showing past the
/// near ring's reach was already wanted from anywhere within most of a near
/// tile of there.
#[test]
fn a_far_tile_is_wanted_before_the_near_ring_stops_covering_it() {
    const LEAD: f32 = CHUNK_SIZE - 1.0;
    for radius in [3, 4, 7, 10] {
        let near_reach = radius as f32 * CHUNK_SIZE;
        let far = ChunkSpec::lod1_tuned(12, 0.5, 8.0, near_reach);
        let mut shown = 0;
        for step in 0..200 {
            let centre = Vec3::new(step as f32 * 7.3 - 400.0, 0.0, step as f32 * 3.1 + 55.0);
            for tz in -3..=3 {
                for tx in -3..=3 {
                    // Not wholly under the near ring: some of it shows.
                    if far.excludes_within(centre, (tx, tz), near_reach) {
                        continue;
                    }
                    shown += 1;
                    for (dx, dz) in [(-LEAD, 0.0), (LEAD, 0.0), (0.0, -LEAD), (0.0, LEAD)] {
                        let earlier = centre + Vec3::new(dx, 0.0, dz);
                        assert!(
                            !far.excludes(earlier, (tx, tz)),
                            "near radius {radius}: far tile ({tx}, {tz}) shows at {centre} \
                             but was not wanted at {earlier}"
                        );
                    }
                }
            }
        }
        assert!(shown > 0);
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

#[test]
fn the_near_rings_cover_stops_at_its_first_missing_tile() {
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    let spec = ChunkSpec::lod0_tuned(1, 0.0);
    let mut near = ChunkCache::with_spec(terrain.seed, sun, spec);
    assert_eq!(
        near.covered_half_extent(),
        0.0,
        "an empty ring covers ground"
    );

    // A 3x3 square of 64 m tiles, (-64, -64) to (128, 128), round a centre
    // that is not on a tile corner: the cover is to its nearest edge.
    let centre = Vec3::new(10.0, 0.0, 20.0);
    near.prime(&terrain, centre, sun);
    assert_eq!(near.covered_half_extent(), 74.0);

    // One tile of the outer ring missing, 54 m east of the centre: the
    // cover reaches it and no further.
    near.chunks.remove(&(1, 0));
    assert_eq!(near.covered_half_extent(), 54.0);

    // The tile under the centre missing: nothing is covered.
    near.chunks.remove(&(0, 0));
    assert_eq!(near.covered_half_extent(), 0.0);
}
