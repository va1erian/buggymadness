//! Tests that a car cornered hard skids, more on dirt than tarmac, and that the skid can be caught.

use super::*;
use crate::vehicle::surface::{grip_scale_for_surface, slide_curve, slide_for_surface};
use crate::world::road_geometry::{DIRT_FLAT, ROAD_FLAT};

/// The tuning that makes the arena's open ground drive like `surface`: the
/// wheels scale grip and the slide by the surface class under them, so the
/// base values are scaled by that surface's say over open ground's.
fn as_on(surface: u8) -> Tuning {
    let base = Tuning::default();
    let ((angle, held), (open_angle, open_held)) =
        (slide_for_surface(surface), slide_for_surface(0));
    Tuning {
        tyre_grip: base.tyre_grip * grip_scale_for_surface(surface),
        slide_angle: base.slide_angle * angle / open_angle,
        tyre_slide: base.tyre_slide * held / open_held,
        ..base
    }
}

/// Degrees between where the car points and where it is going.
fn sideslip(vehicle: &Vehicle) -> f32 {
    let (nose, going) = (vehicle.forward(), vehicle.vel.with_y(0.0));
    nose.cross(going)
        .y
        .atan2(nose.dot(going))
        .to_degrees()
        .abs()
}

/// What a corner taken flat out did: the widest the tail swung while the
/// wheel was held over, the widest in the last half second after it was let
/// go, and how far the car ever leaned.
struct Skid {
    held: f32,
    after: f32,
    min_up: f32,
    /// The most any wheel slipped while the wheel was held over: what the
    /// dust is thrown by.
    dust: f32,
}

/// Arrives at `speed` on `surface`, holds full lock and full throttle for
/// two seconds, then lets the wheel go for two more.
fn corner(surface: u8, speed: f32) -> Skid {
    const HOLD: f32 = 2.0;
    const SETTLE: f32 = 2.0;
    let terrain = Terrain::new(SEED);
    let tuning = as_on(surface);
    let mut vehicle = Vehicle::new(arena(&terrain) + Vec3::Y * 1.2, 0.0);
    for _ in 0..(1.5 / PHYSICS_DT) as u32 {
        vehicle.step(&terrain, &tuning, Controls::default(), PHYSICS_DT);
    }
    vehicle.vel = vehicle.forward() * speed;
    let mut skid = Skid {
        held: 0.0,
        after: 0.0,
        min_up: 1.0,
        dust: 0.0,
    };
    for n in 0..((HOLD + SETTLE) / PHYSICS_DT) as u32 {
        let t = n as f32 * PHYSICS_DT;
        let controls = Controls {
            steer: if t < HOLD { 1.0 } else { 0.0 },
            throttle: 1.0,
            ..Controls::default()
        };
        vehicle.step(&terrain, &tuning, controls, PHYSICS_DT);
        if t < HOLD {
            skid.held = skid.held.max(sideslip(&vehicle));
        } else if t > HOLD + SETTLE - 0.5 {
            skid.after = skid.after.max(sideslip(&vehicle));
        }
        skid.min_up = skid.min_up.min(vehicle.up().y);
        let slip = vehicle.wheels.iter().map(|w| w.slip).fold(0.0, f32::max);
        if t < HOLD {
            skid.dust = skid.dust.max(slip);
        }
    }
    skid
}

#[test]
fn a_hard_corner_on_dirt_swings_the_tail_out() {
    for speed in [22.0, 28.0, 35.0] {
        let skid = corner(DIRT_FLAT, speed);
        assert!(
            (10.0..60.0).contains(&skid.held),
            "at {speed} m/s the tail swung {:.0} degrees",
            skid.held
        );
        assert!(skid.dust > 0.3, "only {:.2} of slip for dust", skid.dust);
    }
}

#[test]
fn dirt_skids_wider_than_tarmac() {
    for speed in [22.0, 28.0, 35.0] {
        let (dirt, tarmac) = (corner(DIRT_FLAT, speed), corner(ROAD_FLAT, speed));
        assert!(
            dirt.held > tarmac.held + 4.0,
            "at {speed} m/s: dirt {:.0}, tarmac {:.0} degrees",
            dirt.held,
            tarmac.held
        );
        assert!(tarmac.held < 15.0, "tarmac swung {:.0}", tarmac.held);
    }
}

#[test]
fn a_skid_straightens_out_once_the_wheel_is_let_go() {
    for surface in [DIRT_FLAT, ROAD_FLAT] {
        for speed in [15.0, 22.0, 28.0, 35.0] {
            let skid = corner(surface, speed);
            assert!(
                skid.after < 5.0,
                "surface {surface} at {speed} m/s: still {:.0} degrees sideways",
                skid.after
            );
            assert!(skid.min_up > 0.85, "leaned to {:.2}", skid.min_up);
        }
    }
}

#[test]
fn the_slide_curve_grips_lets_go_then_digs_in() {
    let (peak, held) = (0.3, 0.75);
    // A tyre barely slipping answers in full.
    assert_eq!(slide_curve(0.3, 0.01, peak, held), 0.3);
    // It gets to its peak at the peak angle, and never drops on the way.
    let mut last = 0.0;
    for step in 1..=30 {
        let angle = peak * step as f32 / 30.0;
        let share = slide_curve(angle * 20.0, angle, peak, held);
        assert!(share >= last - 1e-4, "dropped at {angle}");
        last = share;
    }
    assert!((last - 1.0).abs() < 1e-3, "peaks at {last}");
    // Past it, it sinks, though never under what a sliding tyre holds.
    let sliding = slide_curve(0.45 * 20.0, 0.45, peak, held);
    assert!((held..0.95).contains(&sliding), "slides at {sliding}");
    // Going mostly sideways it holds more than it ever did gripping.
    assert!(slide_curve(1.2 * 20.0, 1.2, peak, held) > 1.1);
}
