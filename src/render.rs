//! Models: the buggy and the course flags.
//!
//! Both are built from the same two primitives - a box and a cylinder -
//! assembled into one mesh per frame. They are small enough (a few hundred
//! triangles) that rebuilding beats keeping transformed copies around, and it
//! means the wheels can steer, spin and travel through their suspension without
//! any skinning machinery.

use macroquad::math::{Quat, Vec3};
use macroquad::models::Mesh;

use crate::config::{FLAG_PICKUP_RADIUS, WHEEL_RADIUS, WHEEL_WIDTH};
use crate::course::Course;
use crate::mesh::MeshBuilder;
use crate::vehicle::Vehicle;

// ---------------------------------------------------------------------------
// The buggy
// ---------------------------------------------------------------------------

const BODY_COLOUR: Vec3 = Vec3::new(0.86, 0.28, 0.10);
const TRIM_COLOUR: Vec3 = Vec3::new(0.16, 0.16, 0.18);
const CAGE_COLOUR: Vec3 = Vec3::new(0.78, 0.78, 0.82);
const TYRE_COLOUR: Vec3 = Vec3::new(0.09, 0.09, 0.10);
const HUB_COLOUR: Vec3 = Vec3::new(0.72, 0.70, 0.66);

/// Height of a flagpole, in metres.
const POLE_HEIGHT: f32 = 5.0;

/// Builds the buggy model in its current pose, wheels included, in the
/// default body colour.
pub fn buggy_mesh(vehicle: &Vehicle) -> Mesh {
    buggy_mesh_coloured(vehicle, BODY_COLOUR)
}

/// Builds the buggy model with `body_colour` in place of the default, so a
/// fleet of CPU drivers can be told apart at a glance.
pub fn buggy_mesh_coloured(vehicle: &Vehicle, body_colour: Vec3) -> Mesh {
    let mut builder = MeshBuilder::new();
    let (pos, rot) = (vehicle.pos, vehicle.rot);

    // Tub, nose and engine bay.
    builder.box_at(
        pos,
        rot,
        Vec3::new(0.0, 0.30, 0.10),
        Vec3::new(0.62, 0.26, 1.25),
        body_colour,
        1.0,
    );
    builder.box_at(
        pos,
        rot,
        Vec3::new(0.0, 0.40, -1.30),
        Vec3::new(0.52, 0.13, 0.30),
        body_colour * 0.9,
        1.0,
    );
    builder.box_at(
        pos,
        rot,
        Vec3::new(0.0, 0.64, 1.10),
        Vec3::new(0.40, 0.24, 0.34),
        TRIM_COLOUR,
        1.0,
    );
    builder.box_at(
        pos,
        rot,
        Vec3::new(0.0, 0.64, 0.25),
        Vec3::new(0.24, 0.22, 0.22),
        TRIM_COLOUR,
        1.0,
    );

    // Roll cage: four uprights tied together by rails.
    for x in [-0.55, 0.55] {
        for z in [-0.30, 0.60] {
            builder.box_at(
                pos,
                rot,
                Vec3::new(x, 0.88, z),
                Vec3::new(0.05, 0.34, 0.05),
                CAGE_COLOUR,
                1.0,
            );
        }
        builder.box_at(
            pos,
            rot,
            Vec3::new(x, 1.20, 0.15),
            Vec3::new(0.05, 0.05, 0.50),
            CAGE_COLOUR,
            1.0,
        );
    }
    builder.box_at(
        pos,
        rot,
        Vec3::new(0.0, 1.20, -0.30),
        Vec3::new(0.58, 0.05, 0.05),
        CAGE_COLOUR,
        1.0,
    );
    builder.box_at(
        pos,
        rot,
        Vec3::new(0.0, 1.20, 0.60),
        Vec3::new(0.58, 0.05, 0.05),
        CAGE_COLOUR,
        1.0,
    );

    // Light bar across the nose.
    builder.box_at(
        pos,
        rot,
        Vec3::new(0.0, 0.72, -1.20),
        Vec3::new(0.44, 0.05, 0.06),
        TRIM_COLOUR,
        1.0,
    );
    for x in [-0.28, 0.28] {
        builder.box_at(
            pos,
            rot,
            Vec3::new(x, 0.80, -1.22),
            Vec3::new(0.11, 0.09, 0.05),
            Vec3::new(1.0, 0.96, 0.72),
            1.0,
        );
    }

    // Wheels, each carrying its own steer angle, suspension travel and spin.
    for wheel in &vehicle.wheels {
        let steer = if wheel.spec.steered {
            vehicle.steer_rotation()
        } else {
            Quat::IDENTITY
        };
        let spin = Quat::from_rotation_x(-wheel.spin);
        let hub = wheel.centre(pos, rot);

        let wheel_rot = rot * steer * spin;
        builder.cylinder(hub, wheel_rot, WHEEL_RADIUS, WHEEL_WIDTH * 0.5, TYRE_COLOUR);
        // A pale hub inside the tyre, so the wheel visibly turns.
        builder.cylinder(
            hub,
            wheel_rot,
            WHEEL_RADIUS * 0.42,
            WHEEL_WIDTH * 0.62,
            HUB_COLOUR,
        );

        // Strut, drawn from the mount down to the hub so the travel is visible.
        let mount = pos + rot * wheel.spec.mount;
        let half_length = (wheel.suspension_length * 0.5).max(0.02);
        builder.box_at(
            (mount + hub) * 0.5,
            rot,
            Vec3::ZERO,
            Vec3::new(0.05, half_length, 0.05),
            CAGE_COLOUR * 0.7,
            1.0,
        );

        // Trailing arm out to the hub. The track is wider than the tub, which
        // is what keeps the buggy on its wheels, and without an arm the wheels
        // look detached from it.
        let inboard = pos
            + rot
                * Vec3::new(
                    wheel.spec.mount.x.signum() * 0.55,
                    -0.05,
                    wheel.spec.mount.z,
                );
        let arm_half = ((hub - inboard).length() * 0.5).max(0.02);
        builder.box_at(
            (inboard + hub) * 0.5,
            rot,
            Vec3::ZERO,
            Vec3::new(arm_half, 0.06, 0.06),
            CAGE_COLOUR * 0.55,
            1.0,
        );
    }

    if vehicle.boosting {
        add_exhaust_flame(&mut builder, vehicle);
    }

    builder.finish()
}

/// Twin jets of flame out of the back of the engine bay while the boost is lit.
fn add_exhaust_flame(builder: &mut MeshBuilder, vehicle: &Vehicle) {
    const CORE: Vec3 = Vec3::new(1.0, 0.92, 0.60);
    const FLAME: Vec3 = Vec3::new(1.0, 0.42, 0.08);

    // Flicker from the wheel spin, which is already a fast-moving value; no need
    // to thread a clock in just for this.
    let flicker = 0.7 + 0.3 * (vehicle.wheels[2].spin * 7.0).sin();

    builder.glowing(|builder| {
        for x in [-0.30, 0.30] {
            for (index, length) in [(0usize, 0.55), (1, 1.0)] {
                let taper = 1.0 - index as f32 * 0.45;
                builder.box_at(
                    vehicle.pos,
                    vehicle.rot,
                    Vec3::new(x, 0.52, 1.45 + length * flicker * 0.5),
                    Vec3::new(0.13 * taper, 0.13 * taper, length * flicker * 0.5),
                    if index == 0 { CORE } else { FLAME },
                    if index == 0 { 0.95 } else { 0.55 },
                );
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Flags
// ---------------------------------------------------------------------------

/// Builds the solid parts of every flag: pole and banner.
pub fn flags_mesh(course: &Course, time: f32) -> Mesh {
    let mut builder = MeshBuilder::new();

    for (index, flag) in course.flags.iter().enumerate() {
        let colour = if flag.split.is_some() {
            Vec3::new(0.46, 0.50, 0.52)
        } else if index == course.next {
            Vec3::new(1.0, 0.85, 0.10)
        } else {
            Vec3::new(0.90, 0.25, 0.30)
        };

        builder.box_at(
            flag.pos + Vec3::Y * (POLE_HEIGHT * 0.5),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::new(0.09, POLE_HEIGHT * 0.5, 0.09),
            Vec3::new(0.85, 0.85, 0.88),
            1.0,
        );

        // Banner, waving on a sine so it reads as cloth rather than a signpost.
        let wave = (time * 3.0 + index as f32).sin() * 0.25;
        let top = flag.pos + Vec3::Y * POLE_HEIGHT;
        let root = top - Vec3::Y * 1.2;
        let tip = Vec3::new(1.7, 0.0, wave);
        // Wound both ways, so the banner is visible from either side.
        builder.quad(
            top,
            root,
            root + tip - Vec3::Y * 0.2,
            top + tip,
            colour,
            1.0,
        );
        builder.quad(
            top + tip,
            root + tip - Vec3::Y * 0.2,
            root,
            top,
            colour * 0.8,
            1.0,
        );
    }

    builder.finish()
}

/// Builds the glowing beacon and ground marker over the flag being hunted, or
/// `None` once the course is complete.
pub fn beacon_mesh(course: &Course, time: f32) -> Option<Mesh> {
    const SEGMENTS: usize = 5;
    const SEGMENT_HEIGHT: f32 = 14.0;

    let flag = course.target()?;
    let pulse = 0.5 + 0.5 * (time * 2.4).sin();
    let mut builder = MeshBuilder::new();

    builder.glowing(|builder| {
        // Stacked segments that thin out with height, so the beacon reads as a
        // shaft of light rather than a post.
        for segment in 0..SEGMENTS {
            let fade = 1.0 - segment as f32 / SEGMENTS as f32;
            let half = SEGMENT_HEIGHT * 0.5;
            builder.box_at(
                flag.pos + Vec3::Y * (segment as f32 * SEGMENT_HEIGHT + half),
                Quat::from_rotation_y(time * 0.4),
                Vec3::ZERO,
                Vec3::new(0.55 * fade, half, 0.55 * fade),
                Vec3::new(1.0, 0.92, 0.45),
                (0.07 + 0.05 * pulse) * fade,
            );
        }
        // A thin disc hugging the ground, marking where to aim.
        builder.box_at(
            flag.pos + Vec3::Y * 0.08,
            Quat::from_rotation_y(time * 0.8),
            Vec3::ZERO,
            Vec3::new(FLAG_PICKUP_RADIUS * 0.7, 0.06, FLAG_PICKUP_RADIUS * 0.7),
            Vec3::new(1.0, 0.90, 0.35),
            0.35,
        );
    });

    Some(builder.finish())
}
