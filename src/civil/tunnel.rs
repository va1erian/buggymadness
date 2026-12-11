//! A tunnel: its lining, lamps and the two portals - for a rock bore, the
//! lining of the stubs behind its portals only (see [`super::cave`]).

use super::*;
use crate::lights::Light;
use crate::world::structures::{Structure, HALF_WIDTH, TUNNEL_CLEAR};

/// The lining's inner face across the bore, `(lateral, up)` from one foot of
/// the wall over the crown to the other.
const INNER: [(f32, f32); 9] = [
    (-HALF_WIDTH, -0.4),
    (-HALF_WIDTH, 4.3),
    (-7.9, 5.4),
    (-5.0, 6.0),
    (0.0, TUNNEL_CLEAR),
    (5.0, 6.0),
    (7.9, 5.4),
    (HALF_WIDTH, 4.3),
    (HALF_WIDTH, -0.4),
];
/// Its outer face, a lining's thickness further out.
const OUTER: [(f32, f32); 9] = [
    (-HALF_WIDTH - 0.6, -0.4),
    (-HALF_WIDTH - 0.6, 4.5),
    (-8.3, 6.0),
    (-5.2, 6.6),
    (0.0, TUNNEL_CLEAR + 0.6),
    (5.2, 6.6),
    (8.3, 6.0),
    (HALF_WIDTH + 0.6, 4.5),
    (HALF_WIDTH + 0.6, -0.4),
];
/// How far either side of the bore a portal's headwall reaches.
const HEADWALL: f32 = HALF_WIDTH + 4.5;
/// Where a headwall's wing walls begin, either side: just past the ground
/// the overlay's narrow stamp touches.
const WING: f32 = HALF_WIDTH + 2.5;
/// How far a headwall stands proud of the hill, towards the approach.
const PROUD: f32 = 0.7;
/// Spacing of the lamps along the bore, in strips (2 m each).
const LAMP_EVERY: usize = 3;

const TILE: Vec3 = Vec3::new(0.66, 0.65, 0.60);
const CROWN: Vec3 = Vec3::new(0.32, 0.32, 0.33);
const LAMP: Vec3 = Vec3::new(1.0, 0.92, 0.72);
/// How much brighter than its colour a lamp's face is - see
/// `mesh::light_flag`.
const LAMP_GAIN: f32 = 6.0;
/// How much light a lamp throws on the lining and the road under it.
const TUNNEL_LIGHT: f32 = 3.0;

pub(super) fn build(batch: &mut Batcher, terrain: &Terrain, tunnel: &Structure) {
    let sections = &tunnel.sections;
    // A rock bore keeps its lining only in the stubs behind its portals.
    let lined = crate::world::caves::lined_strips(tunnel);
    for (k, pair) in sections.windows(2).enumerate() {
        if !lined[k] {
            continue;
        }
        let (a, b) = (&pair[0], &pair[1]);
        let axis = (at(a, 0.0, 3.0) + at(b, 0.0, 3.0)) * 0.5;
        let along = (b.pos - a.pos).normalize_or_zero();
        let builder = batch.next(axis);
        // Inside, the sky is a long way off: what light there is comes
        // from the lamps.
        builder.with_light(0.4, 0.0, |builder| {
            for seg in 0..INNER.len() - 1 {
                let (p, q) = (INNER[seg], INNER[seg + 1]);
                let quad = [
                    at(a, p.0, p.1),
                    at(b, p.0, p.1),
                    at(b, q.0, q.1),
                    at(a, q.0, q.1),
                ];
                let centre = (quad[0] + quad[2]) * 0.5;
                let wall = seg == 0 || seg == INNER.len() - 2;
                face(
                    builder,
                    quad,
                    if wall { TILE } else { CROWN },
                    axis - centre,
                );
            }
        });
        for seg in 0..OUTER.len() - 1 {
            let (p, q) = (OUTER[seg], OUTER[seg + 1]);
            let quad = [
                at(a, p.0, p.1),
                at(b, p.0, p.1),
                at(b, q.0, q.1),
                at(a, q.0, q.1),
            ];
            let centre = (quad[0] + quad[2]) * 0.5;
            face(builder, quad, CONCRETE, centre - axis);
        }
        if k % LAMP_EVERY == LAMP_EVERY / 2 {
            // Lit day and night: a tunnel is dark whatever the hour.
            builder.lamp(LAMP_GAIN, false, |builder| {
                for side in [-1.0f32, 1.0] {
                    oriented_box(
                        builder,
                        at(a, side * 7.6, 5.25),
                        along,
                        Vec3::new(0.2, 0.08, 1.0),
                        LAMP,
                    );
                }
            });
            for side in [-1.0f32, 1.0] {
                batch.light(Light {
                    pos: at(a, side * 7.6, 5.15),
                    colour: LAMP,
                    switched: false,
                    halo: 0.6,
                    power: TUNNEL_LIGHT,
                    reach: 15.0,
                });
            }
        }
    }
    let n = sections.len();
    if n >= 2 {
        portal(batch, terrain, &sections[0], &sections[1]);
        portal(batch, terrain, &sections[n - 1], &sections[n - 2]);
    }
}

/// The headwall at the mouth `end`, `inside` being the next section into the
/// bore: a stone face across the cutting's end, from below the road to just
/// over the hill, with the bore's arch through it.
fn portal(batch: &mut Batcher, terrain: &Terrain, end: &CrossSection, inside: &CrossSection) {
    let out = (end.pos - inside.pos).normalize_or_zero();
    let road = end.height;
    let point =
        |lateral: f32, y: f32, off: f32| lift(end.pos + end.normal * lateral + out * off, y);
    // Over the bore the wall reaches up to the hill (the ground is drawn
    // away under it - see `ribbon::Kind::Cover`), and at least a little over
    // the lining's crown; past the bore's width it falls away as a wing wall
    // to just over the ground at its ends.
    let hill = |lateral: f32| {
        [0.0, PROUD + 0.5]
            .iter()
            .map(|&off| {
                let p = end.pos + end.normal * lateral + out * off;
                terrain.natural_height(p.x, p.y)
            })
            .fold(f32::NEG_INFINITY, f32::max)
            + 0.4
    };
    let crown = |lateral: f32| hill(lateral).max(road + TUNNEL_CLEAR + 1.4);
    let top = |lateral: f32| {
        if lateral.abs() <= WING {
            return crown(lateral);
        }
        let f = (lateral.abs() - WING) / (HEADWALL - WING);
        let shoulder = crown(WING * lateral.signum());
        (shoulder + (hill(lateral) - shoulder) * f).max(road + 1.0)
    };
    // Lateral stations across the wall, with their foot: under the arch the
    // lining's outer face, outside it the ground well below the road.
    let mut across: Vec<(f32, f32)> = Vec::new();
    let flank = |from: f32, to: f32, out: &mut Vec<(f32, f32)>| {
        for k in 0..=4 {
            out.push((from + (to - from) * k as f32 / 4.0, road - 1.0));
        }
    };
    flank(-HEADWALL, OUTER[0].0, &mut across);
    across.extend(
        OUTER[1..OUTER.len() - 1]
            .iter()
            .map(|&(l, up)| (l, road + up)),
    );
    let mut right = Vec::new();
    flank(OUTER[OUTER.len() - 1].0, HEADWALL, &mut right);
    across.extend(right);

    let builder = batch.next(lift(end.pos, road + 4.0));
    let out3 = Vec3::new(out.x, 0.0, out.y);
    for pair in across.windows(2) {
        let ((l0, foot0), (l1, foot1)) = (pair[0], pair[1]);
        if (l1 - l0).abs() < 1e-3 {
            continue;
        }
        let (top0, top1) = (top(l0), top(l1));
        let (front, back) = (PROUD, -0.3);
        face(
            builder,
            [
                point(l0, foot0, front),
                point(l1, foot1, front),
                point(l1, top1, front),
                point(l0, top0, front),
            ],
            STONE,
            out3,
        );
        face(
            builder,
            [
                point(l0, foot0, back),
                point(l1, foot1, back),
                point(l1, top1, back),
                point(l0, top0, back),
            ],
            STONE,
            -out3,
        );
        face(
            builder,
            [
                point(l0, top0, front),
                point(l1, top1, front),
                point(l1, top1, back),
                point(l0, top0, back),
            ],
            STONE * 0.9,
            Vec3::Y,
        );
        // The arch's soffit, under the wall.
        if l0.abs() < HALF_WIDTH + 0.7 && l1.abs() < HALF_WIDTH + 0.7 {
            face(
                builder,
                [
                    point(l0, foot0, front),
                    point(l1, foot1, front),
                    point(l1, foot1, back),
                    point(l0, foot0, back),
                ],
                CONCRETE * 0.8,
                -Vec3::Y,
            );
        }
    }
    // The arch's jambs, down to the road, and the lining's own end, where
    // it meets the back of the wall.
    for (lateral, top) in [OUTER[1], OUTER[OUTER.len() - 2]] {
        let toward = -Vec3::new(end.normal.x, 0.0, end.normal.y) * lateral.signum();
        face(
            builder,
            [
                point(lateral, road - 1.0, PROUD),
                point(lateral, road - 1.0, -0.3),
                point(lateral, road + top, -0.3),
                point(lateral, road + top, PROUD),
            ],
            CONCRETE * 0.8,
            toward,
        );
    }
    for seg in 0..INNER.len() - 1 {
        let quad = [
            at(end, INNER[seg].0, INNER[seg].1),
            at(end, OUTER[seg].0, OUTER[seg].1),
            at(end, OUTER[seg + 1].0, OUTER[seg + 1].1),
            at(end, INNER[seg + 1].0, INNER[seg + 1].1),
        ];
        face(builder, quad, CONCRETE * 0.8, out3);
    }
    // The wall's two ends.
    for lateral in [-HEADWALL, HEADWALL] {
        let toward = Vec3::new(end.normal.x, 0.0, end.normal.y) * lateral.signum();
        face(
            builder,
            [
                point(lateral, road - 1.0, PROUD),
                point(lateral, road - 1.0, -0.3),
                point(lateral, top(lateral), -0.3),
                point(lateral, top(lateral), PROUD),
            ],
            STONE,
            toward,
        );
    }
}
