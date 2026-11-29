//! The cockpit and its occupant: seat, dash, steering wheel, and a helmeted
//! driver strapped in, hands on the wheel.

use std::f32::consts::{PI, TAU};

use macroquad::math::{Quat, Vec3};

use super::frame::HOOP_Z;
use super::palette::*;
use super::shapes::{lathe, lathe_arc, loft, rounded_box, sweep, sweep_closed, tube, Loft};
use crate::mesh::MeshBuilder;

/// Centre of the steering wheel, and the way its face points (at the driver).
const WHEEL_AT: Vec3 = Vec3::new(0.0, 0.63, -0.42);
const WHEEL_RADIUS: f32 = 0.145;
/// Centre of the helmet.
const HEAD: Vec3 = Vec3::new(0.0, 0.88, 0.17);

pub(super) fn cockpit(b: &mut MeshBuilder, paint: &mut MeshBuilder) {
    seat(b);
    dash(b);
    steering_wheel(b);
    driver(b, paint);
}

fn wheel_normal() -> Vec3 {
    Vec3::new(0.0, 0.55, 1.0).normalize()
}

fn seat(b: &mut MeshBuilder) {
    let v = Vec3::new;
    b.with_gloss(0.25, |b| {
        rounded_box(
            b,
            v(0.0, 0.08, 0.06),
            Quat::IDENTITY,
            v(0.22, 0.07, 0.24),
            0.04,
            SEAT,
        );
        let recline = Quat::from_rotation_x(0.18);
        let back = v(0.0, 0.50, HOOP_Z - 0.04);
        rounded_box(b, back, recline, v(0.22, 0.38, 0.045), 0.03, SEAT);
        // Side bolsters and the head surround of a racing shell.
        for sx in [-1.0f32, 1.0] {
            rounded_box(
                b,
                back + recline * v(0.20 * sx, -0.08, -0.07),
                recline,
                v(0.03, 0.26, 0.09),
                0.02,
                SEAT,
            );
            rounded_box(
                b,
                back + recline * v(0.16 * sx, 0.32, -0.08),
                recline,
                v(0.025, 0.09, 0.08),
                0.02,
                SEAT,
            );
        }
    });
}

fn dash(b: &mut MeshBuilder) {
    let v = Vec3::new;
    b.with_gloss(0.3, |b| {
        rounded_box(
            b,
            v(0.0, 0.56, -0.74),
            Quat::from_rotation_x(-0.35),
            v(0.38, 0.06, 0.07),
            0.02,
            TRIM,
        );
        // Gauges, angled up at the driver.
        for x in [-0.09, 0.09] {
            let at = v(x, 0.60, -0.685);
            let face = Quat::from_rotation_arc(Vec3::X, v(0.0, 0.34, 0.94).normalize());
            lathe(b, at, face, &[(0.0, 0.035), (0.004, 0.0)], 10, ALLOY);
        }
    });
    // Steering column.
    b.with_gloss(0.6, |b| {
        tube(
            b,
            v(0.0, 0.55, -0.72),
            WHEEL_AT - wheel_normal() * 0.03,
            0.018,
            6,
            TRIM,
        );
    });
}

fn steering_wheel(b: &mut MeshBuilder) {
    let n = wheel_normal();
    let side = Vec3::X;
    let up = n.cross(side).normalize();
    let ring: Vec<Vec3> = (0..20)
        .map(|k| {
            let a = k as f32 / 20.0 * TAU;
            WHEEL_AT + (side * a.cos() + up * a.sin()) * WHEEL_RADIUS
        })
        .collect();
    b.with_gloss(0.2, |b| {
        sweep_closed(b, &ring, 0.016, 6, TRIM, true);
        for a in [0.0, PI, -PI * 0.5] {
            let rim = WHEEL_AT + (side * f32::cos(a) + up * f32::sin(a)) * WHEEL_RADIUS;
            tube(b, WHEEL_AT, rim, 0.012, 5, TRIM);
        }
        rounded_box(
            b,
            WHEEL_AT,
            Quat::from_rotation_x(-0.5),
            Vec3::new(0.045, 0.045, 0.02),
            0.01,
            TRIM,
        );
    });
}

/// A torso-and-limbs driver in a race suit, helmet in white with a stripe of
/// the car's colour.
fn driver(b: &mut MeshBuilder, paint: &mut MeshBuilder) {
    let v = Vec3::new;
    // Torso: ellipses up a slightly reclined spine, hips to neck.
    let ellipse = |c: Vec3, w: f32, d: f32| -> Vec<Vec3> {
        (0..10)
            .map(|k| {
                let a = k as f32 / 10.0 * TAU;
                c + v(w * a.cos(), 0.0, d * a.sin())
            })
            .collect()
    };
    let torso = [
        ellipse(v(0.0, 0.14, 0.12), 0.15, 0.11),
        ellipse(v(0.0, 0.30, 0.16), 0.165, 0.12),
        ellipse(v(0.0, 0.52, 0.21), 0.185, 0.12),
        ellipse(v(0.0, 0.67, 0.235), 0.20, 0.10),
        ellipse(v(0.0, 0.72, 0.24), 0.09, 0.07),
        ellipse(v(0.0, 0.77, 0.21), 0.055, 0.055),
    ];
    let smooth = Loft {
        closed: true,
        caps: true,
        smooth: true,
    };
    b.with_gloss(0.15, |b| {
        loft(b, &torso, smooth, SUIT);
        for sx in [-1.0f32, 1.0] {
            let m = |x: f32, y: f32, z: f32| v(x * sx, y, z);
            // Arms out to the wheel at ten to two.
            let grip_a = if sx > 0.0 { 0.45 } else { PI - 0.45 };
            let n = wheel_normal();
            let up = n.cross(Vec3::X).normalize();
            let grip = WHEEL_AT + (Vec3::X * grip_a.cos() + up * grip_a.sin()) * WHEEL_RADIUS;
            sweep(
                b,
                &[m(0.18, 0.64, 0.24), m(0.24, 0.45, 0.02), grip + n * 0.03],
                0.048,
                8,
                SUIT,
            );
            // Legs down into the footwell, mostly under the dash.
            sweep(
                b,
                &[
                    m(0.09, 0.15, 0.08),
                    m(0.12, 0.40, -0.36),
                    m(0.11, 0.17, -0.80),
                ],
                0.065,
                8,
                SUIT,
            );
        }
    });
    b.with_gloss(0.2, |b| {
        for sx in [-1.0f32, 1.0] {
            let grip_a = if sx > 0.0 { 0.45 } else { PI - 0.45 };
            let n = wheel_normal();
            let up = n.cross(Vec3::X).normalize();
            let grip = WHEEL_AT + (Vec3::X * grip_a.cos() + up * grip_a.sin()) * WHEEL_RADIUS;
            rounded_box(
                b,
                grip + n * 0.01,
                Quat::from_rotation_x(-0.5),
                v(0.035, 0.045, 0.035),
                0.015,
                GLOVE,
            );
        }
        // Harness straps over the shoulders and across the lap.
        for sx in [-1.0f32, 1.0] {
            let m = |x: f32, y: f32, z: f32| v(x * sx, y, z);
            sweep(
                b,
                &[
                    m(0.09, 0.74, 0.32),
                    m(0.10, 0.70, 0.13),
                    m(0.08, 0.42, 0.075),
                    m(0.03, 0.24, 0.05),
                ],
                0.018,
                4,
                HARNESS,
            );
        }
        tube(
            b,
            v(-0.15, 0.20, 0.03),
            v(0.15, 0.20, 0.03),
            0.02,
            4,
            HARNESS,
        );
    });
    helmet(b, paint);
}

fn helmet(b: &mut MeshBuilder, paint: &mut MeshBuilder) {
    // A lathe round the vertical axis, neck opening to crown, so the visor
    // and stripe are bands of height and of heading. After this turn a
    // heading of 0 looks back and PI looks forwards.
    let rot = Quat::from_rotation_arc(Vec3::X, Vec3::Y);
    let shell = [
        (-0.125, 0.07),
        (-0.118, 0.112),
        (-0.085, 0.138),
        (-0.035, 0.148),
        (0.015, 0.150),
        (0.060, 0.138),
        (0.100, 0.108),
        (0.128, 0.065),
        (0.140, 0.0),
    ];
    b.with_gloss(1.0, |b| lathe(b, HEAD, rot, &shell, 16, HELMET));
    // Visor: a dark band across the face, from brow to below the eyes, with
    // the chin bar white beneath it.
    let visor = [
        (-0.045, 0.1455),
        (-0.035, 0.1505),
        (0.015, 0.1525),
        (0.05, 0.145),
    ];
    b.with_gloss(1.0, |b| {
        lathe_arc(b, HEAD, rot, &visor, 8, VISOR, (PI - 1.05, PI + 1.05));
    });
    // Stripe over the crown, brow to nape, in the car's colour.
    let stripe: Vec<(f32, f32)> = shell[5..]
        .iter()
        .map(|&(x, r)| (x, r * 1.012 + 0.001))
        .collect();
    paint.with_gloss(1.0, |p| {
        for heading in [0.0, PI] {
            lathe_arc(
                p,
                HEAD,
                rot,
                &stripe,
                2,
                Vec3::ONE,
                (heading - 0.2, heading + 0.2),
            );
        }
    });
}
