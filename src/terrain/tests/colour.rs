//! Tests for ground colour, water colour and edge fade.

use super::*;

/// Stamps a small, fully-dominant neighbourhood of biome cells (weight
/// 255, no secondary) around `(x, z)` - the test-side equivalent of
/// standing well inside a real province's interior, without needing a
/// seed that happens to place one there.
///
/// A single stamped cell is not enough: `Terrain::biome_signal` reads
/// [`crate::world::Grid::sample_archetype_weight`], which bilinearly
/// interpolates across a cell's neighbours (see that method's own doc
/// comment for why - the same smoothing this test relies on being
/// absent from every *other* cell is what makes a lone stamp read as
/// diluted rather than fully committed). A few cells in every direction
/// keeps the interpolation stencil at `(x, z)` inside solid,
/// unambiguous data on every side.
fn stamp_archetype(terrain: &mut Terrain, x: f32, z: f32, archetype: usize) {
    let biome = terrain.field().biome();
    let (ix, iz) = biome
        .index_at(x, z)
        .expect("test point must fall inside the biome grid");
    let cell = [archetype as u8, 255, 0, 0];
    for dz in -2i32..=2 {
        for dx in -2i32..=2 {
            let (nx, nz) = (ix as i32 + dx, iz as i32 + dz);
            if nx >= 0 && nz >= 0 {
                terrain
                    .field_mut()
                    .biome_mut()
                    .set_at(nx as usize, nz as usize, cell);
            }
        }
    }
}

#[test]
fn two_archetypes_colour_the_same_ground_differently() {
    // Same height, steepness and patchiness throughout - only the biome
    // underfoot changes - so any difference in the result can only come
    // from the archetype tint `surface_color` blends in.
    let mut terrain = Terrain::new(2024);
    stamp_archetype(&mut terrain, 0.0, 0.0, biomes::ALPINE);
    let alpine = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);
    stamp_archetype(&mut terrain, 0.0, 0.0, 4); // dune
    let dune = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);

    let distance = (alpine - dune).length();
    assert!(
        distance > 0.1,
        "alpine and dune coloured the same low, flat, unpatched ground almost identically: \
         {alpine:?} vs {dune:?}"
    );
}

#[test]
fn a_dry_archetype_reads_drier_than_a_wet_one_at_the_same_height() {
    // The whole point of folding archetype moisture into the dryness
    // ramp (see `surface_color`'s doc comment): a desert should not need
    // altitude to look parched, and a marsh should not need altitude to
    // stay green. Low, flat, unpatched ground isolates that from the
    // altitude/slope/patchiness terms that also feed the ramp.
    let mut terrain = Terrain::new(2024);
    const DRY_ARCHETYPE: usize = 4; // dune: climate.1 = -0.85
    const WET_ARCHETYPE: usize = 5; // wetland: climate.1 = 0.85
    stamp_archetype(&mut terrain, 0.0, 0.0, DRY_ARCHETYPE);
    let dry = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);
    stamp_archetype(&mut terrain, 0.0, 0.0, WET_ARCHETYPE);
    let wet = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);

    const DRY_REFERENCE: Vec3 = Vec3::new(0.55, 0.52, 0.29);
    const GRASS_REFERENCE: Vec3 = Vec3::new(0.34, 0.46, 0.20);
    assert!(
        (dry - DRY_REFERENCE).length() < (dry - GRASS_REFERENCE).length(),
        "the dry archetype's colour {dry:?} sat closer to grass than to dry scrub"
    );
    assert!(
        (wet - GRASS_REFERENCE).length() < (wet - DRY_REFERENCE).length(),
        "the wet archetype's colour {wet:?} sat closer to dry scrub than to grass"
    );
    assert_ne!(
        dry, wet,
        "a dry and a wet archetype produced the same colour"
    );
}

#[test]
fn surface_color_falls_back_gracefully_with_no_biome_data() {
    // `biome_signal` returning `None` (a zeroed grid, or a point past its
    // edge) must not panic or silently tint towards archetype 0 - it
    // should just skip the tint, leaving the pre-biome look in place.
    let mut terrain = Terrain::new(2024);
    zero_biome(&mut terrain);
    let far_past_the_grid = terrain.surface_color(1_000_000.0, 1_000_000.0, 4.0, 0.0, 0.0);
    let zeroed = terrain.surface_color(0.0, 0.0, 4.0, 0.0, 0.0);
    assert_eq!(
        far_past_the_grid, zeroed,
        "a point off the biome grid and a zeroed-out cell should both fall back identically"
    );
}

#[test]
fn deep_lake_bed_reads_as_water_not_bare_ground() {
    // Far past the animated water mesh's fixed extent (see
    // `gfx::WATER_EXTENT`), a lake bed has nothing else drawn over it -
    // `surface_color` alone has to make it read as water.
    const SAND: Vec3 = Vec3::new(0.66, 0.60, 0.42);
    let terrain = Terrain::new(2024);
    let deep = terrain.surface_color(0.0, 0.0, WATER_LEVEL - 40.0, 0.0, 0.0);
    assert!(
        (deep - DEEP_WATER).length() < (deep - SAND).length(),
        "a deep lake bed at {deep:?} read closer to dry sand than to deep water"
    );
}

#[test]
fn underwater_colour_darkens_with_depth() {
    let terrain = Terrain::new(2024);
    let shallow = terrain.surface_color(0.0, 0.0, WATER_LEVEL - 0.2, 0.0, 0.0);
    let deep = terrain.surface_color(0.0, 0.0, WATER_LEVEL - 40.0, 0.0, 0.0);
    assert!(
        deep.x + deep.y + deep.z < shallow.x + shallow.y + shallow.z,
        "deep water {deep:?} was not darker than shallow water {shallow:?}"
    );
}

#[test]
fn the_waterline_itself_is_not_a_hard_colour_cut() {
    // A fragment just above `WATER_LEVEL` (still dry ground) and one just
    // below it (freshly submerged) should be close in colour - the wet
    // edge is meant to ramp in over ~1.5 m of depth, not snap.
    let terrain = Terrain::new(2024);
    let just_above = terrain.surface_color(0.0, 0.0, WATER_LEVEL + 0.05, 0.0, 0.0);
    let just_below = terrain.surface_color(0.0, 0.0, WATER_LEVEL - 0.05, 0.0, 0.0);
    assert!(
        (just_above - just_below).length() < 0.05,
        "colour jumped from {just_above:?} to {just_below:?} right at the waterline"
    );
}

/// [`crate::world::edge_fade`] in isolation, independent of any noise
/// function riding on top of it - the property the bug fix actually
/// depends on: `1.0` well inside an arena, `0.0` at and past its edge,
/// and monotonically non-increasing in between, never a single jump
/// from full strength straight to zero.
#[test]
fn edge_fade_ramps_down_smoothly_rather_than_snapping_to_zero() {
    use crate::world::edge_fade;

    let half = 2000.0;
    assert_eq!(
        edge_fade(macroquad::math::Vec2::ZERO, half, 0.0, 0.0),
        1.0,
        "deep inside should be full strength"
    );
    assert_eq!(
        edge_fade(macroquad::math::Vec2::ZERO, half, half, 0.0),
        0.0,
        "exactly at the edge should be exactly zero"
    );
    assert_eq!(
        edge_fade(macroquad::math::Vec2::ZERO, half, half + 500.0, 0.0),
        0.0,
        "well past the edge should stay exactly zero, not go negative or wrap"
    );

    let mut previous = 1.0f32;
    let mut x = half - 400.0;
    while x <= half {
        let fade = edge_fade(macroquad::math::Vec2::ZERO, half, x, 0.0);
        assert!(
            fade <= previous + 1e-6,
            "edge_fade increased from {previous} to {fade} moving outward to x={x} - \
             it must be monotonically non-increasing"
        );
        previous = fade;
        x += 10.0;
    }
    assert!(
        previous < 0.1,
        "fade did not reach near-zero by the edge (ended at {previous})"
    );
}

/// The bug the long-distance terrain ring actually surfaced: both the
/// alpine ridge term and the biome colour tint used to hard-cut to zero
/// the instant a sample ran off the biome grid's edge, rather than
/// fading the way `WorldField::height_residual_at` already did - and
/// nothing rendered far enough to see the jump until `ChunkSpec::LOD1`
/// did. This confirms both are actually wired to the fade (not just
/// that the fade function itself works, which the test above already
/// covers): each must reach exactly zero past the biome grid's edge,
/// and `biome_signal`'s fade element must already read as near-zero
/// just inside it rather than only at the literal boundary.
#[test]
fn alpine_ridge_and_biome_tint_are_wired_to_the_edge_fade() {
    let mut terrain = Terrain::new(2024);
    // Alpine everywhere, so both are at their full, unmixed archetype
    // weight right up to the grid's edge - whatever is left to fall is
    // the fade alone, not the archetype weight also tapering off.
    let resolution = terrain.field().biome().resolution();
    for iz in 0..resolution {
        for ix in 0..resolution {
            terrain
                .field_mut()
                .biome_mut()
                .set_at(ix, iz, [biomes::ALPINE as u8, 255, 0, 0]);
        }
    }
    // The massif term reads its own, far wider mountain mask: full
    // strength everywhere, so its fade is the only thing left to fall.
    let full = biomes::MASK_ONE as i16;
    let resolution = terrain.field().massif().resolution();
    for iz in 0..resolution {
        for ix in 0..resolution {
            terrain.field_mut().massif_mut().set_at(ix, iz, full);
        }
    }
    // Both grids are centred on the baked area, wherever that is; walk out
    // from its centre along +x.
    let (lo, hi) = terrain.field().bounds();
    let centre = (lo + hi) * 0.5;
    let massif_half = terrain.field().massif().half_extent();
    let ridge = |dx: f32| {
        alpine_ridge_term(
            terrain.field(),
            &terrain.params,
            terrain.seed,
            centre.x + dx,
            centre.y,
        )
    };
    assert_eq!(
        ridge(massif_half + 500.0),
        0.0,
        "alpine ridge term did not reach exactly zero well past the mountain mask"
    );
    assert!(
        ridge(massif_half - 10.0) < 0.1 * terrain.scale().mountain_height,
        "expected the massif to have nearly faded just inside the mask's edge"
    );
    assert!(
        ridge(0.0) > 0.0,
        "a full mask should raise a massif in the middle"
    );
    let half = terrain.field().biome().half_extent();
    let just_inside = terrain.biome_signal(centre.x + half - 10.0, centre.y);
    let just_outside = terrain.biome_signal(centre.x + half + 10.0, centre.y);
    assert!(
        just_inside.is_some_and(|(_, _, fade)| fade < 0.1),
        "expected a near-zero fade just inside the edge, got {just_inside:?}"
    );
    assert!(
        just_outside.is_none(),
        "expected no biome signal at all just outside the edge, got {just_outside:?}"
    );
}
