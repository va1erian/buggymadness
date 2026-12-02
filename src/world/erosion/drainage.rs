//! Depression filling, flow accumulation, river carving and writing the field.

use super::*;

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
pub(super) fn priority_flood_fill(heights: &[f32], resolution: usize) -> Vec<f32> {
    priority_flood_fill_graded(heights, resolution, 0.0)
}

/// [`priority_flood_fill`], but every cell the flood raises (or reaches on
/// a flat) is left `rise` metres above the cell it was reached from rather
/// than level with it (Barnes, Lehman & Mulla 2014's epsilon variant). A
/// filled pit or a flat then slopes, however slightly, towards the way out
/// the flood found, so D8 drains across it instead of stopping dead at its
/// edge - which on this terrain otherwise held every catchment to a square
/// kilometre's few hundredths.
pub(super) fn priority_flood_fill_graded(
    heights: &[f32],
    resolution: usize,
    rise: f32,
) -> Vec<f32> {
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
            let raised = if filled[nidx] <= entry.height {
                entry.height + rise
            } else {
                filled[nidx]
            };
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
pub(super) fn flow_accumulate_d8(filled: &[f32], resolution: usize) -> (Vec<f32>, Vec<f32>) {
    let mut order: Vec<usize> = (0..filled.len()).collect();
    // Stable sort: cells that tie in height (common on a freshly flooded
    // plateau) keep their original row-major relative order rather than
    // whatever order an unstable sort happens to leave them in.
    order.sort_by(|&a, &b| filled[b].total_cmp(&filled[a]));

    let mut area = vec![1.0f32; filled.len()];
    for &idx in &order {
        // No downhill neighbour: this cell is a filled pit or the map edge,
        // and its flow simply ends there - a lake, in effect.
        if let Some(downhill) = receiver(filled, resolution, idx) {
            area[downhill] += area[idx];
        }
    }

    let log_area: Vec<f32> = area.iter().map(|&a| (1.0 + a).ln()).collect();
    (area, log_area)
}

/// The D8 receiver of cell `idx`: whichever of its 8 neighbours has the
/// steepest strictly downhill slope over `filled`, in a fixed exploration
/// order so ties always break the same way. `None` on a flat or at a pit.
pub(super) fn receiver(filled: &[f32], resolution: usize, idx: usize) -> Option<usize> {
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
    best_idx
}

/// Every cell's D8 [`receiver`], `u32::MAX` where it has none - what the
/// watercourse tracer follows downstream.
pub(super) fn receivers(filled: &[f32], resolution: usize) -> Vec<u32> {
    (0..filled.len())
        .map(|idx| receiver(filled, resolution, idx).map_or(u32::MAX, |r| r as u32))
        .collect()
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
/// The washes carved here stay dry: this only ever touches the height
/// residual. The biggest channels are given water of their own, at their own
/// height, by [`crate::world::watercourses`].
pub(super) fn carve_rivers(heights: &mut [f32], area: &[f32]) {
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
pub(super) fn write_residual(
    residual: &mut Grid<i16>,
    height: &[f32],
    base: &[f32],
    resolution: usize,
) {
    for iz in 0..resolution {
        for ix in 0..resolution {
            let idx = iz * resolution + ix;
            let delta_cm = (height[idx] - base[idx]) * 100.0;
            let clamped = delta_cm.round().clamp(i16::MIN as f32, i16::MAX as f32);
            residual.set_at(ix, iz, clamped as i16);
        }
    }
}

pub(super) fn write_flow(flow: &mut Grid<u16>, log_area: &[f32], resolution: usize) {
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
