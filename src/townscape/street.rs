//! A town's street furniture: pavements and kerbs either side of every
//! street's carriageway, street lamps, and a zebra crossing in its centre.

use macroquad::prelude::*;

use super::Batcher;
use crate::lights::Light;
use crate::mesh::MeshBuilder;
use crate::props::Shape;
use crate::terrain::Terrain;
use crate::world::settlements::{Kind, SpinePoint, Town, KERB, PAVEMENT};

/// How high a pavement stands over the ground under it, in metres. Drawn
/// only: the buggy drives over it on the ground the physics reads, so it is
/// kept to a kerb's height.
const RAISE: f32 = 0.09;
const PAVING: Vec3 = Vec3::new(0.56, 0.55, 0.52);
const KERBSTONE: Vec3 = Vec3::new(0.72, 0.71, 0.68);
/// Spacing of the street lamps along each side, in metres.
const LAMP_SPACING: f32 = 30.0;
const LAMP_HEIGHT: f32 = 6.2;
/// A street lamp's weight, in kilograms: a light alloy column, which a car
/// knocks over at a cost.
const LAMP_MASS: f32 = 120.0;
const IRON: Vec3 = Vec3::new(0.16, 0.17, 0.18);
const LAMP_GLOW: Vec3 = Vec3::new(1.0, 0.86, 0.55);
/// How much brighter than its colour a lit lamp head is - see
/// `mesh::light_flag`.
const LAMP_GAIN: f32 = 10.0;
/// How much light a lamp throws on the street under it.
const STREET_LIGHT: f32 = 6.0;

/// Adds `town`'s street furniture to `batch`.
pub(super) fn build(batch: &mut Batcher, terrain: &Terrain, town: &Town) {
    let ground = |p: Vec2| terrain.height(p.x, p.y);
    let point = |p: Vec2, lift: f32| Vec3::new(p.x, ground(p) + lift, p.y);

    let streets: Vec<&[SpinePoint]> = std::iter::once(&town.spine)
        .chain(&town.streets)
        .map(Vec::as_slice)
        .collect();
    // Where another street runs into this one there is no pavement or kerb
    // across its mouth.
    let mouth = |p: Vec2, own: usize| {
        streets.iter().enumerate().any(|(k, line)| {
            k != own
                && line.windows(2).any(|pair| {
                    crate::world::settlements::segment_distance(p, pair[0].pos, pair[1].pos)
                        < KERB + 0.5
                })
        })
    };
    // Pavements and kerbs, a strip per spine step and side.
    for (k, street) in streets.iter().enumerate() {
        for pair in street.windows(2) {
            street_step(batch, &ground, (&pair[0], &pair[1]), &|p| mouth(p, k));
        }
        lamps(batch, street, &point, &|p| mouth(p, k));
    }
    if town.kind != Kind::Village {
        crossing(batch, town);
    }
}

/// One step of a street's pavements and kerbs, both sides.
fn street_step(
    batch: &mut Batcher,
    ground: &dyn Fn(Vec2) -> f32,
    (a, b): (&SpinePoint, &SpinePoint),
    mouth: &dyn Fn(Vec2) -> bool,
) {
    let point = |p: Vec2, lift: f32| Vec3::new(p.x, ground(p) + lift, p.y);
    let (a, b) = (*a, *b);
    let at = Vec3::new(a.pos.x, a.height, a.pos.y);
    let builder = batch.next(at);
    for side in [1.0f32, -1.0] {
        let middle = (a.pos + b.pos) * 0.5 + a.normal * side * (KERB + PAVEMENT) * 0.5;
        if mouth(middle) {
            continue;
        }
        pavement(builder, ground, (&a, &b), side);
        // The kerb's face, towards the road.
        let inner = |p: &SpinePoint| p.pos + p.normal * side * KERB;
        let (ia, ib) = (inner(&a), inner(&b));
        let (low_a, low_b) = (point(ia, -0.05), point(ib, -0.05));
        let top = |p: Vec2, spine: &SpinePoint| {
            Vec3::new(p.x, paving_height(ground(p), spine.height), p.y)
        };
        let (top_a, top_b) = (top(ia, &a), top(ib, &b));
        if side > 0.0 {
            builder.quad(low_b, low_a, top_a, top_b, KERBSTONE, 1.0);
        } else {
            builder.quad(low_a, low_b, top_b, top_a, KERBSTONE, 1.0);
        }
    }
}

/// How far the ground may rise above the road before the pavement stops
/// climbing with it, in metres.
const PAVING_CLIMB: f32 = 0.3;
/// Strips a pavement is cut into across its width.
const PAVING_STRIPS: usize = 4;

/// The height of the pavement's top over ground at `ground`, beside a road
/// at `road`: on the ground, unless the ground rises into a bank, where it
/// stays at the road's level and so runs into the bank and under it.
///
/// A pavement that climbed every bank its street is cut through floated
/// over the slope as one flat quad from the kerb to the top, a pale ramp
/// the buggy drove straight through - only the ground is solid.
pub(super) fn paving_height(ground: f32, road: f32) -> f32 {
    ground.min(road + PAVING_CLIMB) + RAISE
}

/// One side's pavement between spine points `a` and `b`, cut into strips
/// across its width so it follows the ground under it.
fn pavement(
    builder: &mut MeshBuilder,
    ground: &dyn Fn(Vec2) -> f32,
    (a, b): (&SpinePoint, &SpinePoint),
    side: f32,
) {
    let at = |p: &SpinePoint, k: usize| {
        let across = KERB + (PAVEMENT - KERB) * k as f32 / PAVING_STRIPS as f32;
        let flat = p.pos + p.normal * side * across;
        Vec3::new(flat.x, paving_height(ground(flat), p.height), flat.y)
    };
    for k in 0..PAVING_STRIPS {
        let (ia, ib, oa, ob) = (at(a, k), at(b, k), at(a, k + 1), at(b, k + 1));
        // Wound to face up whichever side of the road it is on.
        if side > 0.0 {
            builder.quad(oa, ob, ib, ia, PAVING, 1.0);
        } else {
            builder.quad(ia, ib, ob, oa, PAVING, 1.0);
        }
    }
}

/// Street lamps along both sides of `street`, staggered, their heads leaning
/// out over the road - none in another street's mouth.
fn lamps(
    batch: &mut Batcher,
    street: &[SpinePoint],
    point: &dyn Fn(Vec2, f32) -> Vec3,
    mouth: &dyn Fn(Vec2) -> bool,
) {
    let mut travelled = 0.0;
    let mut next = LAMP_SPACING * 0.5;
    let mut side = 1.0f32;
    for pair in street.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        travelled += a.pos.distance(b.pos);
        if travelled < next {
            continue;
        }
        next += LAMP_SPACING * 0.5;
        side = -side;
        let at = a.pos + a.normal * side * (PAVEMENT - 0.7);
        if mouth(at) {
            continue;
        }
        let foot = point(at, 0.0);
        let out = Vec3::new(-a.normal.x, 0.0, -a.normal.y) * side;
        let yaw = Quat::from_rotation_y((-a.normal.y).atan2(a.normal.x));
        let head = foot + Vec3::Y * (LAMP_HEIGHT - 0.18) + out * 1.5;
        // The arm reaches out over the road along the lamp's own x axis.
        let reach = if (yaw * Vec3::X).dot(out) > 0.0 {
            1.0
        } else {
            -1.0
        };
        let shapes = [
            Shape::new(
                Vec3::Y * (LAMP_HEIGHT * 0.5 + 0.05),
                Vec3::new(0.09, LAMP_HEIGHT * 0.5 - 0.05, 0.09),
            ),
            Shape::new(
                Vec3::new(reach * 1.0, LAMP_HEIGHT - 0.1, 0.0),
                Vec3::new(1.0, 0.12, 0.15),
            ),
        ];
        batch.props.add(foot, yaw, LAMP_MASS, &shapes, |builder| {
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
            builder.lamp(LAMP_GAIN, true, |builder| {
                builder.box_at(
                    head,
                    yaw,
                    Vec3::ZERO,
                    Vec3::new(0.28, 0.1, 0.18),
                    LAMP_GLOW,
                    1.0,
                );
            });
        });
        batch.props.light(Light {
            pos: head - Vec3::Y * 0.12,
            colour: LAMP_GLOW,
            switched: true,
            halo: 1.6,
            power: STREET_LIGHT,
            reach: 22.0,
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
