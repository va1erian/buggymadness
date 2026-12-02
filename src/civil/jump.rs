//! A jump: the timber faces closing each ramp's end over the river, and the
//! hazard boards along its lip.

use super::*;
use crate::world::structures::{Structure, HALF_WIDTH};

/// Weathered timber, for the ramps' end faces.
const TIMBER: Vec3 = Vec3::new(0.40, 0.30, 0.20);
const HAZARD_YELLOW: Vec3 = Vec3::new(0.95, 0.72, 0.08);
const HAZARD_BLACK: Vec3 = Vec3::new(0.08, 0.08, 0.08);
/// Spacing of the samples a face's top follows across the ramp, in metres.
const FACE_STEP: f32 = 0.75;
/// How far into the ground a face reaches below the natural ground.
const FOOTING: f32 = 0.8;

pub(super) fn build(batch: &mut Batcher, terrain: &Terrain, jump: &Structure) {
    let sections = &jump.sections;
    let n = sections.len();
    if n < 2 {
        return;
    }
    // The lip faces on over the gap; the landing faces back across it.
    for (end, inward, lip) in [
        (&sections[0], &sections[1], true),
        (&sections[n - 1], &sections[n - 2], false),
    ] {
        let toward = (inward.pos - end.pos).normalize_or_zero();
        let builder = batch.next(at(end, 0.0, 0.0));
        end_face(builder, terrain, end, toward);
        if lip {
            hazard_boards(builder, end, toward);
        }
    }
}

/// The face closing a ramp's end at `end` across its whole width, from the
/// stamped ground along the section (the ramp's surface and its banks)
/// down into the natural ground under it, lit towards `toward`.
fn end_face(builder: &mut MeshBuilder, terrain: &Terrain, end: &CrossSection, toward: Vec2) {
    let reach = end.extent;
    let steps = ((2.0 * reach) / FACE_STEP).ceil().max(1.0) as usize;
    let toward = Vec3::new(toward.x, 0.0, toward.y);
    let point = |k: usize| {
        let lateral = -reach + 2.0 * reach * k as f32 / steps as f32;
        end.pos + end.normal * lateral
    };
    for k in 0..steps {
        let (a, b) = (point(k), point(k + 1));
        let top = |p: Vec2| terrain.height(p.x, p.y);
        let foot = |p: Vec2| terrain.natural_height(p.x, p.y) - FOOTING;
        if top(a) <= foot(a) + FOOTING && top(b) <= foot(b) + FOOTING {
            continue;
        }
        face(
            builder,
            [
                lift(a, foot(a)),
                lift(b, foot(b)),
                lift(b, top(b)),
                lift(a, top(a)),
            ],
            TIMBER,
            toward,
        );
    }
}

/// Yellow and black boards along the lip, across the carriageway.
fn hazard_boards(builder: &mut MeshBuilder, end: &CrossSection, toward: Vec2) {
    const BOARD: f32 = 0.9;
    let along = Vec2::new(-toward.y, toward.x);
    let count = ((2.0 * HALF_WIDTH) / BOARD).floor() as usize;
    for k in 0..count {
        let lateral = -HALF_WIDTH + BOARD * (k as f32 + 0.5);
        let colour = if k % 2 == 0 {
            HAZARD_YELLOW
        } else {
            HAZARD_BLACK
        };
        oriented_box(
            builder,
            at(end, lateral, 0.02) - Vec3::new(toward.x, 0.0, toward.y) * 0.25,
            along,
            Vec3::new(0.25, 0.03, BOARD * 0.5),
            colour,
        );
    }
}
