//! Figure-eight candidate loops: two lobes joined through one crossing, where the lap later passes over itself on a bridge.
//!
//! The blobs the rest of [`super`] lays out can never cross themselves. A
//! figure eight crosses itself exactly once, on purpose: its outline is a
//! lemniscate of Gerono - two lobes either side of a centre both passes run
//! through, at 68-90 degrees to each other - and the two passes through the
//! centre are laid as straight arms, [`ARM`] metres either way, rather than
//! left to A*, so the crossing is where and at the angle the shape says.
//! Only the lobes are routed, and the ground round the crossing is exempt
//! from the crowding cost and from the closest-approach test that keep the
//! rest of the lap from running back alongside itself. What is built is
//! checked again: it must cross itself exactly once, at
//! [`crate::world::road_geometry::CROSSING_ANGLES`].
//!
//! [`crate::world::road_geometry::hold_levels`] then lifts one stretch over
//! the other at the crossing, and the deck that carries it is a
//! [`crate::world::structures::Kind::Overpass`].

use std::f32::consts::{FRAC_PI_2, PI};

use super::routing::{route_leg, snap, untangle, world_cell, Crowding};
use super::*;
use crate::world::road_geometry::{the_crossing, LEVEL_REACH};

/// Chance a seed lays its lap out as a figure eight. One constant, so a
/// later step can make it a generation parameter.
pub(crate) const CROSSING_CHANCE: f32 = 0.4;
/// Seeded candidate figure eights considered.
const CANDIDATES: usize = 36;
/// Length of each straight arm out of the crossing, in metres: the ramps
/// that part the two levels, and room past them for the lobes to turn.
const ARM: f32 = LEVEL_REACH + 40.0;
/// Range of the lap length a candidate's outline is scaled to, in metres.
const LENGTH: (f32, f32) = (2700.0, 3500.0);
/// Range of the angle each pass makes with the eight's long axis, in
/// radians (34-56 degrees): the crossing is twice that, or its supplement,
/// between 68 and 90 degrees.
const HALF_ANGLE: (f32, f32) = (0.593, 0.977);
/// Most lobe control points one candidate may skip.
const MAX_SKIPPED: usize = 2;
/// Score per radian the crossing is squarer than 60 degrees.
const SQUARE_BONUS: f32 = 2.0;

const CHOICE_SALT: u64 = 0xC1C0_17A0_8888_0002;
const SHAPE_SALT: u64 = 0xC1C0_17A0_8888_0003;

/// Whether `seed` lays its lap out as a figure eight: [`CROSSING_CHANCE`],
/// or always (`CROSSING=1`) or never (`CROSSING=0`) when that is set.
pub(crate) fn chosen(seed: u64) -> bool {
    match std::env::var("CROSSING").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => Rng::new(seed ^ CHOICE_SALT).next_f32() < CROSSING_CHANCE,
    }
}

/// A figure eight's outline: a lemniscate of Gerono round `centre`, its
/// lobes `reach` metres out either way along `axis`.
#[derive(Clone)]
struct Eight {
    centre: Vec2,
    axis: Vec2,
    /// How far each lobe reaches along the axis: towards `+axis`, then `-axis`.
    reach: [f32; 2],
    /// Tangent of the angle each pass makes with the axis.
    slope: f32,
}

impl Eight {
    /// The outline at parameter `t`: through the centre at `t = pi/2` (into
    /// the `-axis` lobe) and at `3pi/2` (into the `+axis` lobe).
    fn point(&self, t: f32) -> Vec2 {
        let (s, c) = t.sin_cos();
        let r = if c >= 0.0 {
            self.reach[0]
        } else {
            self.reach[1]
        };
        self.centre + self.axis * (r * c) + self.axis.perp() * (r * self.slope * s * c)
    }

    fn outline(&self, samples: usize) -> Vec<Vec2> {
        (0..samples)
            .map(|i| self.point(i as f32 / samples as f32 * std::f32::consts::TAU))
            .collect()
    }

    /// Direction of each pass through the centre, in lap order.
    fn passes(&self) -> [Vec2; 2] {
        let a = self.slope.atan();
        let (u, v) = (self.axis, self.axis.perp());
        [-u * a.cos() - v * a.sin(), u * a.cos() - v * a.sin()]
    }

    fn perimeter(&self) -> f32 {
        let outline = self.outline(240);
        (0..outline.len())
            .map(|i| outline[i].distance(outline[(i + 1) % outline.len()]))
            .sum()
    }
}

fn random_eight(rng: &mut Rng) -> Eight {
    let angle = rng.range(0.0, std::f32::consts::TAU);
    let mut eight = Eight {
        centre: Vec2::ZERO,
        axis: Vec2::new(angle.cos(), angle.sin()),
        reach: [1.0, rng.range(0.75, 1.3)],
        slope: rng.range(HALF_ANGLE.0, HALF_ANGLE.1).tan(),
    };
    let scale = rng.range(LENGTH.0, LENGTH.1) / eight.perimeter();
    eight.reach = eight.reach.map(|r| r * scale);
    let reach = (ROUTE_RESOLUTION as f32 / 2.0 - EDGE_MARGIN_CELLS as f32 - 8.0) * ROUTE_SPACING
        - eight.reach[0].max(eight.reach[1]);
    eight.centre = Vec2::new(rng.range(-reach, reach), rng.range(-reach, reach));
    eight
}

/// The circuit's centreline as a figure eight, or `None` if no candidate
/// could be routed and built crossing itself once: see the module docs.
pub(crate) fn generate(terrain: &Terrain) -> Option<Vec<Vec2>> {
    let mut rng = Rng::new(terrain.seed ^ SHAPE_SALT);
    let mut shapes: Vec<(f32, Eight)> = (0..CANDIDATES)
        .map(|_| random_eight(&mut rng))
        .filter_map(|eight| prescore_outline(terrain, &eight.outline(240)).map(|s| (s, eight)))
        .collect();
    shapes.sort_by(|a, b| b.0.total_cmp(&a.0));
    let cells = RouteCells::build(terrain);
    let cells = &cells;
    let mut best: Option<Routed> = None;
    for (round, batch) in shapes.chunks(ROUTED).enumerate() {
        let scored: Vec<Option<Routed>> = std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|(_, eight)| scope.spawn(move || route_and_score(terrain, cells, eight)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("figure-eight routing thread panicked"))
                .collect()
        });
        for routed in scored.into_iter().flatten() {
            if best.as_ref().is_none_or(|b| routed.score > b.score) {
                best = Some(routed);
            }
        }
        let toured = best.as_ref().is_some_and(|b| b.toured);
        if toured || (best.is_some() && round + 1 >= TOUR_BATCHES) {
            break;
        }
    }
    best.map(|b| b.points)
}

/// Whether the ground at `p` can carry a crossing's arm: dry, clear of a
/// river, and not steep.
fn fit_for_arm(terrain: &Terrain, p: Vec2) -> bool {
    terrain.height(p.x, p.y) > WATER_LEVEL + 1.5
        && !terrain.near_river(p, 16.0)
        && terrain.steepness(p.x, p.y) < 0.35
}

/// Points every routing cell's width along a straight line, both ends
/// included.
fn straight(from: Vec2, to: Vec2) -> Vec<Vec2> {
    let steps = ((from.distance(to) / ROUTE_SPACING).ceil() as usize).max(1);
    (0..=steps)
        .map(|k| from.lerp(to, k as f32 / steps as f32))
        .collect()
}

/// Routes one figure eight: two straight arms through the crossing, each
/// lobe's control points joined by A*. Returned with how many control points
/// had to be skipped.
fn route_eight(terrain: &Terrain, cells: &RouteCells, eight: &Eight) -> Option<(Vec<Vec2>, usize)> {
    let (cx, cz) = snap(terrain, eight.centre);
    let centre = roads::cell_world(cx, cz);
    let passes = eight.passes();
    let cell_at = |p: Vec2| world_cell(p);
    let world = |c: (usize, usize)| roads::cell_world(c.0, c.1);
    let arms: Vec<((usize, usize), (usize, usize))> = passes
        .iter()
        .map(|&d| (cell_at(centre - d * ARM), cell_at(centre + d * ARM)))
        .collect();
    for &(a, b) in &arms {
        if !straight(world(a), world(b))
            .iter()
            .all(|&p| fit_for_arm(terrain, p))
        {
            return None;
        }
    }
    // Each lobe's control points, between the two arms it joins.
    let lobe = |from: f32| -> Vec<(usize, usize)> {
        let length = eight.perimeter() * 0.5;
        let count = ((length / CONTROL_SPACING).round() as usize).clamp(3, 9);
        (0..count)
            .map(|k| eight.point(from + PI * (k as f32 + 1.0) / (count as f32 + 1.0)))
            .filter(|p| p.distance(eight.centre) > ARM + 60.0)
            .map(|p| snap(terrain, p))
            .collect()
    };
    let lobes = [lobe(FRAC_PI_2), lobe(FRAC_PI_2 * 3.0)];

    let mut crowding = Crowding::exempting(centre, ARM);
    for &(a, b) in &arms {
        crowding.mark(&straight(world(a), world(b)));
    }
    let mut loop_points: Vec<Vec2> = Vec::new();
    let mut skipped = 0;
    for (pass, lobe) in lobes.iter().enumerate() {
        let (start, end) = arms[pass];
        if !loop_points.is_empty() {
            loop_points.pop();
        }
        loop_points.extend(straight(world(start), world(end)));
        // Round the lobe to the next arm's start.
        let goal = arms[(pass + 1) % 2].0;
        let mut a = end;
        for (k, &b) in lobe.iter().chain(std::iter::once(&goal)).enumerate() {
            if a == b {
                continue;
            }
            let Some(leg) = route_leg(terrain, cells, &crowding, a, b) else {
                if k == lobe.len() || skipped == MAX_SKIPPED {
                    return None;
                }
                skipped += 1;
                continue;
            };
            crowding.mark(&leg);
            loop_points.pop();
            loop_points.extend(leg);
            a = b;
        }
    }
    // The last leg ends where the first arm began.
    if loop_points.len() > 1 && loop_points[0].distance(loop_points[loop_points.len() - 1]) < 1.0 {
        loop_points.pop();
    }
    (loop_points.len() >= 8).then(|| (untangle(loop_points), skipped))
}

/// [`Route::closest_approach`] of the closed loop `points`, leaving out any
/// two points both within `exempt` of `centre`, where the lap crosses itself.
pub(crate) fn approach_beyond(points: &[Vec2], centre: Vec2, exempt: f32) -> f32 {
    const STEP: f32 = 10.0;
    const NEIGHBOURS: f32 = 150.0;
    let Some(route) = Route::new(points.to_vec(), true) else {
        return 0.0;
    };
    let length = route.length();
    let samples: Vec<(f32, Vec2)> = (0..)
        .map(|i| i as f32 * STEP)
        .take_while(|&s| s < length)
        .map(|s| (s, route.at(s).0))
        .collect();
    let mut closest = f32::INFINITY;
    for (i, &(si, pi)) in samples.iter().enumerate() {
        let near_i = pi.distance(centre) < exempt;
        for &(sj, pj) in &samples[i + 1..] {
            let apart = (sj - si).min(length - (sj - si));
            if apart < NEIGHBOURS || (near_i && pj.distance(centre) < exempt) {
                continue;
            }
            closest = closest.min(pi.distance(pj));
        }
    }
    closest
}

/// Routes one figure eight and scores what would be built, as
/// `route_and_score` does a blob - but its one crossing is required, not
/// thrown out, and exempt from the closest-approach test.
fn route_and_score(terrain: &Terrain, cells: &RouteCells, eight: &Eight) -> Option<Routed> {
    let (points, skipped) = route_eight(terrain, cells, eight)?;
    let points = roads::simplify_closed(&points, roads::SIMPLIFY_EPSILON);
    let built: Vec<Vec2> =
        crate::world::road_geometry::circuit_stations(terrain, &points, &RACE, &[])
            .iter()
            .map(|s| s.pos)
            .collect();
    let crossing = the_crossing(&built)?;
    let approach = approach_beyond(&built, crossing.point, ARM);
    if approach < MIN_APPROACH || sharpest_turn(&built) > RACE.max_curvature * MAX_KINK {
        return None;
    }
    let route = Route::new(built.clone(), true)?;
    let score = score_lap(terrain, &built, &route, approach) - skipped as f32 * SKIP_PENALTY
        + (crossing.angle - CROSSING_ANGLES_MIN) * SQUARE_BONUS;
    let toured = biome_tour(terrain, &built, TOUR_MIN_RUN).0 >= TOUR_BIOMES;
    Some(Routed {
        score,
        points,
        toured,
    })
}

const CROSSING_ANGLES_MIN: f32 = crate::world::road_geometry::CROSSING_ANGLES.0;
