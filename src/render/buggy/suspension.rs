//! The suspension, rebuilt every frame in body space from each wheel's travel
//! and steer: double wishbones and tie rods in front, trailing arms, links
//! and driveshafts behind, and a coilover at every corner.
//!
//! Only what stretches is built afresh - arms, shafts, springs. The pieces
//! that merely move (calipers, hub carriers, damper bodies) are [`Parts`],
//! built once and copied into place.

use std::f32::consts::TAU;

use macroquad::math::{Quat, Vec3};

use super::engine::DIFF;
use super::frame::{FRONT_SHOCK_TOP, REAR_SHOCK_TOP};
use super::palette::*;
use super::shapes::{basis, rod, rounded_box, sweep, tube};
use super::{place, Part};
use crate::mesh::MeshBuilder;
use crate::vehicle::Vehicle;

const ARM: f32 = 0.019;
/// Length of a damper body, top eye to where the shaft comes out.
const DAMPER: f32 = 0.26;

/// The rigid pieces of the suspension, each in its own frame.
pub(super) struct Parts {
    /// Gripping the disc behind the axle; origin at the hub.
    caliper_right: Part,
    caliper_left: Part,
    /// Rear hub carrier, centred on itself.
    carrier: Part,
    /// Damper body, top eye and upper spring seat, from the top eye (origin)
    /// down along +X.
    damper: Part,
    /// Bottom eye and lower spring seat, from the bottom eye (origin) up
    /// along +X.
    foot: Part,
}

impl Parts {
    pub(super) fn build() -> Self {
        let caliper = |sx: f32| {
            let mut b = MeshBuilder::new();
            b.with_gloss(0.8, |b| {
                let at = Vec3::new(-0.02 * sx, 0.07, 0.115);
                rounded_box(
                    b,
                    at,
                    Quat::from_rotation_x(-0.55),
                    Vec3::new(0.022, 0.045, 0.03),
                    0.01,
                    CALIPER,
                );
            });
            Part::from(b)
        };
        let mut carrier = MeshBuilder::new();
        carrier.with_gloss(0.5, |b| {
            rounded_box(
                b,
                Vec3::ZERO,
                Quat::IDENTITY,
                Vec3::new(0.03, 0.12, 0.11),
                0.015,
                CASTING,
            );
        });
        let x = Vec3::X;
        let mut damper = MeshBuilder::new();
        damper.with_gloss(0.6, |b| {
            rod(b, Vec3::ZERO, x * DAMPER, 0.033, 0.033, 10, ALLOY);
            rod(b, -x * 0.01, x * 0.03, 0.022, 0.022, 6, CASTING);
            rod(
                b,
                x * (DAMPER - 0.04),
                x * (DAMPER - 0.032),
                0.05,
                0.05,
                10,
                CASTING,
            );
        });
        let mut foot = MeshBuilder::new();
        foot.with_gloss(0.6, |b| {
            rod(b, -x * 0.01, x * 0.03, 0.02, 0.02, 6, CASTING);
            rod(b, x * 0.042, x * 0.05, 0.05, 0.05, 10, CASTING);
        });
        Self {
            caliper_right: caliper(1.0),
            caliper_left: caliper(-1.0),
            carrier: carrier.into(),
            damper: damper.into(),
            foot: foot.into(),
        }
    }
}

/// Builds every corner's suspension into `b`, in body space. `near` adds
/// the coil springs, which are most of the cost and a blur past that.
pub(super) fn suspension(b: &mut MeshBuilder, vehicle: &Vehicle, parts: &Parts, near: bool) {
    for wheel in &vehicle.wheels {
        let sx = wheel.spec.mount.x.signum();
        let hub = wheel.spec.mount - Vec3::Y * wheel.suspension_length;
        let caliper = if sx > 0.0 {
            &parts.caliper_right
        } else {
            &parts.caliper_left
        };
        let corner = Corner { parts, near, sx };
        if wheel.spec.mount.z < 0.0 {
            let steer = vehicle.steer_rotation();
            corner.front(b, hub, steer);
            place(b, caliper, hub, steer, None);
        } else {
            corner.rear(b, hub);
            place(b, caliper, hub, Quat::IDENTITY, None);
        }
    }
}

fn m(sx: f32, x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x * sx, y, z)
}

struct Corner<'a> {
    parts: &'a Parts,
    near: bool,
    sx: f32,
}

impl Corner<'_> {
    fn front(&self, b: &mut MeshBuilder, hub: Vec3, steer: Quat) {
        let (sx, z) = (self.sx, hub.z);
        // Ball joints on the upright, which turns with the wheel.
        let at = |x: f32, y: f32, dz: f32| hub + steer * Vec3::new(x * sx, y, dz);
        let lower_joint = at(-0.13, -0.13, 0.0);
        let upper_joint = at(-0.15, 0.14, 0.0);
        let lower_pivots = [m(sx, 0.27, 0.0, z - 0.17), m(sx, 0.27, 0.0, z + 0.17)];
        b.with_gloss(0.6, |b| {
            for p in lower_pivots {
                tube(b, p, lower_joint, ARM, 6, ARMS);
            }
            for dz in [-0.13, 0.13] {
                tube(
                    b,
                    m(sx, 0.31, 0.30, z + dz),
                    upper_joint,
                    ARM * 0.85,
                    6,
                    ARMS,
                );
            }
            // Upright and spindle.
            tube(b, lower_joint, upper_joint, 0.03, 6, CASTING);
            tube(b, at(-0.14, 0.0, 0.0), hub, 0.028, 6, CASTING);
            // Steering arm and tie rod in from the rack.
            let arm_end = at(-0.13, 0.0, 0.14);
            tube(b, at(-0.14, 0.0, 0.0), arm_end, 0.016, 5, CASTING);
            tube(b, m(sx, 0.22, 0.09, z + 0.15), arm_end, 0.012, 5, CHROME);
            tube(
                b,
                m(sx, 0.0, 0.09, z + 0.15),
                m(sx, 0.24, 0.09, z + 0.15),
                0.028,
                6,
                CASTING,
            );
        });
        let lower_mid = (lower_pivots[0] + lower_pivots[1]) * 0.5;
        let seat = lower_mid.lerp(lower_joint, 0.78) + Vec3::new(0.0, 0.03, 0.04);
        self.coilover(
            b,
            seat,
            m(sx, FRONT_SHOCK_TOP.x, FRONT_SHOCK_TOP.y, FRONT_SHOCK_TOP.z),
        );
    }

    fn rear(&self, b: &mut MeshBuilder, hub: Vec3) {
        let sx = self.sx;
        let carrier = hub - Vec3::X * sx * 0.11;
        place(b, &self.parts.carrier, carrier, Quat::IDENTITY, None);
        let pivot = m(sx, 0.43, 0.05, 0.52);
        b.with_gloss(0.5, |b| {
            // Trailing arm forward to its pivot.
            tube(
                b,
                pivot,
                carrier + Vec3::new(0.0, -0.03, -0.05),
                0.042,
                6,
                ARMS,
            );
            // Camber links in from the top and bottom of the carrier.
            tube(
                b,
                carrier + Vec3::new(0.0, 0.11, 0.0),
                m(sx, 0.21, 0.30, hub.z - 0.05),
                ARM * 0.8,
                6,
                ARMS,
            );
            tube(
                b,
                carrier + Vec3::new(0.0, -0.10, 0.03),
                m(sx, 0.19, 0.03, hub.z + 0.06),
                ARM * 0.8,
                6,
                ARMS,
            );
            // Driveshaft out of the transaxle, a boot on each joint.
            let inner = m(sx, DIFF.x + 0.02, DIFF.y, DIFF.z);
            let outer = carrier - Vec3::X * sx * 0.03;
            let dir = (outer - inner).normalize_or(Vec3::X);
            tube(
                b,
                inner + dir * 0.02,
                inner + dir * 0.08,
                0.042,
                7,
                RUBBER * 1.6,
            );
            tube(b, inner + dir * 0.08, outer - dir * 0.08, 0.02, 6, STEEL);
            tube(
                b,
                outer - dir * 0.08,
                outer - dir * 0.02,
                0.042,
                7,
                RUBBER * 1.6,
            );
        });
        let seat = pivot.lerp(carrier, 0.78) + Vec3::new(0.0, 0.06, 0.0);
        self.coilover(
            b,
            seat,
            m(sx, REAR_SHOCK_TOP.x, REAR_SHOCK_TOP.y, REAR_SHOCK_TOP.z),
        );
    }

    /// A coilover between its bottom eye `low` and top eye `high`: the
    /// damper body hangs from the top, the shaft slides out of it, and the
    /// spring between the seats squeezes and stretches with the travel.
    fn coilover(&self, b: &mut MeshBuilder, low: Vec3, high: Vec3) {
        let dir = (high - low).normalize_or(Vec3::Y);
        place(
            b,
            &self.parts.damper,
            high,
            Quat::from_rotation_arc(Vec3::X, -dir),
            None,
        );
        place(
            b,
            &self.parts.foot,
            low,
            Quat::from_rotation_arc(Vec3::X, dir),
            None,
        );
        let body_end = high - dir * DAMPER;
        b.with_gloss(1.0, |b| {
            tube(b, low, body_end + dir * 0.02, 0.011, 6, CHROME)
        });
        if !self.near {
            return;
        }
        // The spring, from seat to seat.
        let seat_low = low + dir * 0.05;
        let seat_high = high - dir * (DAMPER - 0.04);
        let (side, up) = basis(dir);
        const COILS: f32 = 5.5;
        const STEPS: usize = 38;
        let span = seat_high - seat_low;
        let helix: Vec<Vec3> = (0..=STEPS)
            .map(|k| {
                let t = k as f32 / STEPS as f32;
                let a = t * COILS * TAU;
                seat_low + span * t + (side * a.cos() + up * a.sin()) * 0.045
            })
            .collect();
        b.with_gloss(0.7, |b| sweep(b, &helix, 0.0085, 4, SPRING));
    }
}
