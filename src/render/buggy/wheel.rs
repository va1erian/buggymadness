//! The wheel: a knobbly off-road tyre on a beadlock rim, built once in its own
//! frame (axle along +X, outer face towards +X) and placed per wheel.

use std::f32::consts::{FRAC_PI_2, TAU};

use macroquad::math::{Quat, Vec3};

use super::palette::*;
use super::shapes::{basis, flat, lathe, rod};
use crate::config::{WHEEL_RADIUS, WHEEL_WIDTH};
use crate::mesh::MeshBuilder;

/// Radius of the carcass under the tread blocks; the blocks stand proud of it
/// out to `WHEEL_RADIUS`, which is where the physics puts the contact patch.
const CARCASS: f32 = WHEEL_RADIUS - 0.024;
/// Half the tyre's width at its widest, the sidewall bulge.
const HALF: f32 = WHEEL_WIDTH * 0.5;
/// Where the tyre's bead meets the rim.
const BEAD: f32 = 0.205;
/// Tread pitches round the circumference.
const PITCHES: usize = 18;

/// The full wheel, for anything near enough to make out a tread block.
pub(super) fn wheel(b: &mut MeshBuilder) {
    b.with_gloss(0.12, |b| {
        lathe(b, Vec3::ZERO, Quat::IDENTITY, &carcass(), 28, RUBBER);
        tread(b);
    });
    rim(b, 24, true);
}

/// The distant wheel: a smooth tyre and a plain dished rim, about a sixth of
/// the vertices of [`wheel`].
pub(super) fn wheel_far(b: &mut MeshBuilder) {
    b.with_gloss(0.12, |b| {
        let profile: Vec<(f32, f32)> = carcass()
            .into_iter()
            .map(|(x, r)| (x, if r > CARCASS - 0.01 { WHEEL_RADIUS } else { r }))
            .collect();
        lathe(b, Vec3::ZERO, Quat::IDENTITY, &profile, 14, RUBBER * 1.3);
    });
    rim(b, 12, false);
}

/// The tyre's cross-section, inner bead round to the outer one: a tall,
/// rounded sidewall, the way an off-road tyre on a small rim stands.
fn carcass() -> Vec<(f32, f32)> {
    let w = HALF;
    let side = [
        (w * 0.77, BEAD),
        (w * 0.90, 0.24),
        (w * 0.985, 0.29),
        (w, 0.33),
        (w * 0.965, 0.36),
        (w * 0.87, CARCASS - 0.012),
        (w * 0.70, CARCASS - 0.002),
        (w * 0.30, CARCASS),
    ];
    let mut profile: Vec<(f32, f32)> = side.iter().map(|&(x, r)| (-x, r)).collect();
    profile.extend(side.iter().rev().map(|&(x, r)| (x, r)));
    profile
}

/// Tread blocks: a staggered centre row and a row of shoulder blocks either
/// side, half a pitch out of step with it, tapering towards their tops.
fn tread(b: &mut MeshBuilder) {
    let pitch = TAU / PITCHES as f32;
    for i in 0..PITCHES {
        let a = i as f32 * pitch;
        let centre_x = if i % 2 == 0 { 0.035 } else { -0.035 };
        knob(b, a, centre_x, 0.040, pitch * 0.24, CARCASS - 0.004);
        for side in [-1.0, 1.0] {
            knob(
                b,
                a + pitch * 0.5,
                side * HALF * 0.74,
                0.032,
                pitch * 0.22,
                CARCASS - 0.012,
            );
        }
    }
}

/// One tread block at angle `a` round the axle, `x` across the tread,
/// `half_w` wide and `half_arc` radians long, rooted at radius `root`.
fn knob(b: &mut MeshBuilder, a: f32, x: f32, half_w: f32, half_arc: f32, root: f32) {
    let corner = |da: f32, dx: f32, r: f32| {
        let (sin, cos) = (a + da).sin_cos();
        Vec3::new(x + dx, r * sin, r * cos)
    };
    let top = WHEEL_RADIUS;
    let taper = 0.78;
    let (w, l) = (half_w, half_arc);
    let (tw, tl) = (half_w * taper, half_arc * taper);
    // Base and top corners, going round the same way.
    let base = [
        corner(-l, -w, root),
        corner(-l, w, root),
        corner(l, w, root),
        corner(l, -w, root),
    ];
    let cap = [
        corner(-tl, -tw, top),
        corner(-tl, tw, top),
        corner(tl, tw, top),
        corner(tl, -tw, top),
    ];
    let (sin, cos) = a.sin_cos();
    let out = Vec3::new(0.0, sin, cos);
    flat(b, &cap, out, RUBBER_WORN);
    let middle = (base
        .iter()
        .chain(cap.iter())
        .fold(Vec3::ZERO, |s, &p| s + p))
        / 8.0;
    for k in 0..4 {
        let j = (k + 1) % 4;
        let quad = [base[k], base[j], cap[j], cap[k]];
        let n = (quad[1] - quad[0])
            .cross(quad[3] - quad[0])
            .normalize_or(out);
        let face_mid = (quad[0] + quad[1] + quad[2] + quad[3]) * 0.25;
        let n = if n.dot(face_mid - middle) < 0.0 {
            -n
        } else {
            n
        };
        flat(b, &quad, n, RUBBER);
    }
}

/// The rim, with `sides` facets round: a dished, dark six-spoke wheel behind
/// a polished beadlock ring - machined spoke faces on a black wheel - with
/// the brake disc showing between the spokes.
/// `detail` adds the beadlock bolts and the wheel nuts.
fn rim(b: &mut MeshBuilder, sides: usize, detail: bool) {
    let o = Quat::IDENTITY;
    let lip = HALF * 0.84;
    b.with_gloss(0.9, |b| {
        // Beadlock ring: outer edge, outer face, and its inner edge dropping
        // into the dish.
        lathe(
            b,
            Vec3::ZERO,
            o,
            &[
                (lip - 0.03, BEAD + 0.04),
                (lip, BEAD + 0.04),
                (lip, BEAD + 0.04),
                (lip, BEAD - 0.012),
                (lip, BEAD - 0.012),
                (lip - 0.02, BEAD - 0.016),
            ],
            sides,
            ALLOY,
        );
    });
    b.with_gloss(0.55, |b| {
        // The barrel, seen from outside: facing the axle, stepping down into
        // the dish.
        lathe(
            b,
            Vec3::ZERO,
            o,
            &[
                (lip - 0.02, BEAD - 0.016),
                (0.02, BEAD - 0.02),
                (0.02, BEAD - 0.02),
                (0.02, BEAD - 0.045),
            ],
            sides,
            RIM,
        );
        // Spokes, from the barrel in to the centre, dished outwards.
        for k in 0..6 {
            let a = k as f32 / 6.0 * TAU;
            let dir = Vec3::new(0.0, a.sin(), a.cos());
            let (from, to) = (
                dir * 0.06 + Vec3::X * 0.055,
                dir * (BEAD - 0.03) + Vec3::X * 0.02,
            );
            let (side, _) = basis((to - from).normalize());
            let span = side * 0.018;
            let depth = Vec3::X * 0.012;
            let tip = side * 0.026;
            let corners = [from - span, from + span, to + tip, to - tip];
            flat(b, &corners.map(|p| p + depth), Vec3::X, SPOKE);
            for (p, q) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
                let (p, q) = (corners[p], corners[q]);
                let quad = [p + depth, q + depth, q - depth, p - depth];
                let n = ((p + q) * 0.5 - (from + to) * 0.5).normalize_or(Vec3::Y);
                flat(b, &quad, n, RIM);
            }
        }
        // Centre hub and cap.
        lathe(
            b,
            Vec3::ZERO,
            o,
            &[
                (0.03, 0.075),
                (0.068, 0.072),
                (0.068, 0.072),
                (0.068, 0.05),
                (0.068, 0.05),
                (0.088, 0.036),
                (0.092, 0.0),
            ],
            sides / 2,
            SPOKE,
        );
    });

    // Brake disc, and the dark of the wheel's inside behind it so the gaps
    // between the spokes read as depth rather than as the far side's tyre.
    b.with_gloss(0.7, |b| {
        lathe(
            b,
            Vec3::ZERO,
            o,
            &[(-0.02, 0.17), (-0.02, 0.07)],
            sides,
            STEEL,
        );
    });
    b.with_gloss(0.0, |b| {
        lathe(
            b,
            Vec3::ZERO,
            o,
            &[(-0.06, BEAD - 0.02), (-0.06, 0.0)],
            sides / 2,
            SHADOW,
        );
    });

    if detail {
        b.with_gloss(0.9, |b| {
            // Bolt heads round the beadlock ring: too small to be worth a
            // lathe each, so a raised square apiece.
            for k in 0..16 {
                let a = (k as f32 + 0.5) / 16.0 * TAU;
                let (sin, cos) = a.sin_cos();
                let (radial, along) = (Vec3::new(0.0, sin, cos), Vec3::new(0.0, cos, -sin));
                let at = Vec3::new(lip + 0.006, 0.0, 0.0) + radial * (BEAD + 0.014);
                let (r, t) = (radial * 0.0065, along * 0.0065);
                flat(
                    b,
                    &[at - r - t, at - r + t, at + r + t, at + r - t],
                    Vec3::X,
                    CHROME,
                );
            }
            for k in 0..5 {
                let a = k as f32 / 5.0 * TAU + FRAC_PI_2;
                let at = Vec3::new(0.068, 0.06 * a.sin(), 0.06 * a.cos());
                rod(b, at, at + Vec3::X * 0.016, 0.011, 0.009, 6, CHROME);
            }
        });
    }
}
