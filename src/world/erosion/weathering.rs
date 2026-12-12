//! Droplet hydraulic erosion and thermal relaxation over the dense height grid.

use super::*;

/// Evaluates the analytic base heightfield once into a dense grid, indexed the
/// same way as every other buffer in this module: `iz * resolution + ix`.
pub(super) fn build_base_heights(
    params: &AnalyticParams,
    seed: u64,
    resolution: usize,
    spacing: f32,
    origin: macroquad::math::Vec2,
) -> Vec<f32> {
    let mut base = vec![0.0f32; resolution * resolution];
    for iz in 0..resolution {
        let z = origin.y + iz as f32 * spacing;
        for ix in 0..resolution {
            let x = origin.x + ix as f32 * spacing;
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
pub(super) fn erode_droplets(heights: &mut [f32], resolution: usize, seed: u64) {
    let mut rng = Rng::new(seed ^ DROPLET_SEED_OFFSET);
    // Keep every position at least one cell clear of the far edge, so a
    // bilinear stencil's `+1` neighbour is always in bounds.
    let max_coord = (resolution - 2) as f32;

    // As many droplets per cell as the full-size grid was tuned with, so a
    // smaller field erodes just as deep.
    let droplets = (DROPLET_COUNT as f64 * (resolution * resolution) as f64
        / (DROPLET_REFERENCE * DROPLET_REFERENCE) as f64)
        .round() as u32;
    for _ in 0..droplets {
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
pub(super) fn thermal_relax(heights: &mut [f32], resolution: usize, spacing: f32) {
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
