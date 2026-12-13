//! Tests for the buggy simulation: shared helpers, then one module per theme.

use super::*;

mod basics;
mod human;

/// Simulates `seconds` of real time at the fixed physics rate.
fn run(vehicle: &mut Vehicle, terrain: &Terrain, controls: Controls, seconds: f32) {
    let tuning = Tuning::default();
    for _ in 0..(seconds / PHYSICS_DT) as u32 {
        vehicle.step(terrain, &tuning, controls, PHYSICS_DT);
    }
}

/// Finds flat, dry ground, so the handling tests are not secretly testing
/// what happens on a cliff.
fn flat_ground(terrain: &Terrain) -> (f32, f32) {
    for step in 0..600 {
        let angle = step as f32 * 2.4;
        let radius = step as f32 * 2.0;
        let (x, z) = (angle.sin() * radius, angle.cos() * radius);
        // Steepness is 1 - normal.y, so it is far more sensitive than it
        // looks: 0.04 is already a 16 degree slope, which a buggy in neutral
        // will happily roll down. This is about 5 degrees.
        if terrain.height(x, z) > WATER_LEVEL + 6.0 && terrain.steepness(x, z) < 0.004 {
            return (x, z);
        }
    }
    panic!("no flat ground on this seed");
}

/// Finds somewhere on `terrain` with at least `depth` metres of water over
/// it, so the water tests operate on real generated geometry rather than a
/// contrived heightfield.
fn deep_water(terrain: &Terrain, depth: f32) -> (f32, f32) {
    for step in 0..400 {
        // Walk outwards on a coarse spiral; every seed has lakes somewhere.
        let angle = step as f32 * 2.4;
        let radius = step as f32 * 3.0;
        let (x, z) = (angle.sin() * radius, angle.cos() * radius);
        if terrain.height(x, z) < WATER_LEVEL - depth {
            return (x, z);
        }
    }
    panic!("no water deep enough on this seed");
}

/// Runs with a modified tuning, so the plumbing itself is under test.
fn run_with(
    vehicle: &mut Vehicle,
    terrain: &Terrain,
    tuning: &Tuning,
    controls: Controls,
    seconds: f32,
) {
    for _ in 0..(seconds / PHYSICS_DT) as u32 {
        vehicle.step(terrain, tuning, controls, PHYSICS_DT);
    }
}
