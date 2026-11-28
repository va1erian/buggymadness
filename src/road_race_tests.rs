//! Checks that the autopilot can lap a road race course.

use macroquad::prelude::*;

use crate::ai::autopilot;
use crate::config::PHYSICS_DT;
use crate::course::{Course, Mode};
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::vehicle::Vehicle;

/// Drives a road course with the autopilot alone and reports how far it
/// got, in checkpoints, and how many times it needed rescuing.
fn drive_lap(seed: u64, seconds: f32) -> (usize, usize, usize, f32) {
    let terrain = Terrain::new(seed);
    let tuning = Tuning::default();
    let mut course = Course::generate_for(Mode::Road, seed, &terrain);
    assert_eq!(course.mode, Mode::Road);
    let mut vehicle = Vehicle::new(course.start, course.start_heading);

    let mut recoveries = 0;
    let mut clock = 0.0;
    while clock < seconds && !course.finished() {
        let controls = autopilot(&vehicle, &course, &terrain);
        vehicle.step(&terrain, &tuning, controls, PHYSICS_DT);
        if vehicle.recovered {
            recoveries += 1;
        }
        clock += PHYSICS_DT;
        course.update(vehicle.pos, clock);
    }
    (course.next, course.flags.len(), recoveries, clock)
}

/// The autopilot has to complete a road race lap. Every seed now races on
/// a purpose-built circuit (see `world::circuit`), so these are just three
/// different ones; a lap of 3-4 km takes the autopilot about three
/// minutes.
#[test]
fn the_autopilot_can_lap_the_road() {
    for seed in [42, 4, 8] {
        let (taken, total, recoveries, clock) = drive_lap(seed, 300.0);
        assert_eq!(
            taken, total,
            "seed {seed}: only {taken}/{total} checkpoints in {clock:.0}s"
        );
        // A stray tumble is tolerated; being rescued again and again is
        // the car stuck, which is what this is here to catch.
        assert!(
            recoveries <= 2,
            "seed {seed}: needed rescuing {recoveries} times"
        );
    }
}
