//! Terrain adaptation (#36): levelled pads, plinths and retaining walls for
//! settlement building lots.
//!
//! The whole idea, per the issue's own framing: every slope problem a
//! building footprint sits on disappears into masonry rather than into the
//! ground itself. This module reads [`crate::world::settlements::Parcel`]
//! footprints - already sited, sized and cleared of roads and water by
//! [`crate::world::settlements`] - and, for each one, picks a single flat
//! pad height, stamps it into the fine overlay the same way
//! [`crate::world::road_geometry`] stamps a road corridor, and blends the
//! surrounding ground into it: gently on the side the pad merely grazes,
//! steeply (a retaining wall) on the side a sloped site drops away
//! underneath it. A footprint whose corners disagree too much on height to
//! begin with is terraced - split into two smaller pads rather than forced
//! flat across the whole thing - closed-form and always terminating, the
//! same lesson [`crate::world::settlements::subdivide`] already applied
//! rather than another iterative relaxation to chase.
//!
//! Like [`crate::world::road_geometry`], this is a "where does the ground
//! end up," not a "what does a building look like" pass - #35 (buildings)
//! reads whatever real shape lands here to place a mass model on top of,
//! the same split [`crate::world::roads`]/[`crate::world::road_geometry`]
//! already settled between routing and geometry.
//!
//! # Retaining walls, honestly
//!
//! The renderer has no separate wall geometry or collision mesh - the fine
//! overlay is a height field, one number per cell, nothing standing
//! vertically above it. A "retaining wall" here is therefore the same trick
//! a real one performs physically (a near-vertical face holding two
//! different ground levels apart over a short run) expressed the only way
//! this height field can: a much narrower blend margin than the gentle
//! side gets, so the transition reads as a wall rather than a slope. It
//! is not, and cannot be, a literal vertical surface - the same
//! "the water system is a single global plane... reading instead as gravel
//! washes" honesty [`crate::world`]'s own module doc already applies to a
//! different physical shortcut.
//!
//! # Determinism
//!
//! Every footprint is visited in [`crate::world::settlements::Settlement::blocks`]'s
//! and each block's [`crate::world::settlements::Block::parcels`]'s own
//! fixed construction order; terracing splits a rectangle exactly in half
//! along a chosen axis, never iterating to convergence. Nothing here reads
//! a `HashMap` or anything else with incidental ordering.

use macroquad::math::Vec2;

use super::settlements::Settlement;
use super::{Overlay, OverlayCell};
use crate::terrain::Terrain;

/// Overlay cell spacing, duplicated from `crate::world::overlay` for the
/// same reason `crate::world::road_geometry` duplicates it: the one number
/// a stamp actually needs, not worth reaching into another module's
/// private constant for.
const OVERLAY_SPACING: f32 = 0.5;

/// Height spread across a footprint's four corners above which it counts
/// as "genuinely steep" rather than merely sloped - the issue's own
/// distinction between forcing one pad and terracing. A typical parcel
/// footprint here is 10-20 m across; a metre of corner-to-corner relief
/// over that span is already a grade steeper than [`crate::world::roads::GRADED`]
/// would ever route across, so it is a reasonable line between "level this"
/// and "step this."
const TERRACE_HEIGHT_RANGE: f32 = 1.2;
/// Floor on a terrace piece's own half-extent below which [`terrace`]
/// refuses to split further, mirroring
/// [`crate::world::settlements::MIN_PARCEL_HALF`]'s role for parcel
/// subdivision - stops recursion from slicing an already-small footprint
/// into slivers no real pad would ever be.
const MIN_TERRACE_HALF: f32 = 3.0;
/// Hard recursion cap on [`terrace`], independent of the size-based
/// stopping rule - the same safety-net role
/// [`crate::world::settlements::MAX_SUBDIVIDE_DEPTH`] plays, not meant to
/// actually bind for a footprint this small.
const MAX_TERRACE_DEPTH: u32 = 2;

/// How far beyond a pad's own edge the gentle, "no visible step" blend
/// reaches before handing back to natural terrain - the pad's counterpart
/// to [`crate::world::road_geometry`]'s `EMBANKMENT_MARGIN`.
const BLEND_MARGIN: f32 = 3.0;
/// How far beyond a pad's edge the steep, retaining-wall blend reaches on
/// the downhill side - see the module doc's "Retaining walls, honestly"
/// section for why this is a much narrower margin than [`BLEND_MARGIN`]
/// rather than a different shape of curve.
const WALL_MARGIN: f32 = 0.6;
/// How far below the pad the natural ground has to sit, at a point just
/// past the pad's edge, before that edge counts as a downhill drop needing
/// [`WALL_MARGIN`]'s steep treatment rather than [`BLEND_MARGIN`]'s gentle
/// one.
const WALL_DROP_THRESHOLD: f32 = 0.6;
/// Height difference (pad vs. the original ground at the footprint's own
/// centre) below which a pad counts as running level with the ground
/// rather than cutting into it or filling over it - the pad equivalent of
/// [`crate::world::road_geometry`]'s `CUT_FILL_THRESHOLD`.
const CUT_FILL_THRESHOLD: f32 = 0.4;

/// Surface class for a pad running level with the original ground under
/// it. Pad classes start at `20`, past both the biome layer's `1..=6` and
/// the road corridor's `10..=13` - see [`crate::terrain::Terrain::surface_class`]'s
/// own doc comment for why every layer that writes a surface class keeps
/// its own disjoint range.
pub(crate) const PAD_FLAT: u8 = 20;
/// Surface class for a pad cut into the original terrain.
pub(crate) const PAD_CUT: u8 = 21;
/// Surface class for a pad built up over the original terrain.
pub(crate) const PAD_FILL: u8 = 22;
/// Surface class for the steep retaining-wall blend on a pad's downhill
/// edge - see the module doc's "Retaining walls, honestly" section.
pub(crate) const PAD_WALL: u8 = 23;

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Splits `corners` (a world-space rectangle, in the same
/// bottom-left/bottom-right/top-right/top-left winding
/// [`crate::world::settlements::Rect::corners`] produces) in half along its
/// own `u` edge (`corners[0]` to `corners[1]`), returning the two halves in
/// the same winding.
fn split_along_u(corners: [Vec2; 4]) -> ([Vec2; 4], [Vec2; 4]) {
    let mid_near = (corners[0] + corners[1]) * 0.5;
    let mid_far = (corners[3] + corners[2]) * 0.5;
    (
        [corners[0], mid_near, mid_far, corners[3]],
        [mid_near, corners[1], corners[2], mid_far],
    )
}

/// As [`split_along_u`], but along the `v` edge (`corners[0]` to
/// `corners[3]`) instead.
fn split_along_v(corners: [Vec2; 4]) -> ([Vec2; 4], [Vec2; 4]) {
    let mid_near = (corners[0] + corners[3]) * 0.5;
    let mid_far = (corners[1] + corners[2]) * 0.5;
    (
        [corners[0], corners[1], mid_far, mid_near],
        [mid_near, mid_far, corners[2], corners[3]],
    )
}

/// Terraces `corners` if its own corner heights disagree by more than
/// [`TERRACE_HEIGHT_RANGE`], stamping each resulting piece (or the whole
/// footprint, if it was already level enough) as its own pad.
///
/// Splits along whichever local axis (`u`: `corners[0]`-`corners[1]`, or
/// `v`: `corners[0]`-`corners[3]`) shows the bigger height gradient between
/// its two edges, so a footprint that only slopes along one direction gets
/// split the way that actually helps rather than an arbitrary always-split-
/// the-long-side rule. Closed-form: each call either stamps immediately or
/// makes exactly two recursive calls at `depth - 1`, so this always
/// terminates in at most `2^MAX_TERRACE_DEPTH` stamps, no iteration to
/// chase convergence on.
/// Whether a footprint with these four corner heights and half-extents
/// should split rather than stamp as one pad, and if so, along which axis -
/// the pure decision [`terrace`] acts on, pulled out so it's testable
/// against synthetic heights without needing a real [`Terrain`] to agree
/// with them (real generated ground's own fine chatter octave makes a
/// perfectly flat multi-metre patch to test the *other* branch against
/// essentially unfindable by search).
#[derive(PartialEq, Eq, Debug)]
enum TerraceSplit {
    /// Stamp as one pad, no split.
    None,
    /// Split along `u` (perpendicular to the `u` edge, i.e. across the
    /// `u`-axis gradient).
    AlongU,
    AlongV,
}

fn terrace_decision(heights: [f32; 4], half_u: f32, half_v: f32, depth: u32) -> TerraceSplit {
    let highest = heights.iter().cloned().fold(f32::MIN, f32::max);
    let lowest = heights.iter().cloned().fold(f32::MAX, f32::min);
    if depth == 0
        || highest - lowest <= TERRACE_HEIGHT_RANGE
        || half_u.min(half_v) <= MIN_TERRACE_HALF
    {
        return TerraceSplit::None;
    }
    // Gradient along u: how much the u+ edge's average height differs from
    // the u- edge's, and symmetrically for v - whichever is bigger is the
    // direction actually worth cutting across.
    let grad_u = ((heights[1] + heights[2]) - (heights[0] + heights[3])).abs();
    let grad_v = ((heights[2] + heights[3]) - (heights[0] + heights[1])).abs();
    if grad_u >= grad_v {
        TerraceSplit::AlongU
    } else {
        TerraceSplit::AlongV
    }
}

fn terrace(terrain: &Terrain, corners: [Vec2; 4], depth: u32, overlay: &mut Overlay) {
    let heights: [f32; 4] = corners.map(|c| terrain.height(c.x, c.y));
    let half_u = corners[0].distance(corners[1]) / 2.0;
    let half_v = corners[0].distance(corners[3]) / 2.0;

    let (a, b) = match terrace_decision(heights, half_u, half_v, depth) {
        TerraceSplit::None => return stamp_pad(terrain, corners, overlay),
        TerraceSplit::AlongU => split_along_u(corners),
        TerraceSplit::AlongV => split_along_v(corners),
    };
    terrace(terrain, a, depth - 1, overlay);
    terrace(terrain, b, depth - 1, overlay);
}

/// Stamps one flat pad - no further terracing - covering `corners` at a
/// single height (the average of its own four corners: "sample terrain at
/// the footprint corners and choose one pad height," taken literally),
/// blending into the surrounding ground over [`BLEND_MARGIN`] on the
/// gentle side and [`WALL_MARGIN`] wherever the natural ground drops away
/// underneath it by more than [`WALL_DROP_THRESHOLD`].
fn stamp_pad(terrain: &Terrain, corners: [Vec2; 4], overlay: &mut Overlay) {
    let centre = (corners[0] + corners[1] + corners[2] + corners[3]) * 0.25;
    let half_u = corners[0].distance(corners[1]) / 2.0;
    let half_v = corners[0].distance(corners[3]) / 2.0;
    if half_u < 1e-3 || half_v < 1e-3 {
        return;
    }
    let u_axis = (corners[1] - corners[0]) / (2.0 * half_u);
    let v_axis = (corners[3] - corners[0]) / (2.0 * half_v);

    let pad_height = corners
        .iter()
        .map(|c| terrain.height(c.x, c.y))
        .sum::<f32>()
        / corners.len() as f32;

    let original_centre = terrain.height(centre.x, centre.y);
    let interior_class = if pad_height - original_centre > CUT_FILL_THRESHOLD {
        PAD_FILL
    } else if original_centre - pad_height > CUT_FILL_THRESHOLD {
        PAD_CUT
    } else {
        PAD_FLAT
    };

    let min_x = corners.iter().map(|c| c.x).fold(f32::MAX, f32::min) - BLEND_MARGIN;
    let max_x = corners.iter().map(|c| c.x).fold(f32::MIN, f32::max) + BLEND_MARGIN;
    let min_z = corners.iter().map(|c| c.y).fold(f32::MAX, f32::min) - BLEND_MARGIN;
    let max_z = corners.iter().map(|c| c.y).fold(f32::MIN, f32::max) + BLEND_MARGIN;
    let steps_x = ((max_x - min_x) / OVERLAY_SPACING).ceil() as i32;
    let steps_z = ((max_z - min_z) / OVERLAY_SPACING).ceil() as i32;

    for iz in 0..=steps_z {
        for ix in 0..=steps_x {
            let p = Vec2::new(
                min_x + ix as f32 * OVERLAY_SPACING,
                min_z + iz as f32 * OVERLAY_SPACING,
            );
            let local = p - centre;
            let lu = local.dot(u_axis);
            let lv = local.dot(v_axis);
            let excess_u = (lu.abs() - half_u).max(0.0);
            let excess_v = (lv.abs() - half_v).max(0.0);
            let dist = (excess_u * excess_u + excess_v * excess_v).sqrt();

            if dist <= 1e-6 {
                overlay.set(
                    p.x,
                    p.y,
                    OverlayCell {
                        height: pad_height,
                        weight: 1.0,
                        surface: interior_class,
                    },
                );
                continue;
            }

            let original = terrain.height(p.x, p.y);
            let downhill = original < pad_height - WALL_DROP_THRESHOLD;
            let margin = if downhill { WALL_MARGIN } else { BLEND_MARGIN };
            if dist > margin {
                continue;
            }
            let weight = 1.0 - smoothstep(dist / margin);
            if weight <= 0.0 {
                continue;
            }
            let class = if downhill { PAD_WALL } else { interior_class };
            overlay.set(
                p.x,
                p.y,
                OverlayCell {
                    height: pad_height,
                    weight,
                    surface: class,
                },
            );
        }
    }
}

/// Builds the pad overlay for every parcel footprint across `settlements`.
///
/// Reads `terrain` as already-baked ground - same discipline as
/// [`crate::world::road_geometry::stamp_network`], and for the same
/// reason: [`crate::terrain::Terrain::new`] runs this after the road
/// overlay is already installed (a settlement is sited relative to the
/// road network, so its pads should read the ground the way a road has
/// already reshaped it), merging the result into that same overlay via
/// [`Overlay::merge`] rather than either pass overwriting the other's
/// stamps outright.
pub(crate) fn adapt(terrain: &Terrain, settlements: &[Settlement]) -> Overlay {
    let mut overlay = Overlay::new();
    for settlement in settlements {
        for block in &settlement.blocks {
            for parcel in &block.parcels {
                terrace(terrain, parcel.footprint, MAX_TERRACE_DEPTH, &mut overlay);
            }
        }
    }
    overlay
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::roads::{self, GRADED};
    use crate::world::settlements;

    fn settlements_for(seed: u64) -> (Terrain, Vec<Settlement>) {
        let terrain = Terrain::new(seed);
        let network = roads::generate(&terrain, &GRADED);
        let settlements = settlements::generate(&terrain, &network, &GRADED);
        (terrain, settlements)
    }

    fn overlay_hash(overlay: &Overlay) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::Hasher;
        let mut hasher = DefaultHasher::new();
        overlay.hash_into(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn adaptation_is_bit_for_bit_deterministic() {
        let (terrain, settlements) = settlements_for(2024);
        let a = adapt(&terrain, &settlements);
        let b = adapt(&terrain, &settlements);
        assert_eq!(
            overlay_hash(&a),
            overlay_hash(&b),
            "two adaptation runs against the same settlements produced different overlays"
        );
    }

    #[test]
    fn adapting_a_real_settlement_actually_writes_something() {
        let mut found_parcels = false;
        for seed in 0..8u64 {
            let (terrain, settlements) = settlements_for(seed * 401 + 13);
            if settlements.iter().any(|s| !s.blocks.is_empty()) {
                found_parcels = true;
                let overlay = adapt(&terrain, &settlements);
                assert!(
                    !overlay.is_empty(),
                    "adapting a settlement with real blocks left the overlay empty"
                );
            }
        }
        assert!(
            found_parcels,
            "no seed tried produced a settlement with any blocks"
        );
    }

    /// "Sample terrain at the footprint corners and choose one pad height" -
    /// every cell inside a stamped, unterraced pad should carry exactly
    /// that one height, not a gradient across the footprint.
    #[test]
    fn a_pads_interior_is_perfectly_flat() {
        let terrain = Terrain::new(2024);
        // A synthetic footprint well inside the arena and away from any
        // real terrain feature - this test is about the stamp's own shape,
        // not site selection, so it doesn't need a real settlement.
        let corners = [
            Vec2::new(-5.0, -5.0),
            Vec2::new(5.0, -5.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(-5.0, 5.0),
        ];
        let mut overlay = Overlay::new();
        stamp_pad(&terrain, corners, &mut overlay);

        let expected = corners
            .iter()
            .map(|c| terrain.height(c.x, c.y))
            .sum::<f32>()
            / 4.0;
        for &(x, z) in &[(0.0, 0.0), (3.0, -2.0), (-4.0, 4.0)] {
            let cell = overlay
                .get(x, z)
                .unwrap_or_else(|| panic!("no cell stamped at ({x}, {z}), expected pad interior"));
            assert_eq!(cell.weight, 1.0, "an interior point should be full weight");
            assert!(
                (cell.height - expected).abs() < 1e-3,
                "interior height {} did not match the single pad height {expected}",
                cell.height
            );
        }
    }

    /// No parcel footprint the adaptation pass reads has already been
    /// allowed to overlap a road corridor or open water -
    /// `crate::world::settlements` guarantees that before this pass ever
    /// runs (its own `no_parcel_footprint_overlaps_a_road_or_water` test
    /// checks it directly) - so nothing here should ever be asked to pad
    /// over water. Checked here as a real regression test against this
    /// module's own input rather than trusted from that guarantee alone.
    #[test]
    fn no_footprint_fed_to_adaptation_sits_over_water() {
        let mut footprints_checked = 0usize;
        for seed in 0..8u64 {
            let (terrain, settlements) = settlements_for(seed * 401 + 13);
            for settlement in &settlements {
                for block in &settlement.blocks {
                    for parcel in &block.parcels {
                        footprints_checked += 1;
                        for corner in &parcel.footprint {
                            assert!(
                                !terrain.is_underwater(corner.x, corner.y),
                                "a parcel footprint fed to terrain adaptation is underwater"
                            );
                        }
                    }
                }
            }
        }
        assert!(
            footprints_checked > 20,
            "too few footprints checked ({footprints_checked}) to judge this on"
        );
    }

    #[test]
    fn splitting_a_footprint_along_u_preserves_its_total_area() {
        let corners = [
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let (a, b) = split_along_u(corners);
        let area = |c: [Vec2; 4]| c[0].distance(c[1]) * c[1].distance(c[2]);
        assert!((area(a) + area(b) - area(corners)).abs() < 1e-3);
        assert!((area(a) - area(b)).abs() < 1e-3, "u-split should be even");
    }

    #[test]
    fn splitting_a_footprint_along_v_preserves_its_total_area() {
        let corners = [
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let (a, b) = split_along_v(corners);
        let area = |c: [Vec2; 4]| c[0].distance(c[1]) * c[1].distance(c[2]);
        assert!((area(a) + area(b) - area(corners)).abs() < 1e-3);
        assert!((area(a) - area(b)).abs() < 1e-3, "v-split should be even");
    }

    /// A footprint whose corners are all level should never be terraced -
    /// "terrace genuinely steep sites," not gently sloped or flat ones.
    #[test]
    fn a_flat_footprint_is_never_terraced() {
        assert_eq!(
            terrace_decision([10.0, 10.0, 10.0, 10.0], 8.0, 6.0, MAX_TERRACE_DEPTH),
            TerraceSplit::None
        );
        // Sloped, but within the tolerance - still one pad.
        assert_eq!(
            terrace_decision([10.0, 10.3, 10.5, 10.2], 8.0, 6.0, MAX_TERRACE_DEPTH),
            TerraceSplit::None
        );
    }

    /// A footprint whose corners genuinely disagree on height should
    /// terrace, splitting along whichever axis carries the bigger
    /// gradient - the issue's own "terrace genuinely steep sites rather
    /// than forcing one pad."
    #[test]
    fn a_steep_footprint_terraces_along_its_steeper_axis() {
        // u- edge (corners 0, 3) low, u+ edge (corners 1, 2) high: the
        // gradient runs along u, so the split should cut across it.
        assert_eq!(
            terrace_decision([0.0, 5.0, 5.0, 0.0], 8.0, 6.0, MAX_TERRACE_DEPTH),
            TerraceSplit::AlongU
        );
        // v- edge (corners 0, 1) low, v+ edge (corners 2, 3) high.
        assert_eq!(
            terrace_decision([0.0, 0.0, 5.0, 5.0], 8.0, 6.0, MAX_TERRACE_DEPTH),
            TerraceSplit::AlongV
        );
    }

    /// Regardless of how steep, [`terrace_decision`] must stop once either
    /// the depth cap or [`MIN_TERRACE_HALF`] says to - the closed-form
    /// termination guarantee `crate::world::settlements::subdivide` makes
    /// for its own recursive split, checked here the same way.
    #[test]
    fn terracing_stops_at_the_depth_cap_and_the_minimum_half_extent() {
        let steep = [0.0, 5.0, 5.0, 0.0];
        assert_eq!(
            terrace_decision(steep, 8.0, 6.0, 0),
            TerraceSplit::None,
            "depth 0 should never split, however steep"
        );
        assert_eq!(
            terrace_decision(steep, MIN_TERRACE_HALF, 6.0, MAX_TERRACE_DEPTH),
            TerraceSplit::None,
            "a footprint already at the minimum half-extent should never split further"
        );
    }

    #[test]
    fn smoothstep_has_zero_derivative_at_both_ends_of_its_ramp() {
        let eps = 1e-4;
        assert!((smoothstep(eps) - smoothstep(0.0)) / eps < 1e-2);
        assert!((smoothstep(1.0) - smoothstep(1.0 - eps)) / eps < 1e-2);
    }
}
