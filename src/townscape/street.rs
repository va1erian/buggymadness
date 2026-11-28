//! A main street's furniture: pavements and kerbs either side of the
//! carriageway, street lamps, and a zebra crossing in a town's centre.

use macroquad::prelude::*;

use super::Batcher;
use crate::terrain::Terrain;
use crate::world::settlements::{Kind, Town, KERB, PAVEMENT};

/// How high a pavement stands over the ground under it, in metres. Drawn
/// only: the buggy drives over it on the ground the physics reads, so it is
/// kept to a kerb's height.
const RAISE: f32 = 0.09;
const PAVING: Vec3 = Vec3::new(0.56, 0.55, 0.52);
const KERBSTONE: Vec3 = Vec3::new(0.72, 0.71, 0.68);
/// Spacing of the street lamps along each side, in metres.
const LAMP_SPACING: f32 = 30.0;
const LAMP_HEIGHT: f32 = 6.2;
const IRON: Vec3 = Vec3::new(0.16, 0.17, 0.18);
const LAMP_GLOW: Vec3 = Vec3::new(1.0, 0.86, 0.55);

/// Adds `town`'s street furniture to `batch`.
pub(super) fn build(batch: &mut Batcher, terrain: &Terrain, town: &Town) {
    let ground = |p: Vec2| terrain.height(p.x, p.y);
    let point = |p: Vec2, lift: f32| Vec3::new(p.x, ground(p) + lift, p.y);

    // Pavements and kerbs, one quad per spine step and side.
    for pair in town.spine.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let at = Vec3::new(a.pos.x, a.height, a.pos.y);
        let builder = batch.next(at);
        for side in [1.0f32, -1.0] {
            let inner = |p: &crate::world::settlements::SpinePoint| p.pos + p.normal * side * KERB;
            let outer =
                |p: &crate::world::settlements::SpinePoint| p.pos + p.normal * side * PAVEMENT;
            let (ia, ib, oa, ob) = (inner(&a), inner(&b), outer(&a), outer(&b));
            let corners = [
                point(ia, RAISE),
                point(ib, RAISE),
                point(ob, RAISE),
                point(oa, RAISE),
            ];
            // Wound to face up whichever side of the road it is on.
            if side > 0.0 {
                builder.quad(corners[3], corners[2], corners[1], corners[0], PAVING, 1.0);
            } else {
                builder.quad(corners[0], corners[1], corners[2], corners[3], PAVING, 1.0);
            }
            // The kerb's face, towards the road.
            let (low_a, low_b) = (point(ia, -0.05), point(ib, -0.05));
            let (top_a, top_b) = (corners[0], corners[1]);
            if side > 0.0 {
                builder.quad(low_b, low_a, top_a, top_b, KERBSTONE, 1.0);
            } else {
                builder.quad(low_a, low_b, top_b, top_a, KERBSTONE, 1.0);
            }
        }
    }

    lamps(batch, town, &point);
    if town.kind != Kind::Village {
        crossing(batch, town);
    }
}

/// Street lamps along both sides, staggered, their heads leaning out over
/// the road.
fn lamps(batch: &mut Batcher, town: &Town, point: &dyn Fn(Vec2, f32) -> Vec3) {
    let mut travelled = 0.0;
    let mut next = LAMP_SPACING * 0.5;
    let mut side = 1.0f32;
    for pair in town.spine.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        travelled += a.pos.distance(b.pos);
        if travelled < next {
            continue;
        }
        next += LAMP_SPACING * 0.5;
        side = -side;
        let foot = point(a.pos + a.normal * side * (PAVEMENT - 0.7), 0.0);
        let out = Vec3::new(-a.normal.x, 0.0, -a.normal.y) * side;
        let yaw = Quat::from_rotation_y((-a.normal.y).atan2(a.normal.x));
        let builder = batch.next(foot);
        builder.box_at(
            foot + Vec3::Y * (LAMP_HEIGHT * 0.5),
            yaw,
            Vec3::ZERO,
            Vec3::new(0.08, LAMP_HEIGHT * 0.5, 0.08),
            IRON,
            1.0,
        );
        builder.box_at(
            foot + Vec3::Y * LAMP_HEIGHT + out * 0.8,
            yaw,
            Vec3::ZERO,
            Vec3::new(0.85, 0.05, 0.06),
            IRON,
            1.0,
        );
        builder.glowing(|builder| {
            builder.box_at(
                foot + Vec3::Y * (LAMP_HEIGHT - 0.18) + out * 1.5,
                yaw,
                Vec3::ZERO,
                Vec3::new(0.28, 0.1, 0.18),
                LAMP_GLOW,
                1.0,
            );
        });
    }
}

/// A zebra crossing across the main street at the town's centre.
fn crossing(batch: &mut Batcher, town: &Town) {
    let mid = town.spine[town.spine.len() / 2];
    let along = Vec2::new(mid.normal.y, -mid.normal.x);
    let yaw = Quat::from_rotation_y((-along.y).atan2(along.x));
    let builder = batch.next(Vec3::new(mid.pos.x, mid.height, mid.pos.y));
    let mut across = -KERB + 0.6;
    while across < KERB - 0.4 {
        let p = mid.pos + mid.normal * across;
        builder.box_at(
            Vec3::new(p.x, mid.height + 0.03, p.y),
            yaw,
            Vec3::ZERO,
            Vec3::new(1.6, 0.02, 0.25),
            Vec3::splat(0.93),
            1.0,
        );
        across += 1.0;
    }
}
