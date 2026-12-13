//! Tests for the car as a human drives it: hard corners, crooked landings, no air control.

use super::*;
use crate::vehicle::surface::max_grip_scale;

mod slides;

/// Seed the arena tests drive on.
const SEED: u64 = 4;

/// The levelest dry patch of ground `RADIUS` metres across that a spiral
/// search turns up, so a car thrown around on it is testing the car and not
/// the hill it met.
fn arena(terrain: &Terrain) -> Vec3 {
    const RADIUS: f32 = 50.0;
    let mut best: Option<(f32, Vec3)> = None;
    for step in 0..3000 {
        let angle = step as f32 * 2.4;
        let radius = step as f32 * 2.0;
        let (x, z) = (angle.sin() * radius, angle.cos() * radius);
        let centre = terrain.height(x, z);
        if centre < WATER_LEVEL + 6.0 {
            continue;
        }
        let mut worst = 0.0f32;
        for i in 0..12 {
            let a = i as f32 * std::f32::consts::TAU / 12.0;
            for r in [0.5, 1.0] {
                let (px, pz) = (x + a.sin() * RADIUS * r, z + a.cos() * RADIUS * r);
                worst = worst.max((terrain.height(px, pz) - centre).abs());
            }
        }
        if best.is_none_or(|(least, _)| worst < least) {
            best = Some((worst, Vec3::new(x, centre, z)));
        }
        if worst < 0.5 {
            break;
        }
    }
    let (worst, spot) = best.expect("no dry ground");
    assert!(worst < 4.0, "no level arena: the best is {worst:.1} m out");
    spot
}

/// The tuning for driving on tarmac, the grippiest surface there is: the
/// wheels scale `tyre_grip` by the surface class, so the arena (open ground,
/// scale 1) stands in for it by scaling the base value up instead.
fn grippiest() -> Tuning {
    let base = Tuning::default();
    Tuning {
        tyre_grip: base.tyre_grip * max_grip_scale(),
        ..base
    }
}

/// What a drive did to the car: the lowest `up.y` it reached and whether it
/// ever had to be recovered.
struct Outcome {
    min_up: f32,
    recovered: bool,
}

/// Throws a car at `speed` over the arena and runs `plan(t)` as the controls
/// for `seconds`.
fn drive(speed: f32, seconds: f32, plan: impl Fn(f32) -> Controls) -> Outcome {
    let terrain = Terrain::new(SEED);
    let centre = arena(&terrain);
    let tuning = grippiest();
    let mut vehicle = Vehicle::new(centre + Vec3::Y * 1.2, 0.0);
    for _ in 0..(1.5 / PHYSICS_DT) as u32 {
        vehicle.step(&terrain, &tuning, Controls::default(), PHYSICS_DT);
    }
    vehicle.vel = vehicle.forward() * speed;
    let (mut min_up, mut recovered) = (1.0f32, false);
    for n in 0..(seconds / PHYSICS_DT) as u32 {
        let controls = plan(n as f32 * PHYSICS_DT);
        vehicle.step(&terrain, &tuning, controls, PHYSICS_DT);
        min_up = min_up.min(vehicle.up().y);
        recovered |= vehicle.recovered;
    }
    Outcome { min_up, recovered }
}

/// `None` if the drive stayed above `floor` (the lowest `up.y` allowed: 0.8 is
/// 37 degrees of lean, 0.7 is 46) and was never recovered, else what went wrong.
fn tipped(what: String, outcome: &Outcome, floor: f32) -> Option<String> {
    (outcome.min_up <= floor || outcome.recovered).then(|| {
        format!(
            "{what}: up.y fell to {:.2}, recovered: {}",
            outcome.min_up, outcome.recovered
        )
    })
}

fn assert_none_tipped(failures: Vec<String>) {
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Full lock held at speed, whichever way, on or off the throttle, with the
/// handbrake: the car may spin and slide, but it does not tip.
#[test]
fn full_lock_at_speed_never_tips_the_car() {
    let mut failures = Vec::new();
    for speed in [20.0, 35.0, 44.0] {
        for steer in [1.0, -1.0] {
            // Braking is held only until the car has all but stopped: held
            // longer it starts to reverse, which is not what is under test.
            for (what, throttle, handbrake, brake_for) in [
                ("on the throttle", 1.0, false, 6.0),
                ("lifting off", 0.0, false, 6.0),
                ("braking", -1.0, false, 1.5),
                ("with the handbrake", 0.5, true, 3.0),
            ] {
                let outcome = drive(speed, 6.0, |t| Controls {
                    throttle: if t < brake_for { throttle } else { 0.0 },
                    steer,
                    handbrake: handbrake && t < brake_for,
                    ..Default::default()
                });
                failures.extend(tipped(
                    format!("full lock {steer} at {speed} m/s {what}"),
                    &outcome,
                    0.8,
                ));
            }
        }
    }
    assert_none_tipped(failures);
}

/// Throttle then lift mid-corner, and a left-right flick: the cases that
/// load one side and then slam the weight across.
#[test]
fn flicks_and_lifts_in_a_corner_never_tip_the_car() {
    let mut failures = Vec::new();
    for speed in [25.0, 38.0] {
        for steer in [1.0, -1.0] {
            let lift = drive(speed, 6.0, |t| Controls {
                throttle: if t < 2.0 { 1.0 } else { 0.0 },
                steer,
                ..Default::default()
            });
            failures.extend(tipped(
                format!("lift in a corner {steer} at {speed} m/s"),
                &lift,
                0.7,
            ));
        }
        for period in [0.4, 0.6, 0.9, 1.3] {
            let flick = drive(speed, 8.0, |t| Controls {
                throttle: 1.0,
                steer: if ((t / period) as u32).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                },
                ..Default::default()
            });
            failures.extend(tipped(
                format!("flicking every {period} s at {speed} m/s"),
                &flick,
                0.7,
            ));
        }
    }
    assert_none_tipped(failures);
}

/// Dropped from a couple of metres with a crooked attitude and forward speed,
/// a car lands on its wheels and drives off.
#[test]
fn a_crooked_landing_ends_upright() {
    let terrain = Terrain::new(SEED);
    let (x, z) = flat_ground(&terrain);
    let centre = Vec3::new(x, terrain.height(x, z), z);
    let tuning = Tuning::default();
    let mut failures = Vec::new();
    for (roll, pitch, yaw) in [
        (0.4, 0.0, 0.0),
        (-0.4, 0.0, 0.0),
        (0.0, 0.35, 0.0),
        (0.0, -0.35, 0.0),
        (0.3, 0.25, 0.4),
        (-0.3, -0.25, -0.4),
        (0.5, 0.0, 0.0),
    ] {
        for speed in [0.0, 20.0, 35.0] {
            let mut vehicle = Vehicle::new(centre + Vec3::Y * 2.5, 0.0);
            vehicle.rot = Quat::from_euler(macroquad::math::EulerRot::YXZ, yaw, pitch, roll);
            vehicle.vel = vehicle.forward() * speed;
            let (mut recovered, mut lowest) = (false, 1.0f32);
            for n in 0..(5.0 / PHYSICS_DT) as u32 {
                vehicle.step(&terrain, &tuning, Controls::default(), PHYSICS_DT);
                recovered |= vehicle.recovered;
                // Once it has landed, it must not tip over on its way to rest.
                if n as f32 * PHYSICS_DT > 1.0 {
                    lowest = lowest.min(vehicle.up().y);
                }
            }
            if lowest <= 0.25 || vehicle.up().y <= 0.9 || recovered {
                failures.push(format!(
                    "roll {roll} pitch {pitch} yaw {yaw} at {speed} m/s: up.y fell to \
                     {lowest:.2} and ended at {:.2}, recovered: {recovered}",
                    vehicle.up().y,
                ));
            }
        }
    }
    assert_none_tipped(failures);
}

/// Dropped from a height, the suspension takes the landing in one motion
/// rather than pogoing: the body rebounds at most once.
#[test]
fn the_suspension_settles_after_a_drop() {
    let terrain = Terrain::new(SEED);
    let (x, z) = flat_ground(&terrain);
    let centre = Vec3::new(x, terrain.height(x, z), z);
    let tuning = Tuning::default();
    let mut vehicle = Vehicle::new(centre + Vec3::Y * 2.2, 0.0);
    let (mut landed, mut bounces, mut rising) = (false, 0, false);
    let mut settled_at = None;
    for n in 0..(4.0 / PHYSICS_DT) as u32 {
        vehicle.step(&terrain, &tuning, Controls::default(), PHYSICS_DT);
        landed |= vehicle.grounded_wheels() > 0;
        if !landed {
            continue;
        }
        // Count each time the body starts rising again after sinking.
        if vehicle.vel.y > 0.25 && !rising {
            rising = true;
            bounces += 1;
        } else if vehicle.vel.y < -0.25 {
            rising = false;
        }
        if vehicle.vel.length() < 0.15 && settled_at.is_none() {
            settled_at = Some(n as f32 * PHYSICS_DT);
        }
    }
    assert!(
        bounces <= 2,
        "the body bounced {bounces} times after the drop"
    );
    assert!(
        settled_at.is_some_and(|t| t < 3.5),
        "the body had not come to rest after 4 s"
    );
}

/// No driver input does anything in the air: with and without every control
/// held, the spin is bit for bit the same.
#[test]
fn airborne_inputs_produce_no_torque() {
    let terrain = Terrain::new(SEED);
    let centre = arena(&terrain);
    let tuning = Tuning::default();
    let fly = |controls: Controls| {
        let mut vehicle = Vehicle::new(centre + Vec3::Y * 60.0, 0.0);
        vehicle.vel = Vec3::new(3.0, 8.0, -15.0);
        vehicle.ang_vel = Vec3::new(0.7, -0.4, 0.5);
        for _ in 0..(1.2 / PHYSICS_DT) as u32 {
            vehicle.step(&terrain, &tuning, controls, PHYSICS_DT);
        }
        assert!(vehicle.airborne());
        vehicle.ang_vel
    };
    let idle = fly(Controls::default());
    for controls in [
        Controls {
            throttle: 1.0,
            ..Default::default()
        },
        Controls {
            throttle: -1.0,
            steer: 1.0,
            ..Default::default()
        },
        Controls {
            steer: -1.0,
            handbrake: true,
            boost: true,
            ..Default::default()
        },
    ] {
        assert_eq!(fly(controls), idle, "inputs changed the spin in the air");
    }
}

/// Mid-air a car keeps most of the spin it left the ground with: it is a heavy
/// object on an arc, not a cat.
#[test]
fn a_spinning_car_keeps_its_spin_in_the_air() {
    let terrain = Terrain::new(SEED);
    let centre = arena(&terrain);
    let tuning = Tuning::default();
    let mut vehicle = Vehicle::new(centre + Vec3::Y * 80.0, 0.0);
    vehicle.vel = Vec3::new(0.0, 6.0, -10.0);
    vehicle.ang_vel = Vec3::new(1.2, 0.0, 0.0);
    for _ in 0..(1.0 / PHYSICS_DT) as u32 {
        vehicle.step(&terrain, &tuning, Controls::default(), PHYSICS_DT);
    }
    assert!(
        vehicle.ang_vel.length() > 0.75,
        "a 1.2 rad/s pitch has decayed to {:.2} after a second",
        vehicle.ang_vel.length()
    );
}

/// The static rollover threshold has to beat the grip of the grippiest
/// surface, not just the bare tyre: tarmac scales mu up, and a car that tips
/// at 1.7 g on tyres that hold 1.96 rolls on every hard corner of the circuit.
#[test]
fn the_buggy_slides_before_it_tips_on_the_grippiest_surface() {
    let terrain = Terrain::new(SEED);
    let (x, z) = flat_ground(&terrain);
    let centre = Vec3::new(x, terrain.height(x, z), z);
    let tuning = Tuning::default();
    let mut vehicle = Vehicle::new(centre + Vec3::Y * 1.5, 0.0);
    run(&mut vehicle, &terrain, Controls::default(), 4.0);
    assert_eq!(vehicle.grounded_wheels(), 4, "buggy did not settle");

    let half_track = vehicle.wheels[0].spec.mount.x.abs();
    let contact = vehicle
        .wheels
        .iter()
        .map(|w| w.contact_point.y)
        .sum::<f32>()
        / 4.0;
    let threshold = half_track / ((vehicle.pos.y - contact) * (1.0 - tuning.roll_centre));
    let grip_limit = tuning.tyre_grip * max_grip_scale();

    assert!(
        threshold > grip_limit * 1.25,
        "rollover threshold is {threshold:.2} g against a best grip of {grip_limit:.2}: \
         the buggy tips before it slides on tarmac"
    );
}
