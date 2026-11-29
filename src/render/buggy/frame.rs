//! The tubular space frame: floor rails, roll cage, front clip, engine cage
//! and bumpers, all bent tube in body space (x right, y up, forward -z).

use macroquad::math::Vec3;

use super::palette::*;
use super::shapes::{rounded, sweep, tube};
use crate::mesh::MeshBuilder;

/// Main cage tube radius: 50 mm chromoly, a little fattened so it holds up at
/// chase-camera distance.
const MAIN: f32 = 0.026;
/// Bracing and bumpers.
const BRACE: f32 = 0.018;
const SIDES: usize = 8;

/// Points on the main hoop and the roof that other tubes land on, shared
/// with the bodywork and the suspension so they meet the frame exactly.
pub(super) const HOOP_Z: f32 = 0.36;
pub(super) const ROOF_Y: f32 = 1.24;
pub(super) const DASH: Vec3 = Vec3::new(0.41, 0.55, -0.80);
pub(super) const ROOF_FRONT: Vec3 = Vec3::new(0.31, 1.21, -0.30);
pub(super) const REAR_TOP: Vec3 = Vec3::new(0.36, 0.60, 1.40);
/// Front shock tower: the coilover's top eye, on the front clip tube.
pub(super) const FRONT_SHOCK_TOP: Vec3 = Vec3::new(0.335, 0.505, -1.25);
/// Rear shock tower, on the engine cage's top rail.
pub(super) const REAR_SHOCK_TOP: Vec3 = Vec3::new(0.395, 0.615, 1.02);

pub(super) fn frame(b: &mut MeshBuilder) {
    b.with_gloss(0.6, |b| {
        cage(b);
        bumpers(b);
    });
}

fn mirror(p: Vec3, sx: f32) -> Vec3 {
    Vec3::new(p.x * sx, p.y, p.z)
}

fn bent(b: &mut MeshBuilder, points: &[Vec3], bend: f32, radius: f32) {
    sweep(b, &rounded(points, bend, 4), radius, SIDES, CAGE);
}

fn cage(b: &mut MeshBuilder) {
    let v = Vec3::new;
    for sx in [-1.0f32, 1.0] {
        let m = |x: f32, y: f32, z: f32| v(x * sx, y, z);
        // Lower frame rail, nose to tail.
        bent(
            b,
            &[
                m(0.26, 0.0, -1.58),
                m(0.40, 0.0, -0.80),
                m(0.44, 0.0, HOOP_Z),
                m(0.40, 0.06, 1.20),
                m(0.31, 0.11, 1.56),
            ],
            0.18,
            MAIN,
        );
        // A-pillar up from the floor through the dash, and on as the roof
        // rail back to the main hoop.
        bent(
            b,
            &[
                m(0.40, 0.0, -0.80),
                mirror(DASH, sx),
                mirror(ROOF_FRONT, sx),
                m(0.30, ROOF_Y, HOOP_Z + 0.04),
            ],
            0.14,
            MAIN,
        );
        // Side intrusion bar, bowed out to the side pod.
        bent(
            b,
            &[
                m(0.41, 0.30, -0.80),
                m(0.47, 0.32, -0.25),
                m(0.44, 0.34, HOOP_Z),
            ],
            0.2,
            BRACE,
        );
        // Front clip: dash down to the nose, carrying the shock tower.
        bent(
            b,
            &[mirror(DASH, sx), m(0.30, 0.48, -1.48), m(0.26, 0.02, -1.58)],
            0.1,
            MAIN,
        );
        // Engine cage: the main hoop's shoulder back to the rear corner, the
        // backstay off the roof, and the rear upright down to the rail.
        bent(
            b,
            &[
                m(0.435, 0.62, HOOP_Z),
                m(0.40, 0.62, 0.9),
                mirror(REAR_TOP, sx),
            ],
            0.2,
            BRACE,
        );
        tube(
            b,
            m(0.39, 1.12, HOOP_Z + 0.025),
            mirror(REAR_TOP, sx),
            MAIN,
            SIDES,
            CAGE,
        );
        tube(
            b,
            mirror(REAR_TOP, sx),
            m(0.31, 0.11, 1.56),
            BRACE,
            SIDES,
            CAGE,
        );
        // Gusset from the rail up to the front shock tower.
        tube(
            b,
            m(0.33, 0.0, -1.20),
            mirror(FRONT_SHOCK_TOP, sx),
            BRACE,
            SIDES,
            CAGE,
        );
    }

    // The main hoop: one tube, floor to floor over the driver's head.
    bent(
        b,
        &[
            v(-0.44, 0.0, HOOP_Z),
            v(-0.43, 0.98, HOOP_Z + 0.02),
            v(-0.30, ROOF_Y, HOOP_Z + 0.04),
            v(0.30, ROOF_Y, HOOP_Z + 0.04),
            v(0.43, 0.98, HOOP_Z + 0.02),
            v(0.44, 0.0, HOOP_Z),
        ],
        0.17,
        MAIN,
    );
    // Cross tubes, side to side.
    let across = |b: &mut MeshBuilder, p: Vec3, r: f32| {
        tube(b, mirror(p, -1.0), p, r, SIDES, CAGE);
    };
    across(b, DASH, MAIN);
    across(b, ROOF_FRONT, MAIN);
    across(b, v(0.435, 0.62, HOOP_Z + 0.01), BRACE);
    across(b, REAR_TOP, BRACE);
    across(b, v(0.30, 0.48, -1.48), BRACE);
    across(b, v(0.26, 0.0, -1.58), BRACE);
    across(b, v(0.40, 0.0, -0.80), BRACE);
    across(b, v(0.44, 0.0, HOOP_Z), BRACE);
    across(b, v(0.40, 0.06, 1.20), BRACE);
    // Diagonal through the main hoop, and an X across the roof.
    tube(
        b,
        v(-0.43, 0.05, HOOP_Z),
        v(0.38, 1.16, HOOP_Z + 0.03),
        BRACE,
        SIDES,
        CAGE,
    );
    tube(
        b,
        mirror(ROOF_FRONT, -1.0),
        v(0.30, ROOF_Y, HOOP_Z + 0.04),
        BRACE,
        SIDES,
        CAGE,
    );
    tube(
        b,
        ROOF_FRONT,
        v(-0.30, ROOF_Y, HOOP_Z + 0.04),
        BRACE,
        SIDES,
        CAGE,
    );
}

fn bumpers(b: &mut MeshBuilder) {
    let v = Vec3::new;
    // Front: a bent hoop ahead of the nose on two brackets.
    bent(
        b,
        &[
            v(-0.40, 0.10, -1.60),
            v(-0.36, 0.16, -1.74),
            v(0.36, 0.16, -1.74),
            v(0.40, 0.10, -1.60),
        ],
        0.1,
        BRACE * 1.2,
    );
    for sx in [-1.0f32, 1.0] {
        tube(
            b,
            v(0.26 * sx, 0.02, -1.58),
            v(0.25 * sx, 0.15, -1.735),
            BRACE,
            SIDES,
            CAGE,
        );
        tube(
            b,
            v(0.30 * sx, 0.48, -1.48),
            v(0.30 * sx, 0.16, -1.735),
            BRACE,
            SIDES,
            CAGE,
        );
    }
    // Rear: wide, low, carrying the tail lights.
    bent(
        b,
        &[
            v(-0.52, 0.32, 1.56),
            v(-0.46, 0.22, 1.70),
            v(0.46, 0.22, 1.70),
            v(0.52, 0.32, 1.56),
        ],
        0.1,
        BRACE * 1.2,
    );
    for sx in [-1.0f32, 1.0] {
        tube(
            b,
            v(0.31 * sx, 0.11, 1.56),
            v(0.30 * sx, 0.22, 1.70),
            BRACE,
            SIDES,
            CAGE,
        );
        tube(
            b,
            mirror(REAR_TOP, sx),
            v(0.52 * sx, 0.32, 1.56),
            BRACE,
            SIDES,
            CAGE,
        );
    }
}
