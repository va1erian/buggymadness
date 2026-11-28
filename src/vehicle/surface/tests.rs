//! Tests for how tarmac, dirt and open ground drive.

use super::*;
use crate::config::PHYSICS_DT;
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::vehicle::{heading_towards, Controls, Vehicle};
use crate::world::road_geometry::{DIRT_FLAT, ROAD_FLAT};
use macroquad::math::Vec2;

#[test]
fn dirt_grips_and_rolls_between_tarmac_and_open_ground() {
    let (tarmac, dirt, open) = (ROAD_FLAT, DIRT_FLAT, 0);
    assert!(grip_scale_for_surface(tarmac) > grip_scale_for_surface(dirt));
    assert!(grip_scale_for_surface(dirt) > grip_scale_for_surface(open));
    assert!(
        rolling_resistance_scale_for_surface(tarmac) < rolling_resistance_scale_for_surface(dirt)
    );
    assert!(
        rolling_resistance_scale_for_surface(dirt) < rolling_resistance_scale_for_surface(open)
    );
}

#[test]
fn only_dirt_is_bumpy() {
    for class in 0..=u8::MAX {
        let dirt = road_geometry::pavement(class) == Some(Pavement::Dirt);
        assert_eq!(bumpiness_for_surface(class) > 0.0, dirt, "class {class}");
    }
}

#[test]
fn bumps_stay_in_range_and_actually_vary() {
    let samples: Vec<f32> = (0..2000)
        .map(|i| bump_height(i as f32 * 0.37, i as f32 * -0.21))
        .collect();
    assert!(samples.iter().all(|h| (-1.0..=1.0).contains(h)));
    let (lo, hi) = samples
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &h| (lo.min(h), hi.max(h)));
    assert!(hi - lo > 0.6, "bumps span only {lo}..{hi}");
}

/// A seed whose race circuit has both tarmac and dirt on it.
const SEED: u64 = 1;

/// The start of a straight-ish run of at least `run` circuit stations, all on
/// `pavement`, and the heading along it.
fn stretch(terrain: &Terrain, pavement: Pavement, run: usize) -> (Vec2, f32) {
    let stations = terrain.race_circuit().expect("this seed has a circuit");
    let on = |p: Vec2| road_geometry::pavement(terrain.surface_class(p.x, p.y)) == Some(pavement);
    for i in 0..stations.len().saturating_sub(run) {
        let window = &stations[i..i + run];
        let along = window[run - 1] - window[0];
        let path: f32 = window.windows(2).map(|w| w[0].distance(w[1])).sum();
        // Straight enough that a buggy with the wheel held still stays on it.
        if window.iter().all(|&p| on(p)) && along.length() > path * 0.98 {
            return (window[0], heading_towards(along.x, along.y));
        }
    }
    panic!("no straight run of {pavement:?} on this circuit");
}

/// How much the suspension works over a short drive from `start`: the summed
/// change in every grounded wheel's compression, per metre travelled.
fn shaking(terrain: &Terrain, (start, heading): (Vec2, f32)) -> f32 {
    let tuning = Tuning::default();
    let mut vehicle = Vehicle::new(Vec3::ZERO, 0.0);
    vehicle.place(terrain, start, heading);
    for _ in 0..(0.8 / PHYSICS_DT) as u32 {
        vehicle.step(terrain, &tuning, Controls::default(), PHYSICS_DT);
    }
    vehicle.vel = vehicle.forward() * 14.0;
    let controls = Controls {
        throttle: 0.4,
        ..Controls::default()
    };
    let from = vehicle.pos;
    let mut previous: Vec<f32> = vehicle.wheels.iter().map(|w| w.compression).collect();
    let mut work = 0.0;
    for _ in 0..(1.2 / PHYSICS_DT) as u32 {
        vehicle.step(terrain, &tuning, controls, PHYSICS_DT);
        for (wheel, last) in vehicle.wheels.iter().zip(previous.iter_mut()) {
            if wheel.grounded {
                work += (wheel.compression - *last).abs();
            }
            *last = wheel.compression;
        }
    }
    work / vehicle.pos.distance(from).max(1.0)
}

#[test]
fn a_dirt_road_shakes_the_buggy_more_than_tarmac() {
    let terrain = Terrain::new(SEED);
    let tarmac = shaking(&terrain, stretch(&terrain, Pavement::Tarmac, 10));
    let dirt = shaking(&terrain, stretch(&terrain, Pavement::Dirt, 10));
    assert!(
        dirt > tarmac * 2.0,
        "dirt works the suspension {dirt:.4}/m against tarmac's {tarmac:.4}/m"
    );
}

#[test]
fn network_roads_are_dirt_and_the_circuit_is_mostly_tarmac() {
    let terrain = Terrain::new(SEED);
    let pavement_at = |p: Vec2| road_geometry::pavement(terrain.surface_class(p.x, p.y));
    let circuit = terrain.race_circuit().expect("this seed has a circuit");
    let tarmac = circuit
        .iter()
        .filter(|&&p| pavement_at(p) == Some(Pavement::Tarmac))
        .count();
    let dirt = circuit
        .iter()
        .filter(|&&p| pavement_at(p) == Some(Pavement::Dirt))
        .count();
    assert!(dirt > 0, "the circuit has no dirt sector");
    assert!(
        tarmac > dirt,
        "the circuit is mostly dirt: {tarmac} tarmac, {dirt} dirt"
    );

    // Network roads, away from where they meet the circuit.
    let network = &terrain.road_centrelines()[1..];
    assert!(!network.is_empty(), "this seed has no network roads");
    for line in network {
        let mid = line[line.len() / 2];
        assert_eq!(
            pavement_at(mid),
            Some(Pavement::Dirt),
            "network road at {mid}"
        );
    }
}

/// Bumps grow in and die away over [`BUMP_EASE_TIME`] rather than switching
/// on in one step, so crossing onto dirt never raises the ground under a
/// wheel by more than a few millimetres a tick.
#[test]
fn bumps_ease_in_and_out_rather_than_switching() {
    let full = bumpiness_for_surface(DIRT_FLAT);
    let mut bumps = 0.0;
    let mut steps = 0;
    while bumps < full {
        let next = ease_bumpiness(bumps, DIRT_FLAT, PHYSICS_DT);
        assert!(
            next - bumps <= 0.003,
            "bumps grew {} m in one step",
            next - bumps
        );
        bumps = next;
        steps += 1;
    }
    let seconds = steps as f32 * PHYSICS_DT;
    assert!((seconds - BUMP_EASE_TIME).abs() < 0.01, "took {seconds} s");
    for _ in 0..steps {
        bumps = ease_bumpiness(bumps, ROAD_FLAT, PHYSICS_DT);
    }
    assert!(
        bumps.abs() < 1e-4,
        "bumps never died away on tarmac: {bumps}"
    );
}
