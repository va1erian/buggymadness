//! Tests for the terrain sampler.

use super::*;
use crate::gfx::sun_direction;
use crate::world::OverlayCell;

mod colour;
mod shading;
mod sketch;

/// A grid of points spanning several hill wavelengths, used wherever a
/// test wants "somewhere on the map" rather than one specific spot.
fn sample_points() -> Vec<(f32, f32)> {
    let mut points = Vec::new();
    for x in [-900.0, -140.0, -3.0, 0.0, 77.0, 260.0, 910.0] {
        for z in [-880.0, -90.0, 4.0, 210.0, 700.0] {
            points.push((x, z));
        }
    }
    points
}

/// Zeroes every cell of a terrain's residual, undoing whatever the erosion
/// pregen pass in [`crate::world::erosion`] wrote during [`Terrain::new`].
/// Several tests below want to reason about the sampler in isolation from
/// that pass - this is how they get back to the "nothing written yet"
/// state [`WorldField::empty`] itself still starts every field at.
fn zero_residual(terrain: &mut Terrain) {
    let resolution = terrain.field().height_residual().resolution();
    for iz in 0..resolution {
        for ix in 0..resolution {
            terrain.field_mut().height_residual_mut().set_at(ix, iz, 0);
        }
    }
}

/// Zeroes every cell of a terrain's biome grid, undoing whatever the
/// biome-province pregen pass in [`crate::world::biomes`] wrote during
/// [`Terrain::new`] - in particular, this silences [`Terrain::alpine_ridge_term`],
/// since a zeroed cell decodes to zero weight for every archetype.
fn zero_biome(terrain: &mut Terrain) {
    let resolution = terrain.field().biome().resolution();
    for iz in 0..resolution {
        for ix in 0..resolution {
            terrain.field_mut().biome_mut().set_at(ix, iz, [0; 4]);
        }
    }
    let resolution = terrain.field().massif().resolution();
    for iz in 0..resolution {
        for ix in 0..resolution {
            terrain.field_mut().massif_mut().set_at(ix, iz, 0);
        }
    }
}

#[test]
fn a_zeroed_residual_and_biome_leaves_height_exactly_analytic() {
    // The acceptance test for the sampler itself: with both pregen passes'
    // contributions back at zero, height() must be bit-for-bit the
    // analytic sum, so every existing physics test and every generated
    // course still has that guarantee to lean on. `Terrain::new` itself no
    // longer leaves either grid at zero - erosion and biome generation
    // (see `crate::world::erosion` and `crate::world::biomes`) populate
    // them as part of construction - so this test clears both back out
    // first rather than asserting on a fresh `Terrain::new` directly.
    let mut terrain = Terrain::new(2024);
    zero_residual(&mut terrain);
    zero_biome(&mut terrain);
    // Roads (the race circuit especially) override height through the
    // overlay, which is not what this test is about.
    *terrain.field_mut().overlay_mut() = crate::world::Overlay::new();
    for (x, z) in sample_points() {
        assert_eq!(
            terrain.height(x, z),
            terrain.analytic_height(x, z),
            "a zeroed residual and biome grid changed the height at ({x}, {z})"
        );
    }
}

#[test]
fn height_only_departs_from_analytic_by_the_alpine_ridge_term_once_residual_is_zeroed() {
    // Isolates the massif term specifically: with the residual (erosion's
    // contribution) and the overlay zeroed but the mountain mask left
    // exactly as `Terrain::new` generated it, whatever height still departs
    // from the pure analytic sum can only be the massif term - bounded by
    // the world's mountain height, and exactly zero wherever the mask is.
    let mut terrain = Terrain::new(2024);
    zero_residual(&mut terrain);
    *terrain.field_mut().overlay_mut() = crate::world::Overlay::new();
    let ridge_amplitude = terrain.scale().mountain_height;
    for (x, z) in sample_points() {
        let alpine_weight = terrain.field().massif_at(x, z);
        let diff = (terrain.height(x, z) - terrain.analytic_height(x, z)).abs();
        if alpine_weight <= 0.0 {
            assert!(
                diff < 1e-5,
                "height moved at ({x}, {z}) with no alpine weight present: {diff}"
            );
        } else {
            assert!(
                diff <= ridge_amplitude + 1e-3,
                "ridge contribution at ({x}, {z}) exceeded its own amplitude bound: {diff}"
            );
        }
    }
}

#[test]
fn writing_the_residual_changes_height_by_exactly_that_much() {
    let mut terrain = Terrain::new(7);
    zero_residual(&mut terrain);
    let (lo, hi) = terrain.field().bounds();
    let centre = (lo + hi) * 0.5;
    let (x, z) = (centre.x + 12.0, centre.y - 6.0);
    let before = terrain.height(x, z);

    // Stamp a uniform 2 m rise across the whole grid rather than one cell,
    // so a bicubic sample anywhere near (x, z) reads back the same 2 m
    // regardless of exactly which cells its stencil touches.
    let resolution = terrain.field().height_residual().resolution();
    for iz in 0..resolution {
        for ix in 0..resolution {
            terrain
                .field_mut()
                .height_residual_mut()
                .set_at(ix, iz, 200);
        }
    }

    assert!(
        (terrain.height(x, z) - (before + 2.0)).abs() < 1e-2,
        "residual did not add through to height: before {before}, after {}",
        terrain.height(x, z)
    );
}

#[test]
fn a_full_weight_overlay_stamp_overrides_the_ground_under_it() {
    let mut terrain = Terrain::new(7);
    let (x, z) = (40.0, 40.0);
    terrain.field_mut().overlay_mut().set(
        x,
        z,
        OverlayCell {
            height: 123.0,
            weight: 1.0,
            surface: 1,
        },
    );
    // Not an exact `==`: `base + (cell.height - base) * weight` is only
    // *mathematically* exactly `cell.height` at weight 1 - in floating
    // point, cancellation against whatever `base` the erosion pass left
    // under this point can be a bit off in the last few digits.
    assert!(
        (terrain.height(x, z) - 123.0).abs() < 1e-3,
        "a full-weight overlay stamp did not override the ground under it: got {}",
        terrain.height(x, z)
    );
}

#[test]
fn surface_class_prefers_a_weighted_overlay_stamp_over_the_coarse_biome_layer() {
    let mut terrain = Terrain::new(7);
    let (x, z) = (900.0, 900.0);
    // Point the coarse layer's answer somewhere identifiable first, so
    // the test can tell whether the overlay actually won or the lookup
    // silently fell through to it.
    let coarse_class = terrain.surface_class(x, z);
    let height = terrain.height(x, z);

    terrain.field_mut().overlay_mut().set(
        x,
        z,
        OverlayCell {
            height,
            weight: 1.0,
            surface: crate::world::road_geometry::ROAD_FLAT,
        },
    );
    assert_eq!(
        terrain.surface_class(x, z),
        crate::world::road_geometry::ROAD_FLAT,
        "a full-weight overlay stamp should win over the coarse biome surface class"
    );

    // A zero-weight stamp (or one with surface == 0, "no override") must
    // fall back to the coarse layer rather than reporting a bogus class.
    terrain.field_mut().overlay_mut().set(
        x,
        z,
        OverlayCell {
            height,
            weight: 0.0,
            surface: crate::world::road_geometry::ROAD_CUT,
        },
    );
    assert_eq!(
        terrain.surface_class(x, z),
        coarse_class,
        "a zero-weight overlay stamp should not override the coarse surface class"
    );
}

#[test]
fn normal_and_steepness_react_to_the_residual_too() {
    // Neither of these has its own code path into the field - they only
    // ever call height() - so this is really a test that nobody adds a
    // second one later that bypasses it.
    let mut terrain = Terrain::new(7);
    let flat_normal = terrain.normal(0.0, 0.0);

    let resolution = terrain.field().height_residual().resolution();
    // The largest per-cell step that cannot overflow i16 by the far edge
    // of the grid, however large `resolution` happens to be - `ix * 50`
    // overflowed for the real 1024-cell grid (1023 * 50 = 51150), which
    // cargo test (debug, overflow checks on) caught as a panic even
    // though cargo test --release silently wrapped it instead.
    let step = i16::MAX / resolution as i16;
    for iz in 0..resolution {
        for ix in 0..resolution {
            // A residual that climbs steeply along x only.
            terrain
                .field_mut()
                .height_residual_mut()
                .set_at(ix, iz, ix as i16 * step);
        }
    }

    let tilted_normal = terrain.normal(0.0, 0.0);
    assert!(
        (tilted_normal.x - flat_normal.x).abs() > 1e-3,
        "a residual slope did not change the surface normal"
    );
}

/// The determinism regression test every later generation pass has to
/// keep passing. Erosion, biome provinces and road generation (later
/// issues) each write into the same `WorldField` this constructs, often
/// by accumulating floating point sums whose last bit can depend on
/// iteration order - the kind of nondeterminism that is invisible in a
/// single run and only shows up as `records.txt` personal bests quietly
/// going stale because the same seed stopped producing the same world.
/// If this test ever fails, the bug is in whichever pass most recently
/// touched `Terrain::new` or `WorldField`, not in this test.
#[test]
fn two_terrains_from_the_same_seed_hash_identically() {
    let a = Terrain::new(2024);
    let b = Terrain::new(2024);
    assert_eq!(
        a.field().content_hash(),
        b.field().content_hash(),
        "two Terrain::new(2024) calls produced different WorldField content - \
         a generation pass introduced nondeterminism"
    );
}

/// A different seed, purely so the hash equality test above cannot pass
/// by the two fields simply always hashing to the same constant.
#[test]
fn different_seeds_do_not_collide_by_construction() {
    let a = Terrain::new(2024);
    let b = Terrain::new(99);
    // Erosion and biome generation both write substantial, seed-derived
    // content now, so this is no longer just the seed value folded into
    // an otherwise-empty hash (see `WorldField::content_hash`) - but the
    // claim is the same one, and even more clearly true.
    assert_ne!(a.field().content_hash(), b.field().content_hash());
}
