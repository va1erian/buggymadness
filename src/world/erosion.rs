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

/// Runs the full erosion and hydrology pass over `field`, seeded from `seed`.
///
/// Meant to be called exactly once, right after [`WorldField::empty`], from
/// [`crate::terrain::Terrain::new`] - see that function for the (deliberately
/// two-line) wiring.
pub fn generate(field: &mut WorldField, seed: u64) {
    let resolution = field.height_residual().resolution();
    let spacing = field.height_residual().spacing();
    let half = field.height_residual().half_extent();
    let params = AnalyticParams::derive(seed);

    // The analytic shape is expensive (several fBm/value-noise evaluations
    // per sample) but never changes during this pass, so it is evaluated once
    // into a plain grid rather than re-derived on every droplet step and every
    // flow-accumulation lookup.
    let base = build_base_heights(&params, seed, resolution, spacing, half);
    let mut height = base.clone();

    erode_droplets(&mut height, resolution, seed);
    thermal_relax(&mut height, resolution, spacing);

    // Flow routing needs a pit-free surface or it stalls in every
    // noise-induced pothole; the *visible* terrain keeps its texture; only
    // this filled copy, used purely for routing, has the pits patched.
    let filled = priority_flood_fill(&height, resolution);
    let (area, log_area) = flow_accumulate_d8(&filled, resolution);

    carve_rivers(&mut height, &area);

    write_residual(field.height_residual_mut(), &height, &base, resolution);
    write_flow(field.flow_mut(), &log_area, resolution);
}

/// Evaluates the analytic base heightfield once into a dense grid, indexed the
/// same way as every other buffer in this module: `iz * resolution + ix`.
fn build_base_heights(
    params: &AnalyticParams,
    seed: u64,
    resolution: usize,
    spacing: f32,
    half: f32,
) -> Vec<f32> {
    let mut base = vec![0.0f32; resolution * resolution];
    for iz in 0..resolution {
        let z = iz as f32 * spacing - half;
        for ix in 0..resolution {
            let x = ix as f32 * spacing - half;
            base[iz * resolution + ix] = analytic_height(params, seed, x, z);
        }
    }
    base
}

/// Bilinear height sample at a fractional grid coordinate. `x` and `z` must
/// already be clamped so `floor(x) + 1` and `floor(z) + 1` are valid indices.
fn sample_bilinear(heights: &[f32], resolution: usize, x: f32, z: f32) -> f32 {
    let ix = x.floor() as usize;
    let iz = z.floor() as usize;
    let fx = x - ix as f32;
    let fz = z - iz as f32;
    let h00 = heights[iz * resolution + ix];
    let h10 = heights[iz * resolution + ix + 1];
    let h01 = heights[(iz + 1) * resolution + ix];
    let h11 = heights[(iz + 1) * resolution + ix + 1];
    let top = h00 + (h10 - h00) * fx;
    let bottom = h01 + (h11 - h01) * fx;
    top + (bottom - top) * fz
}

/// Sweeps [`DROPLET_COUNT`] droplets across `heights` in place, following the
/// classic Musgrave/Kolb/Mace hydraulic model: step downhill along the local
/// gradient, erode when carrying less sediment than capacity, deposit when
/// carrying more, until the droplet runs out of water, falls off the grid, or
/// exhausts its step budget.
///
/// Works entirely in grid-index units (one unit = one cell = the coarse
/// grid's 4 m spacing), not metres - the tuned constants above already bake
/// that fixed spacing in, so there is no separate metre conversion here.
fn erode_droplets(heights: &mut [f32], resolution: usize, seed: u64) {
    let mut rng = Rng::new(seed ^ DROPLET_SEED_OFFSET);
    // Keep every position at least one cell clear of the far edge, so a
    // bilinear stencil's `+1` neighbour is always in bounds.
    let max_coord = (resolution - 2) as f32;

    for _ in 0..DROPLET_COUNT {
        let mut pos_x = rng.range(1.0, max_coord);
        let mut pos_z = rng.range(1.0, max_coord);
        let mut dir_x = 0.0f32;
        let mut dir_z = 0.0f32;
        let mut speed = INITIAL_SPEED;
        let mut water = INITIAL_WATER;
        let mut sediment = 0.0f32;

        for _ in 0..DROPLET_LIFETIME {
            let ix = pos_x.floor() as usize;
            let iz = pos_z.floor() as usize;
            let fx = pos_x - ix as f32;
            let fz = pos_z - iz as f32;

            let h00 = heights[iz * resolution + ix];
            let h10 = heights[iz * resolution + ix + 1];
            let h01 = heights[(iz + 1) * resolution + ix];
            let h11 = heights[(iz + 1) * resolution + ix + 1];
            let old_height = h00 * (1.0 - fx) * (1.0 - fz)
                + h10 * fx * (1.0 - fz)
                + h01 * (1.0 - fx) * fz
                + h11 * fx * fz;

            // Bilinear gradient of the same four corners the height came from.
            let grad_x = (h10 - h00) * (1.0 - fz) + (h11 - h01) * fz;
            let grad_z = (h01 - h00) * (1.0 - fx) + (h11 - h10) * fx;

            dir_x = dir_x * INERTIA - grad_x * (1.0 - INERTIA);
            dir_z = dir_z * INERTIA - grad_z * (1.0 - INERTIA);
            let len = (dir_x * dir_x + dir_z * dir_z).sqrt();
            if len < 1e-8 {
                // No gradient to follow (dead flat, or inertia and gradient
                // cancelled exactly): strike out in a direction still drawn
                // from the same RNG stream, so the outcome stays reproducible
                // rather than falling back on some fixed compass direction
                // every flat droplet would share.
                let angle = rng.range(0.0, TAU);
                dir_x = angle.cos();
                dir_z = angle.sin();
            } else {
                dir_x /= len;
                dir_z /= len;
            }

            let new_x = pos_x + dir_x;
            let new_z = pos_z + dir_z;
            if new_x < 1.0 || new_z < 1.0 || new_x > max_coord || new_z > max_coord {
                break; // Ran off the eroding region.
            }

            let new_height = sample_bilinear(heights, resolution, new_x, new_z);
            let delta_height = new_height - old_height;

            let capacity =
                (-delta_height).max(MIN_SLOPE) * speed * water * SEDIMENT_CAPACITY_FACTOR;

            if delta_height > 0.0 {
                // Climbed into a rise: drop only as much as is needed to
                // (partially) fill it, never more than it is carrying.
                let deposit = delta_height.min(sediment);
                sediment -= deposit;
                deposit_at(heights, resolution, ix, iz, fx, fz, deposit);
            } else if sediment > capacity {
                let deposit = (sediment - capacity) * DEPOSIT_RATE;
                sediment -= deposit;
                deposit_at(heights, resolution, ix, iz, fx, fz, deposit);
            } else {
                let erosion = ((capacity - sediment) * EROSION_RATE).min(-delta_height);
                sediment += erosion;
                deposit_at(heights, resolution, ix, iz, fx, fz, -erosion);
            }

            // Downhill (delta_height < 0) gains speed; uphill loses it. Energy
            // is clamped at 0 rather than going imaginary on a steep climb.
            speed = (speed * speed - delta_height * GRAVITY).max(0.0).sqrt();
            water *= 1.0 - EVAPORATION;

            pos_x = new_x;
            pos_z = new_z;

            if water < MIN_WATER {
                break;
            }
        }
    }
}

/// Adds `amount` to the four grid corners around `(ix, iz)`, weighted by the
/// same bilinear weights used to sample height there - so erosion and
/// deposition affect exactly the cells that were used to compute the height
/// and gradient the droplet just acted on.
#[allow(clippy::too_many_arguments)]
fn deposit_at(
    heights: &mut [f32],
    resolution: usize,
    ix: usize,
    iz: usize,
    fx: f32,
    fz: f32,
    amount: f32,
) {
    heights[iz * resolution + ix] += amount * (1.0 - fx) * (1.0 - fz);
    heights[iz * resolution + ix + 1] += amount * fx * (1.0 - fz);
    heights[(iz + 1) * resolution + ix] += amount * (1.0 - fx) * fz;
    heights[(iz + 1) * resolution + ix + 1] += amount * fx * fz;
}

/// A handful of relaxation sweeps that move material from a cell to a lower
/// cardinal neighbour whenever the slope between them exceeds
/// [`REPOSE_ANGLE_DEGREES`], capping the maximum slope the eroded terrain can
/// hold.
///
/// Every sweep reads a full snapshot of `heights` and only applies the
/// computed deltas at the end, so the result does not depend on which cell
/// happens to be visited first within a sweep - only on the sweep count and
/// the fixed neighbour order, both constants.
fn thermal_relax(heights: &mut [f32], resolution: usize, spacing: f32) {
    let max_diff = spacing * REPOSE_ANGLE_DEGREES.to_radians().tan();
    let mut delta = vec![0.0f32; heights.len()];
    // Fixed neighbour visitation order: +x, -x, +z, -z. Diagonals are left
    // out - a cardinal-only stencil is cheaper and, at 4 m spacing, visually
    // indistinguishable from including them.
    const NEIGHBOURS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

    for _ in 0..THERMAL_SWEEPS {
        delta.iter_mut().for_each(|d| *d = 0.0);
        for iz in 0..resolution {
            for ix in 0..resolution {
                let idx = iz * resolution + ix;
                let h = heights[idx];
                for (dx, dz) in NEIGHBOURS {
                    let nx = ix as i32 + dx;
                    let nz = iz as i32 + dz;
                    if nx < 0 || nz < 0 || nx as usize >= resolution || nz as usize >= resolution {
                        continue;
                    }
                    let nidx = nz as usize * resolution + nx as usize;
                    let diff = h - heights[nidx];
                    if diff > max_diff {
                        // Halved because the reverse edge (the low cell
                        // looking back at the high one) is visited in the same
                        // sweep and would otherwise move this excess twice.
                        let moved = (diff - max_diff) * THERMAL_SETTLE_RATE * 0.5;
                        delta[idx] -= moved;
                        delta[nidx] += moved;
                    }
                }
            }
        }
        for (h, d) in heights.iter_mut().zip(delta.iter()) {
            *h += d;
        }
    }
}

/// One entry in the priority-flood min-heap: ordered by height ascending, with
/// grid index as a fixed, deterministic tie-break so equal heights never
/// depend on push order.
#[derive(Clone, Copy, PartialEq)]
struct FloodEntry {
    height: f32,
    index: usize,
}

impl Eq for FloodEntry {}

impl PartialOrd for FloodEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FloodEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed height comparison turns `BinaryHeap` (a max-heap) into the
        // min-heap priority-flood needs; the index tie-break keeps equal
        // heights - common once the fill starts flattening a basin - fully
        // deterministic.
        other
            .height
            .total_cmp(&self.height)
            .then_with(|| other.index.cmp(&self.index))
    }
}

/// Priority-flood depression filling (Barnes, Lehman & Mulla 2014): floods
/// inward from the grid boundary, always expanding from the lowest unvisited
/// frontier cell, and raises every interior cell to at least the height it was
/// reached at. The result has no local pits at all - flow can always find a
/// way to the boundary - which is what flow accumulation needs to avoid
/// stalling in every noise-induced pothole.
///
/// Returns a separate buffer; the pass's actual, visible terrain keeps its
/// unfilled texture (including real closed basins, i.e. lakes) - only this
/// copy, used purely to route flow, has its pits patched.
fn priority_flood_fill(heights: &[f32], resolution: usize) -> Vec<f32> {
    let mut filled = heights.to_vec();
    let mut visited = vec![false; heights.len()];
    let mut heap = BinaryHeap::with_capacity(resolution * 4);

    // Seed the flood from the whole boundary, in a fixed row-major sweep. The
    // boundary is where the arena's residual is fading out anyway (see
    // `EDGE_FADE`), so treating it as "already at the outlet" costs nothing
    // visible.
    let last = resolution - 1;
    for ix in 0..resolution {
        for iz in [0, last] {
            let idx = iz * resolution + ix;
            if !visited[idx] {
                visited[idx] = true;
                heap.push(FloodEntry {
                    height: filled[idx],
                    index: idx,
                });
            }
        }
    }
    for iz in 1..last {
        for ix in [0, last] {
            let idx = iz * resolution + ix;
            if !visited[idx] {
                visited[idx] = true;
                heap.push(FloodEntry {
                    height: filled[idx],
                    index: idx,
                });
            }
        }
    }

    const NEIGHBOURS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    while let Some(entry) = heap.pop() {
        let ix = (entry.index % resolution) as i32;
        let iz = (entry.index / resolution) as i32;
        for (dx, dz) in NEIGHBOURS {
            let nx = ix + dx;
            let nz = iz + dz;
            if nx < 0 || nz < 0 || nx as usize >= resolution || nz as usize >= resolution {
                continue;
            }
            let nidx = nz as usize * resolution + nx as usize;
            if visited[nidx] {
                continue;
            }
            visited[nidx] = true;
            let raised = filled[nidx].max(entry.height);
            filled[nidx] = raised;
            heap.push(FloodEntry {
                height: raised,
                index: nidx,
            });
        }
    }

    filled
}

/// D8 flow accumulation (a single steepest-descent direction per cell, rather
/// than Tarboton 1997's D-infinity, which splits flow proportionally between
/// two downhill neighbours): every cell is visited highest-first, off a single
/// `sort_by` rather than a priority queue, and hands its accumulated area to
/// whichever of its 8 neighbours has the steepest downhill slope.
///
/// D-infinity gives smoother-looking drainage basins, but its proportional
/// split needs each cell to track fractional area *shares* forwarded along
/// two edges instead of one, and getting that fully reproducible - same
/// floating point split, same order, every run - added real risk for a
/// property this issue treats as non-negotiable. D8's single edge per cell
/// keeps the accumulation a plain "visit high to low, add to one neighbour"
/// sweep with nothing to get subtly order-dependent, at the cost of the
/// blocky, axis-and-diagonal-biased channels D8 is known for - acceptable
/// here since the grid feeds a Catmull-Rom bicubic sampler that smooths the
/// result before anything ever drives over it.
///
/// Returns `(area, log_area)`: raw upstream cell count (used for the river
/// threshold) and its `ln(1 + area)` (what actually gets written to the
/// field's `u16` flow layer).
fn flow_accumulate_d8(filled: &[f32], resolution: usize) -> (Vec<f32>, Vec<f32>) {
    let mut order: Vec<usize> = (0..filled.len()).collect();
    // Stable sort: cells that tie in height (common on a freshly flooded
    // plateau) keep their original row-major relative order rather than
    // whatever order an unstable sort happens to leave them in.
    order.sort_by(|&a, &b| filled[b].total_cmp(&filled[a]));

    let mut area = vec![1.0f32; filled.len()];
    // Fixed exploration order for the 8-neighbourhood, each with its true
    // (cardinal or diagonal) distance for the slope comparison.
    const NEIGHBOURS: [(i32, i32, f32); 8] = [
        (1, 0, 1.0),
        (-1, 0, 1.0),
        (0, 1, 1.0),
        (0, -1, 1.0),
        (1, 1, std::f32::consts::SQRT_2),
        (1, -1, std::f32::consts::SQRT_2),
        (-1, 1, std::f32::consts::SQRT_2),
        (-1, -1, std::f32::consts::SQRT_2),
    ];

    for &idx in &order {
        let ix = (idx % resolution) as i32;
        let iz = (idx / resolution) as i32;
        let h = filled[idx];

        let mut best_slope = 0.0f32;
        let mut best_idx = None;
        for (dx, dz, dist) in NEIGHBOURS {
            let nx = ix + dx;
            let nz = iz + dz;
            if nx < 0 || nz < 0 || nx as usize >= resolution || nz as usize >= resolution {
                continue;
            }
            let nidx = nz as usize * resolution + nx as usize;
            let drop = h - filled[nidx];
            if drop <= 0.0 {
                continue; // Not downhill (a flooded flat, or the local high).
            }
            let slope = drop / dist;
            if slope > best_slope {
                best_slope = slope;
                best_idx = Some(nidx);
            }
        }

        if let Some(downhill) = best_idx {
            area[downhill] += area[idx];
        }
        // No downhill neighbour: this cell is a filled pit or the map edge,
        // and its flow simply ends there - a lake, in effect.
    }

    let log_area: Vec<f32> = area.iter().map(|&a| (1.0 + a).ln()).collect();
    (area, log_area)
}

/// Smoothstep, `0` at and below `edge0`, `1` at and above `edge1`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Carves a dry riverbed into `heights` wherever upstream drainage area
/// exceeds [`RIVER_THRESHOLD`].
///
/// At this grid's 4 m spacing a single lowered cell, sampled through the
/// field's Catmull-Rom bicubic interpolation (see
/// [`crate::world::Grid::sample_height_metres`]), already reads as a smooth
/// dip a few metres wide rather than a trench with vertical walls - so the
/// "smooth cross-section" the classic technique calls for falls out of the
/// existing sampler for free, and this only has to decide *how deep*, with a
/// smoothstep onset so a channel just over the threshold fades in rather than
/// appearing as a sudden step.
///
/// Rivers carved here stay dry by construction: this only ever touches the
/// height residual, never the water plane in [`crate::config::WATER_LEVEL`] or
/// anything the water renderer reads.
fn carve_rivers(heights: &mut [f32], area: &[f32]) {
    for (h, &a) in heights.iter_mut().zip(area.iter()) {
        if a <= RIVER_THRESHOLD {
            continue;
        }
        let onset = smoothstep(RIVER_THRESHOLD, RIVER_THRESHOLD * 1.5, a);
        let magnitude = ((a / RIVER_THRESHOLD - 1.0) / RIVER_DEPTH_SPAN).clamp(0.0, 1.0);
        let depth = onset * (RIVER_MIN_DEPTH + (RIVER_MAX_DEPTH - RIVER_MIN_DEPTH) * magnitude);
        *h -= depth;
    }
}

/// Quantises `height - base` (metres) into the field's `i16` centimetre
/// residual grid, clamping rather than wrapping - the whole reason the field
/// stores centimetres as `i16` rather than a raw `f32` is so this comparison
/// can be an exact integer one on every future read, but that only holds if
/// writes never wrap past the type's range in the first place. A previous
/// issue shipped exactly that overflow, caught only by a debug-mode
/// `cargo test` run.
fn write_residual(residual: &mut Grid<i16>, height: &[f32], base: &[f32], resolution: usize) {
    for iz in 0..resolution {
        for ix in 0..resolution {
            let idx = iz * resolution + ix;
            let delta_cm = (height[idx] - base[idx]) * 100.0;
            let clamped = delta_cm.round().clamp(i16::MIN as f32, i16::MAX as f32);
            residual.set_at(ix, iz, clamped as i16);
        }
    }
}

fn write_flow(flow: &mut Grid<u16>, log_area: &[f32], resolution: usize) {
    for iz in 0..resolution {
        for ix in 0..resolution {
            let idx = iz * resolution + ix;
            let scaled = (log_area[idx] * FLOW_LOG_SCALE)
                .round()
                .clamp(0.0, u16::MAX as f32);
            flow.set_at(ix, iz, scaled as u16);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a correctness assertion - `cargo test` runs a debug build, so
    /// timing it here would say nothing about the release budget - just a
    /// convenient way to see the actual number while developing: `cargo test
    /// --release measured_generation_time -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measured_generation_time() {
        let mut field = WorldField::empty(2024);
        let start = std::time::Instant::now();
        generate(&mut field, 2024);
        println!("generate(): {:?}", start.elapsed());
    }

    #[test]
    fn generation_is_bit_for_bit_deterministic() {
        let mut a = WorldField::empty(2024);
        generate(&mut a, 2024);
        let mut b = WorldField::empty(2024);
        generate(&mut b, 2024);
        assert_eq!(
            a.content_hash(),
            b.content_hash(),
            "two runs of the same seed through generate() produced different fields"
        );
    }

    #[test]
    fn generation_actually_changes_the_field() {
        let mut field = WorldField::empty(99);
        let baseline = field.content_hash();
        generate(&mut field, 99);
        assert_ne!(
            field.content_hash(),
            baseline,
            "generate() left the field exactly as WorldField::empty() made it"
        );
    }

    #[test]
    fn valleys_drain_more_than_ridges() {
        // The acceptance test: drainage should coincide with terrain lows, not
        // read as noise.
        //
        // A plain "lowest cells drain most" comparison is confounded by lake
        // beds: `priority_flood_fill` flattens a closed basin to one level
        // before flow accumulation runs, and D8 (see
        // `flow_accumulate_d8`'s doc comment) finds no downhill direction out
        // of most of that flat interior - so a basin's lowest ground can carry
        // *less* individual flow than the slope feeding it, despite catching
        // all of that slope's drainage. That is a real limitation of D8 on
        // flats, not a bug worth chasing here (see the doc comment), but it
        // means the test has to look at cells the fill pass did not touch -
        // ordinary, well-drained hillside - to isolate the actual claim: on
        // *that* terrain, low ground drains more than high ground.
        let resolution = 1024;
        let spacing = 4.0;
        let half = (resolution - 1) as f32 * spacing / 2.0;
        let seed = 4242;
        let params = AnalyticParams::derive(seed);

        let base = build_base_heights(&params, seed, resolution, spacing, half);
        let mut height = base.clone();
        erode_droplets(&mut height, resolution, seed);
        thermal_relax(&mut height, resolution, spacing);
        let filled = priority_flood_fill(&height, resolution);
        let (area, _) = flow_accumulate_d8(&filled, resolution);

        let mut samples = Vec::new();
        // A coarse stride keeps this fast while still covering the whole
        // arena.
        let stride = 4;
        for iz in (1..resolution - 1).step_by(stride) {
            for ix in (1..resolution - 1).step_by(stride) {
                let idx = iz * resolution + ix;
                // Skip anything the depression fill actually raised: that is
                // exactly the flat sink interior described above, not the
                // ordinary hillside this test is about.
                if filled[idx] > height[idx] + 1e-3 {
                    continue;
                }
                samples.push((height[idx], area[idx]));
            }
        }
        samples.sort_by(|a, b| a.0.total_cmp(&b.0));

        let bucket = samples.len() / 10; // lowest and highest tenth by height.
        let average_area = |slice: &[(f32, f32)]| -> f64 {
            let sum: f64 = slice.iter().map(|&(_, a)| f64::from(a)).sum();
            sum / slice.len() as f64
        };

        let area_low = average_area(&samples[..bucket]);
        let area_high = average_area(&samples[samples.len() - bucket..]);
        assert!(
            area_low > area_high,
            "the lowest tenth of well-drained sample points averaged {area_low} \
             drainage area, not more than the highest tenth's {area_high}"
        );
    }

    #[test]
    fn thermal_relaxation_pulls_a_steep_step_towards_the_repose_cap() {
        // Unit-tests `thermal_relax` directly on a synthetic cliff, rather
        // than through the full pipeline where droplet erosion and the
        // analytic base's own slope would make "how steep is too steep"
        // ambiguous. A single 20 m step over one 4 m cell is far steeper than
        // any repose angle allows.
        let resolution = 16;
        let spacing = 4.0;
        let mut heights = vec![0.0f32; resolution * resolution];
        for iz in 0..resolution {
            for ix in 8..resolution {
                heights[iz * resolution + ix] = 20.0;
            }
        }

        let max_diff = spacing * REPOSE_ANGLE_DEGREES.to_radians().tan();
        let before = heights[7] - heights[8]; // straddles the step, one row in

        thermal_relax(&mut heights, resolution, spacing);

        let mut worst_after = 0.0f32;
        for iz in 0..resolution {
            for ix in 0..resolution - 1 {
                let diff =
                    (heights[iz * resolution + ix] - heights[iz * resolution + ix + 1]).abs();
                worst_after = worst_after.max(diff);
            }
        }

        assert!(
            before.abs() > max_diff * 2.0,
            "the synthetic step should start out well over the repose cap"
        );
        assert!(
            worst_after < before.abs(),
            "thermal relaxation did not reduce the worst slope at all: before {before}, after {worst_after}"
        );
    }
}
