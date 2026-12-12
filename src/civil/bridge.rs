//! A bridge: its deck slab and parapets, railings, piers and abutments.

use super::*;
use crate::world::structures::{Structure, DECK_DEPTH, HALF_WIDTH};

/// Outer face of the parapet (and edge of the slab), from the centreline.
const EDGE: f32 = HALF_WIDTH + 0.6;
/// Parapet height over the road.
const PARAPET: f32 = 0.95;
/// Height of the railing's top rail over the road.
const RAIL: f32 = 1.4;
/// Pier spacing the span is divided into as near as it goes, in metres.
const PIER_SPACING: f32 = 22.0;
/// Shortest span that gets piers at all: under it the deck spans abutment to
/// abutment.
const MIN_PIERED: f32 = 28.0;
/// Least distance from the lower road's centreline an overpass's evenly
/// spaced piers keep, in metres: its own two lines of piers stand nearer.
const LOWER_PIER_CLEAR: f32 = 22.0;
/// Lateral offset of each of a pier's two columns.
const COLUMN: f32 = 5.0;
/// How far below the road an approach's parapet reaches, into its
/// embankment.
const APPROACH_FOOT: f32 = 1.6;

pub(super) fn build(batch: &mut Batcher, terrain: &Terrain, bridge: &Structure) {
    let sections = &bridge.sections;
    for (k, pair) in sections.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        let along = (b.pos - a.pos).normalize_or_zero();
        let builder = batch.next(at(a, 0.0, 0.0));
        // The slab's soffit, in its own shade.
        builder.with_light(0.55, 1.0, |builder| {
            face(
                builder,
                [
                    at(a, -EDGE, -DECK_DEPTH),
                    at(b, -EDGE, -DECK_DEPTH),
                    at(b, EDGE, -DECK_DEPTH),
                    at(a, EDGE, -DECK_DEPTH),
                ],
                CONCRETE * 0.85,
                -Vec3::Y,
            );
        });
        for side in [-1.0f32, 1.0] {
            parapet(builder, a, b, side, DECK_DEPTH);
            // A steel railing along the parapet's top.
            let rail = side * (HALF_WIDTH + 0.3);
            let mid = (at(a, rail, RAIL) + at(b, rail, RAIL)) * 0.5;
            let run = a.pos.distance(b.pos);
            oriented_box(
                builder,
                mid,
                along,
                Vec3::new(0.05, 0.04, run * 0.5 + 0.02),
                STEEL,
            );
            if k % 2 == 0 {
                let foot = at(a, rail, (PARAPET + RAIL) * 0.5);
                oriented_box(
                    builder,
                    foot,
                    along,
                    Vec3::new(0.04, (RAIL - PARAPET) * 0.5, 0.04),
                    STEEL,
                );
            }
        }
    }

    // Piers: over the lap's lower stretch, in two lines either side of it;
    // anywhere else, evenly along a long enough span - an overpass carried
    // on as a viaduct too, clear of the lower road.
    let length = bridge.length();
    if bridge.is_overpass() {
        for (p, soffit) in terrain.structures().piers() {
            if bridge.footprint(p).is_some() {
                column(batch, terrain, p, soffit, bridge);
            }
        }
    }
    if length >= MIN_PIERED {
        let under: Vec<Vec2> = terrain
            .structures()
            .underpasses()
            .flat_map(|u| u.sections.iter().map(|s| s.pos))
            .collect();
        let clear = |p: Vec2| {
            !bridge.is_overpass() || under.iter().all(|q| q.distance(p) > LOWER_PIER_CLEAR)
        };
        let spans = (length / PIER_SPACING).round().max(2.0) as usize;
        let along = crate::world::settlements::arc_lengths(sections);
        for k in 1..spans {
            let s = length * k as f32 / spans as f32;
            let i = along.partition_point(|&x| x < s).min(sections.len() - 1);
            if clear(sections[i].pos) {
                pier(batch, terrain, sections, i);
            }
        }
    }

    // Abutments under each end and the parapets run on along the approaches.
    let n = sections.len();
    if n >= 2 {
        for (end, next) in [
            (&sections[0], &sections[1]),
            (&sections[n - 1], &sections[n - 2]),
        ] {
            abutment(batch, terrain, end, next);
        }
    }
    // The parapets run on along each approach's own sections, bends and all,
    // where its walls are (see `Structures::build_walls`).
    for approach in &bridge.approaches {
        for pair in approach.windows(2) {
            let builder = batch.next(at(&pair[0], 0.0, 0.0));
            for side in [-1.0f32, 1.0] {
                parapet(builder, &pair[0], &pair[1], side, APPROACH_FOOT);
            }
        }
    }
}

/// One side's parapet from section `a` to `b`: its outer face (the slab's
/// edge, on the deck) reaching `foot` metres under the road, its inner face
/// and its top.
fn parapet(builder: &mut MeshBuilder, a: &CrossSection, b: &CrossSection, side: f32, foot: f32) {
    let outward = Vec3::new(a.normal.x, 0.0, a.normal.y) * side;
    let (edge, inner) = (side * EDGE, side * HALF_WIDTH);
    face(
        builder,
        [
            at(a, edge, -foot),
            at(b, edge, -foot),
            at(b, edge, PARAPET),
            at(a, edge, PARAPET),
        ],
        CONCRETE,
        outward,
    );
    face(
        builder,
        [
            at(a, inner, -0.1),
            at(b, inner, -0.1),
            at(b, inner, PARAPET),
            at(a, inner, PARAPET),
        ],
        CONCRETE * 0.95,
        -outward,
    );
    face(
        builder,
        [
            at(a, inner, PARAPET),
            at(b, inner, PARAPET),
            at(b, edge, PARAPET),
            at(a, edge, PARAPET),
        ],
        CONCRETE * 1.05,
        Vec3::Y,
    );
}

/// A pier under section `i`: two columns standing from below the ground (the
/// river bed, over water) to a cap beam under the slab.
fn pier(batch: &mut Batcher, terrain: &Terrain, sections: &[CrossSection], i: usize) {
    let c = &sections[i];
    let prev = &sections[i.saturating_sub(1)];
    let next = &sections[(i + 1).min(sections.len() - 1)];
    let along = (next.pos - prev.pos).normalize_or_zero();
    let cap_top = c.height - DECK_DEPTH;
    let builder = batch.next(at(c, 0.0, -DECK_DEPTH));
    builder.with_light(0.7, 1.0, |builder| {
        oriented_box(
            builder,
            at(c, 0.0, -DECK_DEPTH - 0.45),
            along,
            Vec3::new(COLUMN + 2.4, 0.45, 1.1),
            CONCRETE,
        );
        for side in [-1.0f32, 1.0] {
            let p = c.pos + c.normal * (side * COLUMN);
            let foot = terrain.cover_height(p.x, p.y) - 1.5;
            let top = cap_top - 0.85;
            if top <= foot {
                continue;
            }
            oriented_box(
                builder,
                lift(p, (foot + top) * 0.5),
                along,
                Vec3::new(0.8, (top - foot) * 0.5, 0.95),
                CONCRETE * 0.95,
            );
        }
    });
}

/// The abutment at the bridge's end `end` (`next` the next section onto the
/// deck): a block under the approach whose face closes the gap between the
/// road and the ground at the mouth.
fn abutment(batch: &mut Batcher, terrain: &Terrain, end: &CrossSection, next: &CrossSection) {
    let out = (end.pos - next.pos).normalize_or_zero();
    let reach = EDGE + 1.2;
    let ground = [-reach, 0.0, reach]
        .iter()
        .map(|&l| {
            let p = end.pos + end.normal * l;
            terrain.cover_height(p.x, p.y)
        })
        .fold(f32::INFINITY, f32::min);
    let (foot, top) = (ground - 1.5, end.height - 0.12);
    let builder = batch.next(at(end, 0.0, 0.0));
    if top > foot {
        oriented_box(
            builder,
            lift(end.pos + out * 1.2, (foot + top) * 0.5),
            out,
            Vec3::new(reach, (top - foot) * 0.5, 1.25),
            CONCRETE * 0.92,
        );
    }
}

/// One column of an overpass's pier at `p`, from below the ground under the
/// deck up to its soffit `soffit`, with a cap under the slab, square to the
/// deck.
fn column(batch: &mut Batcher, terrain: &Terrain, p: Vec2, soffit: f32, deck: &Structure) {
    let Some(at) = deck.locate(p) else {
        return;
    };
    let along = at.normal.perp();
    let foot = terrain.cover_height(p.x, p.y) - 1.0;
    let top = soffit - 0.6;
    if top <= foot {
        return;
    }
    let builder = batch.next(lift(p, top));
    builder.with_light(0.7, 1.0, |builder| {
        oriented_box(
            builder,
            lift(p, (foot + top) * 0.5),
            along,
            Vec3::new(0.8, (top - foot) * 0.5, 0.8),
            CONCRETE * 0.95,
        );
        oriented_box(
            builder,
            lift(p, soffit - 0.3),
            along,
            Vec3::new(1.4, 0.3, 1.2),
            CONCRETE,
        );
    });
}
