//! A closed side road: the barrier across it and the signs telling the field
//! so.
//!
//! What a road crew leaves across a closed road: a row of red and white
//! barrier boards right across the carriageway with amber lamps on them, a
//! "road closed" sign (a white disc in a red ring) on the middle board, a
//! no-entry sign either side facing the circuit, a taped fence across the
//! verges so the barrier cannot be driven round, and a line of cones along
//! the circuit's edge across the side road's mouth.

use super::*;
use crate::props::Shape;
use crate::world::structures::{Fork, HALF_WIDTH};

/// Barrier boards across the carriageway, and the width of each.
const BOARDS: usize = 4;
const BOARD_WIDTH: f32 = 4.2;
/// Stripes along each board's planks.
const STRIPES: usize = 8;
/// Heights of a board's two planks.
const PLANKS: [f32; 2] = [0.55, 1.0];
/// How far towards the circuit the no-entry signs stand from the barrier.
const SIGN_LEAD: f32 = 3.5;
const CONE: Vec3 = Vec3::new(0.96, 0.38, 0.06);
const PLATE: Vec3 = Vec3::new(0.45, 0.46, 0.47);
/// A traffic cone: its weighted base, and a box round its body.
const CONE_MASS: f32 = 4.0;
const CONE_SHAPE: [Shape; 2] = [
    Shape::new(Vec3::new(0.0, 0.03, 0.0), Vec3::new(0.22, 0.03, 0.22)),
    Shape::new(Vec3::new(0.0, 0.38, 0.0), Vec3::new(0.11, 0.34, 0.11)),
];

pub(super) fn build(batch: &mut Batcher, terrain: &Terrain, fork: &Fork) {
    let c = fork.closure();
    let prev = &fork.sections[fork.closure.saturating_sub(1)];
    // Facing back towards the circuit, where the field comes from.
    let facing = (prev.pos - c.pos).normalize_or_zero();
    let across = c.normal;
    let ground = |p: Vec2| terrain.height(p.x, p.y);
    let builder = batch.next(lift(c.pos, c.height));

    // The boards: two legs each, two striped planks, a lamp on top.
    for k in 0..BOARDS {
        let centre = (k as f32 + 0.5 - BOARDS as f32 * 0.5) * (BOARD_WIDTH + 0.5);
        for leg in [-1.0f32, 1.0] {
            let p = c.pos + across * (centre + leg * (BOARD_WIDTH * 0.5 - 0.25));
            let y = ground(p);
            oriented_box(
                builder,
                lift(p, y + 0.62),
                facing,
                Vec3::new(0.05, 0.62, 0.05),
                SIGN_WHITE * 0.85,
            );
            if leg < 0.0 {
                // A warning light, on day and night.
                builder.lamp(4.0, false, |builder| {
                    oriented_box(builder, lift(p, y + 1.33), facing, Vec3::splat(0.08), AMBER);
                });
            }
        }
        for &height in &PLANKS {
            for stripe in 0..STRIPES {
                let width = BOARD_WIDTH / STRIPES as f32;
                let lateral = centre - BOARD_WIDTH * 0.5 + (stripe as f32 + 0.5) * width;
                let p = c.pos + across * lateral + facing * 0.06;
                let colour = if (stripe + k) % 2 == 0 {
                    SIGN_RED
                } else {
                    SIGN_WHITE
                };
                oriented_box(
                    builder,
                    lift(p, ground(p) + height),
                    facing,
                    Vec3::new(width * 0.5, 0.13, 0.025),
                    colour,
                );
            }
        }
    }

    // "Road closed", over the middle of the barrier.
    let post = c.pos + facing * 0.15;
    let y = ground(post);
    oriented_box(
        builder,
        lift(post, y + 1.2),
        facing,
        Vec3::new(0.05, 1.2, 0.05),
        STEEL,
    );
    let face_at = lift(post + facing * 0.07, y + 2.05);
    disc(builder, face_at, facing, 0.5, PLATE);
    let nudge = |d: f32| face_at + Vec3::new(facing.x, 0.0, facing.y) * d;
    ring(builder, nudge(0.012), facing, (0.38, 0.49), SIGN_RED);
    disc(builder, nudge(0.012), facing, 0.385, SIGN_WHITE);

    // No entry, either side, a little towards the circuit.
    for side in [-1.0f32, 1.0] {
        let p = c.pos + across * (side * (HALF_WIDTH + 1.4)) + facing * SIGN_LEAD;
        let y = ground(p);
        oriented_box(
            builder,
            lift(p, y + 1.05),
            facing,
            Vec3::new(0.045, 1.05, 0.045),
            STEEL,
        );
        let centre = lift(p + facing * 0.06, y + 1.85);
        disc(builder, centre, facing, 0.42, PLATE);
        let front = centre + Vec3::new(facing.x, 0.0, facing.y) * 0.012;
        disc(builder, front, facing, 0.4, SIGN_RED);
        oriented_box(
            builder,
            front + Vec3::new(facing.x, 0.0, facing.y) * 0.01,
            facing,
            Vec3::new(0.27, 0.065, 0.006),
            SIGN_WHITE,
        );
    }

    // A taped fence across each verge, out past the embankment's edge.
    for side in [-1.0f32, 1.0] {
        let inner = BOARDS as f32 * 0.5 * (BOARD_WIDTH + 0.5);
        let outer = (c.extent + 1.0).max(inner + 2.0);
        let posts = ((outer - inner) / 2.0).ceil() as usize;
        for k in 0..=posts {
            let lateral = side * (inner + (outer - inner) * k as f32 / posts as f32);
            let p = c.pos + across * lateral;
            oriented_box(
                builder,
                lift(p, ground(p) + 0.55),
                facing,
                Vec3::new(0.04, 0.55, 0.04),
                SIGN_WHITE * 0.8,
            );
            if k < posts {
                let next = c.pos
                    + across * (side * (inner + (outer - inner) * (k + 1) as f32 / posts as f32));
                let mid = (p + next) * 0.5;
                let colour = if k % 2 == 0 { SIGN_RED } else { SIGN_WHITE };
                oriented_box(
                    builder,
                    lift(mid, (ground(p) + ground(next)) * 0.5 + 0.9),
                    facing,
                    Vec3::new(p.distance(next) * 0.5, 0.04, 0.01),
                    colour,
                );
            }
        }
    }

    // Cones across the mouth.
    for &p in &fork.cones {
        let y = ground(p);
        // A car knocks it flying - see `crate::props`.
        batch.props.add(
            lift(p, y),
            Quat::IDENTITY,
            CONE_MASS,
            &CONE_SHAPE,
            |builder| {
                oriented_box(
                    builder,
                    lift(p, y + 0.02),
                    facing,
                    Vec3::new(0.22, 0.02, 0.22),
                    Vec3::splat(0.08),
                );
                builder.limb(lift(p, y + 0.04), lift(p, y + 0.74), 0.17, 0.03, CONE);
                builder.limb(
                    lift(p, y + 0.33),
                    lift(p, y + 0.47),
                    0.118,
                    0.092,
                    SIGN_WHITE,
                );
            },
        );
    }
}
