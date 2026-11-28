//! The engine bay: an air-cooled flat four on a transaxle, its exhausts out
//! the back, and the radiator for the oil cooler up behind the cage.

use macroquad::math::{Quat, Vec3};

use super::frame::HOOP_Z;
use super::palette::*;
use super::shapes::{lathe, rod, rounded, rounded_box, sweep};
use crate::mesh::MeshBuilder;

/// Where each exhaust tip ends (the right-hand one; mirror x for the left),
/// and which way it points - the boost flame comes out of here.
pub(super) const EXHAUST_TIP: Vec3 = Vec3::new(0.27, 0.50, 1.66);
pub(super) const EXHAUST_AIM: Vec3 = Vec3::new(0.0, 0.12, 1.0);

/// Transaxle output, where the rear driveshafts start.
pub(super) const DIFF: Vec3 = Vec3::new(0.14, 0.17, 1.33);

pub(super) fn engine(b: &mut MeshBuilder) {
    let v = Vec3::new;
    let along_x = Quat::IDENTITY;
    let along_z = Quat::from_rotation_arc(Vec3::X, Vec3::Z);
    let along_y = Quat::from_rotation_arc(Vec3::X, Vec3::Y);

    b.with_gloss(0.5, |b| {
        // Transaxle, with its bell housing reaching forward to the engine.
        rounded_box(
            b,
            v(0.0, DIFF.y, DIFF.z),
            Quat::IDENTITY,
            v(DIFF.x, 0.11, 0.12),
            0.03,
            CASTING,
        );
        lathe(
            b,
            v(0.0, DIFF.y + 0.04, 1.06),
            along_z,
            &[
                (0.0, 0.0),
                (0.0, 0.15),
                (0.0, 0.15),
                (0.16, 0.10),
                (0.16, 0.10),
                (0.16, 0.0),
            ],
            12,
            CASTING,
        );
        // Crankcase, split down the middle.
        rounded_box(
            b,
            v(0.0, 0.32, 0.86),
            Quat::IDENTITY,
            v(0.15, 0.15, 0.21),
            0.04,
            CASTING,
        );
    });
    b.with_gloss(0.35, |b| {
        // Finned barrels, two a side, and the heads capping them.
        for sx in [-1.0f32, 1.0] {
            for z in [0.76, 0.97] {
                let mut fins = vec![(0.0, 0.05)];
                for k in 0..4 {
                    let x = 0.02 + k as f32 * 0.03;
                    fins.extend_from_slice(&[
                        (x, 0.05),
                        (x, 0.074),
                        (x + 0.012, 0.074),
                        (x + 0.012, 0.05),
                    ]);
                }
                fins.push((0.14, 0.05));
                let mirrored: Vec<(f32, f32)> = if sx > 0.0 {
                    fins
                } else {
                    // Walked the other way round so the normals still face out.
                    fins.iter().rev().map(|&(x, r)| (-x, r)).collect()
                };
                lathe(b, v(0.15 * sx, 0.32, z), along_x, &mirrored, 10, ENGINE);
            }
            rounded_box(
                b,
                v(0.32 * sx, 0.32, 0.865),
                Quat::IDENTITY,
                v(0.035, 0.09, 0.2),
                0.02,
                ENGINE,
            );
        }
        // Fan shroud over the top, and the fan's scroll at its front.
        rounded_box(
            b,
            v(0.0, 0.53, 0.84),
            Quat::IDENTITY,
            v(0.22, 0.07, 0.15),
            0.05,
            ENGINE,
        );
        lathe(
            b,
            v(0.0, 0.56, 0.66),
            along_z,
            &[
                (0.0, 0.0),
                (0.0, 0.10),
                (0.0, 0.10),
                (0.06, 0.11),
                (0.06, 0.11),
                (0.06, 0.0),
            ],
            14,
            ENGINE,
        );
    });

    // Pleated air filter with a polished lid, on top at the back.
    b.with_gloss(0.2, |b| {
        let mut pleats = vec![(0.0, 0.0), (0.0, 0.075)];
        for k in 0..5 {
            let y = 0.012 + k as f32 * 0.018;
            pleats.extend_from_slice(&[(y, 0.085), (y + 0.009, 0.08)]);
        }
        pleats.push((0.10, 0.075));
        lathe(b, v(0.0, 0.60, 1.05), along_y, &pleats, 14, FILTER);
    });
    b.with_gloss(1.0, |b| {
        lathe(
            b,
            v(0.0, 0.70, 1.05),
            along_y,
            &[(0.0, 0.09), (0.012, 0.085), (0.02, 0.04), (0.022, 0.0)],
            14,
            CHROME,
        );
    });

    exhausts(b);
    radiator(b);
}

/// Headers out of the bottom of each head, swept back under the engine and
/// up to megaphone tips through the rear bumper.
fn exhausts(b: &mut MeshBuilder) {
    let v = Vec3::new;
    for sx in [-1.0f32, 1.0] {
        let m = |x: f32, y: f32, z: f32| v(x * sx, y, z);
        let tip = v(EXHAUST_TIP.x * sx, EXHAUST_TIP.y, EXHAUST_TIP.z);
        let start = tip - EXHAUST_AIM.normalize() * 0.16;
        let path = rounded(
            &[
                m(0.32, 0.22, 0.74),
                m(0.34, 0.12, 0.86),
                m(0.33, 0.12, 1.28),
                m(0.29, 0.30, 1.42),
                start,
            ],
            0.08,
            3,
        );
        b.with_gloss(0.8, |b| sweep(b, &path, 0.026, 7, HEADER));
        b.with_gloss(1.0, |b| {
            rod(b, start, tip, 0.032, 0.046, 10, CHROME);
        });
        b.with_gloss(0.0, |b| {
            rod(
                b,
                tip,
                tip + EXHAUST_AIM.normalize() * 0.002,
                0.04,
                0.04,
                10,
                SHADOW,
            );
        });
    }
}

/// The oil cooler: a core in a polished frame, leaning back above the engine
/// between the cage's backstays, with a fan behind it.
fn radiator(b: &mut MeshBuilder) {
    let v = Vec3::new;
    let lean = Quat::from_rotation_x(0.75);
    let at = v(0.0, 0.94, HOOP_Z + 0.36);
    b.with_gloss(0.8, |b| {
        rounded_box(b, at, lean, v(0.27, 0.16, 0.03), 0.01, ALLOY);
    });
    b.with_gloss(0.2, |b| {
        // The core stands a fraction proud on both faces, so it reads as a
        // dark grid inside the frame from either side.
        rounded_box(b, at, lean, v(0.24, 0.135, 0.034), 0.002, CORE);
        let fan_axis = lean * Vec3::Z;
        lathe(
            b,
            at + fan_axis * 0.035,
            Quat::from_rotation_arc(Vec3::X, fan_axis),
            &[
                (0.0, 0.0),
                (0.0, 0.12),
                (0.0, 0.12),
                (0.05, 0.12),
                (0.05, 0.12),
                (0.05, 0.0),
            ],
            14,
            TRIM,
        );
        // Hoses down to the engine.
        for sx in [-1.0f32, 1.0] {
            let low = at + lean * v(0.2 * sx, -0.14, 0.0);
            sweep(
                b,
                &rounded(
                    &[low, low - Vec3::Y * 0.2, v(0.14 * sx, 0.5, 0.95)],
                    0.08,
                    3,
                ),
                0.018,
                6,
                TRIM,
            );
        }
    });
}
