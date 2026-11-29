//! The suspension, rebuilt every frame in body space from each wheel's travel
//! and steer: double wishbones and tie rods in front, trailing arms, links
//! and driveshafts behind, and a coilover at every corner.
//!
//! Only what stretches is built afresh - arms, shafts, springs. The pieces
//! that merely move (calipers, hub carriers, damper bodies) are [`Parts`],
//! built once and copied into place.

use std::f32::consts::TAU;

use macroquad::math::{Quat, Vec3};

use super::{place, Part};
use crate::carmodel::shapes::{basis, sweep, tube};
use crate::carmodel::{Model, Slot, Suspension};
use crate::mesh::MeshBuilder;
use crate::vehicle::Vehicle;

const ARM: f32 = 0.019;
const ARMS: Vec3 = Vec3::new(0.32, 0.33, 0.35);
const CASTING: Vec3 = Vec3::new(0.46, 0.46, 0.45);
const CHROME: Vec3 = Vec3::new(0.86, 0.87, 0.89);
const STEEL: Vec3 = Vec3::new(0.46, 0.46, 0.48);
const BOOT: Vec3 = Vec3::new(0.088, 0.088, 0.096);
const SPRING: Vec3 = Vec3::new(0.92, 0.72, 0.10);

/// The suspension as a model describes it: its style, the rigid pieces,
/// each in its own frame, and where it meets the body.
pub(super) struct Parts {
    style: Suspension,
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
    /// Length of the damper body.
    damper_length: f32,
    /// Right-hand damper top eyes.
    front_top: Vec3,
    rear_top: Vec3,
    /// Where the driveshafts start, if they are drawn.
    diff: Option<Vec3>,
}

impl Parts {
    pub(super) fn build(model: &Model) -> Self {
        let caliper = Part::from(model.part(Slot::Caliper));
        Self {
            style: model.suspension,
            caliper_left: caliper.mirrored(),
            caliper_right: caliper,
            carrier: model.part(Slot::Carrier).into(),
            damper: model.part(Slot::Damper).into(),
            foot: model.part(Slot::Foot).into(),
            damper_length: model.damper,
            front_top: model.anchor("front_shock_top").unwrap_or_default(),
            rear_top: model.anchor("rear_shock_top").unwrap_or_default(),
            diff: model.anchor("diff"),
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
        let front = wheel.spec.mount.z < 0.0;
        let steer = if front {
            vehicle.steer_rotation()
        } else {
            Quat::IDENTITY
        };
        match (parts.style, front) {
            (Suspension::Rail, true) => corner.front(b, hub, steer),
            (Suspension::Rail, false) => corner.rear(b, hub),
            (Suspension::Strut, _) => corner.strut(b, hub, steer, front),
        }
        place(b, caliper, hub, steer, None);
    }
}

fn m(sx: f32, x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x * sx, y, z)
}

fn mirror(p: Vec3, sx: f32) -> Vec3 {
    Vec3::new(p.x * sx, p.y, p.z)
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
        self.coilover(b, seat, mirror(self.parts.front_top, sx));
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
        });
        self.driveshaft(b, carrier - Vec3::X * sx * 0.03);
        let seat = pivot.lerp(carrier, 0.78) + Vec3::new(0.0, 0.06, 0.0);
        self.coilover(b, seat, mirror(self.parts.rear_top, sx));
    }

    /// A road car's corner, tucked up inside the arch: a lower arm in to
    /// the floor, and a damper from the hub carrier up to its tower.
    fn strut(&self, b: &mut MeshBuilder, hub: Vec3, steer: Quat, front: bool) {
        let (sx, z) = (self.sx, hub.z);
        let at = |x: f32, y: f32, dz: f32| hub + steer * Vec3::new(x * sx, y, dz);
        let knuckle = at(-0.12, -0.12, 0.0);
        b.with_gloss(0.6, |b| {
            tube(b, at(-0.11, 0.0, 0.0), hub, 0.028, 6, CASTING);
            tube(
                b,
                at(-0.12, -0.14, 0.0),
                at(-0.12, 0.16, 0.0),
                0.03,
                6,
                CASTING,
            );
            for dz in [-0.16, 0.16] {
                tube(b, m(sx, 0.42, -0.06, z + dz), knuckle, ARM, 6, ARMS);
            }
        });
        if !front {
            self.driveshaft(b, hub - Vec3::X * sx * 0.12);
        }
        let top = if front {
            self.parts.front_top
        } else {
            self.parts.rear_top
        };
        self.coilover(b, at(-0.12, 0.10, 0.0), mirror(top, sx));
    }

    /// A driveshaft out of the transaxle to `outer`, a boot on each joint.
    fn driveshaft(&self, b: &mut MeshBuilder, outer: Vec3) {
        let Some(diff) = self.parts.diff else {
            return;
        };
        let inner = m(self.sx, diff.x + 0.02, diff.y, diff.z);
        let dir = (outer - inner).normalize_or(Vec3::X);
        b.with_gloss(0.5, |b| {
            tube(b, inner + dir * 0.02, inner + dir * 0.08, 0.042, 7, BOOT);
            tube(b, inner + dir * 0.08, outer - dir * 0.08, 0.02, 6, STEEL);
            tube(b, outer - dir * 0.08, outer - dir * 0.02, 0.042, 7, BOOT);
        });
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
        let body_end = high - dir * self.parts.damper_length;
        b.with_gloss(1.0, |b| {
            tube(b, low, body_end + dir * 0.02, 0.011, 6, CHROME)
        });
        if !self.near {
            return;
        }
        // The spring, from seat to seat.
        let seat_low = low + dir * 0.05;
        let seat_high = high - dir * (self.parts.damper_length - 0.04);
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
