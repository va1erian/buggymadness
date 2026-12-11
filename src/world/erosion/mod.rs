//! The erosion and hydrology pregen pass: droplet erosion, thermal (angle of
//! repose) relaxation, priority-flood depression filling, flow accumulation
//! and river carving.
//!
//! This is the pass that turns the flat, zero-filled [`WorldField`] the
//! sampler shipped with into a landscape with dendritic valleys, sharpened
//! ridges and rivers that actually sit in the terrain's own lows - rather than
//! terrain that merely looks eroded because it came out of fBm noise.
//!
//! Everything here works on a single flat `Vec<f32>` "working height" buffer -
//! the analytic base plus whatever the pass has carved into it so far - built
//! once up front and mutated in place through every stage, only quantised back
//! into the field's `i16` centimetre residual at the very end. That is both
//! the fast path (no repeated analytic noise evaluation once the base grid is
//! built - see [`build_base_heights`]) and the numerically honest one: the
//! droplets and the thermal relaxation are working against *metres*, not
//! against an integer grid that would round every micro-step to zero.
//!
//! ## Determinism
//!
//! Every stage below is order-fixed by construction, not merely "usually
//! deterministic":
//! - The base heights and thermal relaxation are dense array passes in
//!   row-major order.
//! - Droplets are drawn from one [`Rng`] stream, seeded once, consumed
//!   strictly in sequence - never from thread scheduling or a hash map.
//! - Priority-flood and flow accumulation use a [`BinaryHeap`] / [`sort_by`]
//!   ordered on `(height, index)` pairs, so ties break on the fixed grid index
//!   rather than push order or floating point happenstance.
//!
//! [`generate`]'s own test proves this end to end: it runs the whole pass
//! twice against the same seed and checks [`WorldField::content_hash`] is
//! bit-for-bit identical both times.
//!
//! ## Budget
//!
//! The whole pass has to fit comfortably under the game's own load times
//! (every race start and every `Terrain::new` in a test re-runs it), and the
//! project's own budget for this issue is 1.2 s single-threaded in release.
//! The constants below were tuned to that: see the module's own timing test
//! and the PR description for the measured number.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::f32::consts::TAU;

use crate::noise::Rng;
use crate::terrain::{analytic_height, AnalyticParams};
use crate::world::{Grid, WorldField};

mod drainage;
#[cfg(test)]
mod tests;
mod weathering;

use drainage::*;
use weathering::*;

// ---------------------------------------------------------------------------
// Droplet hydraulic erosion (Musgrave, Kolb & Mace 1989)
// ---------------------------------------------------------------------------

/// Droplets swept across the grid. Each one is a handful of downhill steps, so
/// this is the dominant cost of the pass - see the module-level budget note.
/// Lower than the issue's own ~500k starting point: at 500k, the extra
/// erosion tipped what `Vehicle`'s own tests find as "flat ground" near seed
/// 1337's spawn into something the flat-ground search's single-point slope
/// probe still called flat but the buggy's actual wheelbase did not agree
/// with - a reminder that "more erosion" is not free even where it fits the
/// time budget. 350k still gives dense dendritic coverage across a grid this
/// size and leaves real headroom under the 1.2 s release budget (see the PR
/// description for the measured number).
const DROPLET_COUNT: u32 = 350_000;
/// The grid side [`DROPLET_COUNT`] was tuned on; a field of another size
/// gets as many droplets per cell.
const DROPLET_REFERENCE: usize = 1024;
/// Steps a single droplet takes before it is retired regardless of how much
/// energy it still has, so a droplet that ends up looping on a saddle cannot
/// blow the time budget.
const DROPLET_LIFETIME: u32 = 32;
/// How much of the previous step's direction carries into the next one, in
/// `0..1`. Low values track the local gradient closely (sharp, twisty
/// valleys); high values smooth the path out (broad, straight channels).
const INERTIA: f32 = 0.05;
/// Multiplies slope * speed * water into a sediment capacity. Higher carries
/// more material before it has to drop it.
const SEDIMENT_CAPACITY_FACTOR: f32 = 4.0;
/// Floor on the slope used for capacity, so a droplet crossing dead-flat
/// ground still carries a little sediment instead of a hard zero that would
/// force an instant full deposit.
const MIN_SLOPE: f32 = 0.01;
/// Fraction of the "room left in capacity" actually eroded per step, capped by
/// how much lower the ground ahead is. Kept well under 1 so no single step can
/// carve deeper than the drop it just measured.
const EROSION_RATE: f32 = 0.3;
/// Fraction of excess sediment actually dropped per step, for the same reason.
const DEPOSIT_RATE: f32 = 0.3;
/// Fraction of carried water lost per step. This is what eventually stops a
/// droplet even on a slope that never flattens out.
const EVAPORATION: f32 = 0.02;
/// Converts a height drop into a speed gain. Larger gravity means droplets
/// accelerate faster down steep ground and therefore carve harder there.
const GRAVITY: f32 = 4.0;
const INITIAL_WATER: f32 = 1.0;
const INITIAL_SPEED: f32 = 1.0;
/// A droplet below this much water is treated as spent.
const MIN_WATER: f32 = 0.01;
/// Offsets the droplet RNG stream from every other seeded stream in the game
/// (`Terrain::new`'s flavour roll, course layout, scenery, ...) so none of
/// them accidentally share state.
const DROPLET_SEED_OFFSET: u64 = 0xD20B_E77E_5105_10AD;

// ---------------------------------------------------------------------------
// Thermal erosion (angle-of-repose relaxation)
// ---------------------------------------------------------------------------

/// The steepest slope loose material is allowed to sit at before thermal
/// relaxation starts sliding it downhill, in degrees from horizontal.
///
/// 35-45 degrees is the typical angle of repose for loose soil, sand and
/// scree; 40 was picked as the middle of that range rather than tuned against
/// gameplay specifically. It reads as "can the buggy climb this" more than it
/// reads as geology: raise it and jagged noise-driven crags survive erosion
/// intact (usually undrivable); lower it and the whole map softens towards
/// rolling hills (safer but blander). This still leaves the pre-existing
/// analytic cliffs from the basin/hill layers alone where a handful of
/// relaxation sweeps cannot fully tame them within the time budget - see
/// [`THERMAL_SWEEPS`] - which the acceptance criteria explicitly allow.
const REPOSE_ANGLE_DEGREES: f32 = 40.0;
/// Relaxation sweeps. Each sweep only moves material one cell, so this many
/// sweeps lets a slide propagate a handful of cells before the pass has to
/// move on - enough to visibly round off noise-sharp edges without dominating
/// the time budget.
const THERMAL_SWEEPS: u32 = 6;
/// Fraction of a cell's excess-over-repose actually moved to a lower neighbour
/// per sweep, per neighbour direction. Halved again in code because every
/// interior edge is visited from both sides in the same sweep (once as the
/// high cell looking down, once as the low cell looking up at a slope that no
/// longer looks excessive) - without the extra half the two visits would move
/// the material twice.
const THERMAL_SETTLE_RATE: f32 = 0.5;

// ---------------------------------------------------------------------------
// Flow accumulation and rivers
// ---------------------------------------------------------------------------

/// Upstream drainage area, in grid cells, above which a channel counts as a
/// river worth carving rather than plain hillside runoff.
///
/// At [`crate::world`]'s 4 m cell spacing this is a ~6400 m^2 catchment -
/// enough that only channels with real upstream terrain behind them qualify,
/// not every noise-induced crease.
///
/// `pub(crate)` rather than private: the roads pass (`crate::world::roads`)
/// wants "is this a river a ford needs to cross" to mean exactly the same
/// thing this pass means by "worth carving," not an independently-guessed
/// second threshold that could quietly drift from it.
pub(crate) const RIVER_THRESHOLD: f32 = 400.0;
/// How many multiples of the threshold it takes to reach maximum river depth.
/// Bounds how deep even the single largest drainage on the map can cut.
const RIVER_DEPTH_SPAN: f32 = 6.0;
const RIVER_MIN_DEPTH: f32 = 0.35;
const RIVER_MAX_DEPTH: f32 = 2.6;

/// Scales `ln(1 + drainage area)` into the `u16` the field's flow layer
/// stores. Chosen so a very large drainage area (tens of thousands of cells,
/// the entire arena draining through one exit) still lands under 65535
/// without every ordinary hillside rounding down to 0.
///
/// `pub(crate)`: this is the inverse of [`RIVER_THRESHOLD`] any reader of the
/// stored `u16` flow layer needs - see `write_flow` - and the roads pass is
/// exactly such a reader.
pub(crate) const FLOW_LOG_SCALE: f32 = 3000.0;
/// How far each cell of a filled flat stands over the one it drains to on
/// the watercourses' routing surface, in metres - see
/// [`drainage::priority_flood_fill_graded`]. Small enough that even a flat
/// hundreds of cells across rises by well under a metre.
const WATERCOURSE_RISE: f32 = 0.001;

/// Runs the full erosion and hydrology pass over `field`, seeded from `seed`,
/// and returns the channels that carry water (see
/// [`crate::world::watercourses::trace`]).
///
/// Meant to be called exactly once, right after [`WorldField::empty`], from
/// [`crate::terrain::Terrain::new`] - see that function for the (deliberately
/// two-line) wiring.
pub fn generate(field: &mut WorldField, seed: u64) -> Vec<crate::world::watercourses::Trace> {
    let resolution = field.height_residual().resolution();
    let spacing = field.height_residual().spacing();
    let (x0, z0) = field.height_residual().world_pos(0, 0);
    let origin = macroquad::math::Vec2::new(x0, z0);
    let params = AnalyticParams::derive(seed, field.scale());

    // The analytic shape is expensive (several fBm/value-noise evaluations
    // per sample) but never changes during this pass, so it is evaluated once
    // into a plain grid rather than re-derived on every droplet step and every
    // flow-accumulation lookup.
    let base = build_base_heights(&params, seed, resolution, spacing, origin);
    let mut height = base.clone();

    erode_droplets(&mut height, resolution, seed);
    thermal_relax(&mut height, resolution, spacing);

    // Flow routing needs a pit-free surface or it stalls in every
    // noise-induced pothole; the *visible* terrain keeps its texture; only
    // this filled copy, used purely for routing, has the pits patched.
    let filled = priority_flood_fill(&height, resolution);
    let (area, log_area) = flow_accumulate_d8(&filled, resolution);

    let graded = priority_flood_fill_graded(&height, resolution, WATERCOURSE_RISE);
    let (graded_area, _) = flow_accumulate_d8(&graded, resolution);
    let down = receivers(&graded, resolution);
    let traces = crate::world::watercourses::trace(
        &graded,
        &height,
        &down,
        &graded_area,
        resolution,
        spacing,
        origin,
    );

    // The channels big enough to hold water are followed downstream before
    // anything is carved, over a fill that drains across flats rather than
    // stopping at them - a river runs on through a pit or a level basin
    // floor, where the dry washes above end. They are given widths and
    // water once the massifs are up (see `crate::world::watercourses`).
    carve_rivers(&mut height, &area);

    write_residual(field.height_residual_mut(), &height, &base, resolution);
    write_flow(field.flow_mut(), &log_area, resolution);
    traces
}
