//! Bodywork and fittings: the painted nose, side pods and engine-bay panels,
//! and the bits bolted on - floor, firewall, skid plate, lights, mirrors,
//! livery and the whip flag.

use macroquad::math::{Quat, Vec3};

use super::frame::{HOOP_Z, REAR_TOP, ROOF_FRONT};
use super::palette::*;
use super::shapes::{flat, lathe, loft, mirrored, rounded_box, tube, Loft};
use crate::mesh::MeshBuilder;

/// Moulded panels: smooth, with a point repeated wherever an edge should
/// stay sharp.
const MOULDED: Loft = Loft {
    closed: true,
    caps: true,
    smooth: true,
};

/// The painted panels, built in white for the caller to tint.
pub(super) fn panels(paint: &mut MeshBuilder) {
    nose(paint);
    for sx in [-1.0f32, 1.0] {
        side_pod(paint, sx);
        bay_panel(paint, sx);
    }
}

/// Everything else on the body that keeps its own colour.
pub(super) fn fittings(b: &mut MeshBuilder, paint: &mut MeshBuilder) {
    let v = Vec3::new;
    b.with_gloss(0.5, |b| {
        // Floor pan and the firewall behind the seat, in bare aluminium.
        rounded_box(
            b,
            v(0.0, -0.012, -0.22),
            Quat::IDENTITY,
            v(0.42, 0.012, 0.58),
            0.006,
            ALLOY * 0.75,
        );
        // The firewall is painted dark so it does not read as a slab from
        // the chase camera, which looks straight at it.
        rounded_box(
            b,
            v(0.0, 0.47, HOOP_Z + 0.05),
            Quat::IDENTITY,
            v(0.42, 0.46, 0.008),
            0.004,
            ALLOY * 0.32,
        );
        // Skid plate under the nose.
        let plate = [
            v(-0.38, -0.025, -0.80),
            v(0.38, -0.025, -0.80),
            v(0.24, 0.07, -1.64),
            v(-0.24, 0.07, -1.64),
        ];
        let n = (plate[1] - plate[0]).cross(plate[3] - plate[0]).normalize();
        flat(b, &plate, if n.y < 0.0 { n } else { -n }, ALLOY * 0.9);
    });
    lights(b);
    livery(b);
    mirrors(b);
    whip(b, paint);
}

/// The nose: a wedge from the bumper up to the dash, its front a dark grille.
fn nose(b: &mut MeshBuilder) {
    // Half a section `w` wide from `bottom` to `top`: a flat floor, a crease,
    // then one sweep round the side and over a crowned top.
    let section = |w: f32, bottom: f32, top: f32| -> Vec<(f32, f32)> {
        let h = top - bottom;
        vec![
            (0.0, bottom),
            (w - 0.06, bottom),
            (w - 0.06, bottom),
            (w - 0.01, bottom + 0.06),
            (w, bottom + h * 0.45),
            (w - 0.012, bottom + h * 0.80),
            (w - 0.05, top - 0.025),
            (w * 0.55, top - 0.004),
            (0.0, top),
        ]
    };
    let sections = [
        (-1.67, section(0.27, 0.11, 0.37)),
        (-1.60, section(0.33, 0.08, 0.44)),
        (-1.40, section(0.385, 0.05, 0.50)),
        (-1.10, section(0.425, 0.02, 0.575)),
        (-0.80, section(0.445, 0.0, 0.655)),
    ];
    let rings: Vec<Vec<Vec3>> = sections
        .iter()
        .map(|(z, half)| mirrored(half, *z))
        .collect();
    b.with_gloss(1.0, |b| loft(b, &rings, MOULDED, Vec3::ONE));
}

/// A side pod between the wheels, closing in at either end.
fn side_pod(b: &mut MeshBuilder, sx: f32) {
    let shape = |outer: f32, top: f32| {
        [
            (0.40, -0.02),
            (0.40, -0.02),
            (outer - 0.05, -0.02),
            (outer - 0.05, -0.02),
            (outer - 0.01, 0.02),
            (outer, 0.08),
            (outer + 0.01, 0.18),
            (outer, top - 0.12),
            (outer - 0.02, top - 0.05),
            (outer - 0.06, top - 0.012),
            (outer - 0.10, top),
            (0.40, top),
            (0.40, top),
        ]
    };
    let stations = [
        (-0.78, shape(0.55, 0.40)),
        (-0.64, shape(0.62, 0.44)),
        (0.18, shape(0.62, 0.43)),
        (0.46, shape(0.53, 0.37)),
    ];
    let rings: Vec<Vec<Vec3>> = stations
        .iter()
        .map(|(z, pts)| pts.iter().map(|&(x, y)| Vec3::new(x * sx, y, *z)).collect())
        .collect();
    b.with_gloss(1.0, |b| loft(b, &rings, MOULDED, Vec3::ONE));
}

/// The engine bay's side panel, low between the main hoop and the tail.
fn bay_panel(b: &mut MeshBuilder, sx: f32) {
    let shape = |x: f32, top: f32| {
        [
            (x - 0.06, 0.03),
            (x - 0.06, 0.03),
            (x, 0.03),
            (x, 0.03),
            (x + 0.018, 0.09),
            (x + 0.022, top * 0.55),
            (x + 0.016, top - 0.05),
            (x - 0.015, top - 0.004),
            (x - 0.06, top),
            (x - 0.06, top),
        ]
    };
    let stations = [
        (HOOP_Z + 0.08, shape(0.46, 0.46)),
        (1.15, shape(0.44, 0.42)),
        (1.42, shape(0.39, 0.34)),
    ];
    let rings: Vec<Vec<Vec3>> = stations
        .iter()
        .map(|(z, pts)| pts.iter().map(|&(x, y)| Vec3::new(x * sx, y, *z)).collect())
        .collect();
    b.with_gloss(1.0, |b| loft(b, &rings, MOULDED, Vec3::ONE));
}

/// A round lamp pointing along `facing` (a unit vector), `radius` across.
fn lamp(b: &mut MeshBuilder, at: Vec3, facing: Vec3, radius: f32, lens: Vec3) {
    let rot = Quat::from_rotation_arc(Vec3::X, facing);
    b.with_gloss(0.6, |b| {
        lathe(
            b,
            at,
            rot,
            &[
                (-0.05, 0.0),
                (-0.05, radius * 0.6),
                (-0.02, radius),
                (0.0, radius * 1.04),
                (0.0, radius * 1.04),
                (0.0, radius * 0.88),
            ],
            12,
            TRIM,
        );
    });
    b.with_gloss(1.0, |b| {
        lathe(
            b,
            at,
            rot,
            &[(-0.004, radius * 0.88), (0.006, radius * 0.6), (0.01, 0.0)],
            12,
            lens,
        );
    });
}

fn lights(b: &mut MeshBuilder) {
    let v = Vec3::new;
    let ahead = Vec3::NEG_Z;
    for sx in [-1.0f32, 1.0] {
        // Headlights in the nose's front corners.
        lamp(b, v(0.19 * sx, 0.26, -1.672), ahead, 0.055, LENS);
        // Tail lights on the rear uprights.
        b.with_gloss(0.9, |b| {
            rounded_box(
                b,
                v(0.335 * sx, 0.46, 1.50),
                Quat::from_rotation_x(-0.1),
                v(0.045, 0.035, 0.02),
                0.008,
                TAIL_LENS,
            );
        });
    }
    // Dark grille across the nose, between the headlights.
    b.with_gloss(0.3, |b| {
        rounded_box(
            b,
            v(0.0, 0.25, -1.667),
            Quat::IDENTITY,
            v(0.11, 0.07, 0.008),
            0.004,
            TRIM,
        );
    });
    // Roof light bar: a housing across the front of the roof, four pods.
    let bar_y = ROOF_FRONT.y + 0.065;
    b.with_gloss(0.5, |b| {
        rounded_box(
            b,
            v(0.0, bar_y - 0.035, ROOF_FRONT.z + 0.005),
            Quat::IDENTITY,
            v(0.30, 0.012, 0.04),
            0.005,
            TRIM,
        );
    });
    for x in [-0.24, -0.08, 0.08, 0.24] {
        lamp(b, v(x, bar_y, ROOF_FRONT.z - 0.02), ahead, 0.04, LENS);
    }
}

/// A racing stripe along each pod's shoulder and a white number board on its
/// side - the livery is what makes it read as a race car, not a kit.
fn livery(b: &mut MeshBuilder) {
    for sx in [-1.0f32, 1.0] {
        let x = |x: f32| x * sx;
        // Stripe: along the pod's upper chamfer, a hair proud of it.
        let stripe = |z: f32, outer: f32, top: f32| {
            let lo = Vec3::new(x(outer + 0.006), top - 0.105, z);
            let hi = Vec3::new(x(outer - 0.016), top - 0.038, z);
            [lo, hi]
        };
        let rows = [stripe(-0.62, 0.62, 0.44), stripe(0.18, 0.62, 0.43)];
        let quad = [rows[0][0], rows[0][1], rows[1][1], rows[1][0]];
        let n = Vec3::new(sx * 0.95, 0.32, 0.0).normalize();
        b.with_gloss(1.0, |b| flat(b, &quad, n, LIVERY));
        // Number board on the flat of the pod.
        let px = x(0.634);
        let board = [
            Vec3::new(px, 0.07, -0.36),
            Vec3::new(px, 0.07, 0.02),
            Vec3::new(px, 0.27, 0.02),
            Vec3::new(px, 0.27, -0.36),
        ];
        b.with_gloss(0.8, |b| flat(b, &board, Vec3::X * sx, LIVERY));
        // A dark band through the board where a sponsor's name would go.
        let band = [
            Vec3::new(x(0.636), 0.12, -0.33),
            Vec3::new(x(0.636), 0.12, -0.01),
            Vec3::new(x(0.636), 0.15, -0.01),
            Vec3::new(x(0.636), 0.15, -0.33),
        ];
        b.with_gloss(0.8, |b| flat(b, &band, Vec3::X * sx, TRIM));
    }
}

fn mirrors(b: &mut MeshBuilder) {
    for sx in [-1.0f32, 1.0] {
        let root = Vec3::new(0.39 * sx, 0.78, -0.69);
        let head = Vec3::new(0.50 * sx, 0.80, -0.68);
        b.with_gloss(0.5, |b| {
            tube(b, root, head, 0.008, 5, TRIM);
            rounded_box(
                b,
                head + Vec3::new(0.03 * sx, 0.0, 0.0),
                Quat::from_rotation_y(0.2 * sx),
                Vec3::new(0.055, 0.035, 0.012),
                0.008,
                TRIM,
            );
        });
        b.with_gloss(1.0, |b| {
            let c = head + Vec3::new(0.03 * sx, 0.0, 0.0135);
            let r = Quat::from_rotation_y(0.2 * sx);
            let glass = [
                c + r * Vec3::new(-0.045, -0.026, 0.0),
                c + r * Vec3::new(0.045, -0.026, 0.0),
                c + r * Vec3::new(0.045, 0.026, 0.0),
                c + r * Vec3::new(-0.045, 0.026, 0.0),
            ];
            flat(b, &glass, r * Vec3::Z, CHROME);
        });
    }
}

/// The dune-buggy whip: a tall fibreglass aerial off the rear corner with a
/// pennant in the car's colour, so a car can be picked out over a crest.
fn whip(b: &mut MeshBuilder, paint: &mut MeshBuilder) {
    let base = Vec3::new(REAR_TOP.x, REAR_TOP.y + 0.02, REAR_TOP.z);
    let tip = base + Vec3::new(0.06, 1.95, 0.16);
    b.with_gloss(0.4, |b| {
        tube(
            b,
            base - Vec3::Y * 0.06,
            base + Vec3::Y * 0.10,
            0.016,
            6,
            TRIM,
        );
        tube(b, base, tip, 0.006, 4, TRIM);
    });
    let top = tip - Vec3::Y * 0.02;
    let low = tip - Vec3::Y * 0.28;
    let fly = tip + Vec3::new(0.02, -0.14, 0.40);
    paint.with_gloss(0.2, |p| {
        p.triangle(top, low, fly, Vec3::ONE, 1.0);
    });
}
