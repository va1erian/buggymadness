//! The race circuit: one closed loop of road laid out on purpose for racing.
//!
//! The road network ([`super::roads`]) joins terrain features - passes, fords,
//! valley floors - and a lap picked out of it afterwards is whatever loop the
//! network happens to contain: often a thin spur with a hairpin at the end, or
//! a few hundred metres round a junction. A race wants the opposite priority:
//! the loop first, the terrain features second. So the circuit is planned as a
//! loop from the start:
//!
//! 1. **Shape.** Candidate loops are star-shaped blobs - a circle whose radius
//!    wobbles with a couple of low harmonics, so no two are the same shape and
//!    none crosses itself - dropped at seeded spots across a 4 km arena. Some
//!    seeds lay out figure eights instead ([`figure_eight`]), which cross
//!    themselves exactly once, on a bridge.
//! 2. **Pre-score.** Each candidate's outline is sampled for what a lap round
//!    it would cross: open water (bad), steep ground (bad), and how many
//!    different biome provinces it passes through (good - a lap should be a
//!    tour, not a few kilometres of one kind of country). This happens twice:
//!    first on the analytic terrain and the Worley provinces, before any
//!    ground is baked, to choose the country the lap will run in ([`scout`]);
//!    then on the ground baked round it, for that candidate and a few
//!    variations on it.
//! 3. **Route.** The best few are routed for real: control points round the
//!    outline are nudged onto dry, gentle ground and joined in order by the
//!    same A* solver the network uses, with the ground earlier legs took made
//!    expensive so a later leg can't run back alongside one.
//! 4. **Final score.** The routed loop is scored again on what was actually
//!    built - length, biome count, water, sharpest turn, how close two
//!    separate stretches come - and the best one kept.
//!
//! The result is only a centreline polyline. [`features`] then splices the
//! towns' street grids and the set pieces - hairpins, a corkscrew,
//! switchbacks up a cliff - into it, and [`super::road_geometry`] turns it
//! into a smooth closed spline with a smoothed, gently graded height profile.

use macroquad::math::Vec2;

use super::biomes::ARCHETYPES;
use super::roads::{self, RoadProfile, RouteCells, RouteGrid, EDGE_MARGIN_CELLS, ROUTE_SPACING};
use super::{Area, GenParams};
use crate::config::WATER_LEVEL;
use crate::noise::Rng;
use crate::route::Route;
use crate::terrain::Terrain;

mod dirt;
pub(crate) mod features;
pub(crate) mod figure_eight;
mod routing;
mod scout;
pub(crate) use dirt::*;
pub(crate) use features::Zone;
use routing::*;
pub(crate) use scout::{scout, Country, Ground};

/// Routing profile for the circuit: the graded road's width and curvature,
/// with a steeper aversion to grade, since every climb is driven flat out.
pub(crate) const RACE: RoadProfile = RoadProfile {
    name: "race",
    max_grade: 0.22,
    slope_weight: 90.0,
    cutfill_weight: 2.0,
    water_penalty: 600.0,
    biome_weight: 0.5,
    half_width: roads::GRADED.half_width,
    max_curvature: roads::GRADED.max_curvature,
};

/// Seeded candidate loops considered.
const CANDIDATES: usize = 48;
/// How many of the best pre-scored candidates are routed for real.
const ROUTED: usize = 6;
/// Range of a candidate's base radius, in metres, for the default lap
/// length: scaled by [`GenParams::lap_scale`].
const RADIUS: (f32, f32) = (340.0, 520.0);
/// Spacing of a candidate's control points along its outline, in metres.
const CONTROL_SPACING: f32 = 230.0;
/// How far a control point may move to find better ground, in metres.
const SNAP_RADIUS: f32 = 64.0;
/// Ground an earlier leg took is this expensive per metre to a later leg...
const CROWDING_COST: f32 = 30.0;
/// ...within this many metres of it.
const CROWDING_RADIUS: f32 = 70.0;

/// Extra cost per metre of a leg at the heart of a mountain massif.
const MOUNTAIN_COST: f32 = 12.0;
/// Closest two separate stretches of a lap may come, in metres, before it is
/// thrown out: closer, and their corridors (each 9 m half-width plus its
/// embankment) stamp over each other.
const MIN_APPROACH: f32 = 40.0;

/// Biomes a lap must pass through to count as a tour, and what that is
/// worth to its score.
const TOUR_BIOMES: usize = 3;
const TOUR_BONUS: f32 = 8.0;
/// Batches routed looking for a lap that tours before settling for the best
/// that does not.
const TOUR_BATCHES: usize = 3;
/// Shortest stretch in one province that counts towards a tour, in metres.
const TOUR_MIN_RUN: f32 = 120.0;
/// How far past the race profile's curvature bound the built lap may bend
/// anywhere before it is thrown out: a hairpin the relaxation could not
/// open up folds the track's own ribbon over itself.
const MAX_KINK: f32 = 1.5;
/// Score lost per control point a loop had to skip (see `route_shape`).
const SKIP_PENALTY: f32 = 4.0;

const SALT: u64 = 0xC1C0_17A0_5EED_0001;

/// How far inside the baked area's edge the built lap must stay, in metres:
/// clear of the field's fade, where the baked ground gives way to the plain
/// analytic terrain.
const LAP_MARGIN: f32 = super::EDGE_FADE + 20.0;
/// What a step of a leg into [`LAP_MARGIN`] costs per metre: enough that
/// no leg takes it while any other way round exists.
const MARGIN_COST: f32 = 400.0;

/// How far inside the baked area's edge a candidate's outline must stay, in
/// metres: clear of the field's fade, with room for the controls to snap.
const OUTLINE_MARGIN: f32 = (EDGE_MARGIN_CELLS as f32 + 4.0) * ROUTE_SPACING;

/// A candidate loop's outline: centre plus a radius per angle.
#[derive(Clone)]
pub(crate) struct Shape {
    centre: Vec2,
    radius: f32,
    /// `(amplitude, harmonic, phase)` terms added to the unit radius.
    wobble: [(f32, f32, f32); 3],
    rotation: f32,
}

impl Shape {
    fn point(&self, angle: f32) -> Vec2 {
        let mut r = 1.0;
        for &(amp, harmonic, phase) in &self.wobble {
            r += amp * (harmonic * angle + phase).sin();
        }
        let a = angle + self.rotation;
        self.centre + Vec2::new(a.cos(), a.sin()) * self.radius * r
    }

    fn outline(&self, samples: usize) -> Vec<Vec2> {
        (0..samples)
            .map(|i| self.point(i as f32 / samples as f32 * std::f32::consts::TAU))
            .collect()
    }
}

/// Dominant biome archetype at a point.
pub(crate) fn dominant_biome(terrain: &Terrain, p: Vec2) -> usize {
    let mut best = (0usize, -1.0f32);
    for index in 0..ARCHETYPES.len() {
        let w = terrain
            .field()
            .biome()
            .sample_archetype_weight(index as u8, p.x, p.y)
            .unwrap_or(0.0);
        if w > best.1 {
            best = (index, w);
        }
    }
    best.0
}

/// How many distinct biome provinces a closed polyline passes through, each
/// counted only if the loop stays in it for at least `min_run` metres at a
/// stretch. Returned with the number of province *changes* along it.
pub(crate) fn biome_tour(ground: &dyn Ground, points: &[Vec2], min_run: f32) -> (usize, usize) {
    let step = 10.0;
    let route = match Route::new(points.to_vec(), true) {
        Some(r) => r,
        None => return (0, 0),
    };
    let samples: Vec<usize> = (0..)
        .map(|i| i as f32 * step)
        .take_while(|&s| s < route.length())
        .map(|s| ground.biome(route.at(s).0))
        .collect();
    // Run-length encode, cyclically.
    let mut runs: Vec<(usize, f32)> = Vec::new();
    for &b in &samples {
        match runs.last_mut() {
            Some((last, len)) if *last == b => *len += step,
            _ => runs.push((b, step)),
        }
    }
    if runs.len() > 1 && runs[0].0 == runs[runs.len() - 1].0 {
        let (_, tail) = runs.pop().unwrap();
        runs[0].1 += tail;
    }
    let mut seen = [false; 8];
    let mut changes = 0;
    for &(b, len) in &runs {
        if len >= min_run {
            seen[b] = true;
            changes += 1;
        }
    }
    (seen.iter().filter(|&&s| s).count(), changes)
}

/// Cheap score of a candidate's outline over `ground` - higher is better.
/// `None` if it strays outside the part of `area` the routing grid can reach.
fn prescore(ground: &dyn Ground, area: Area, shape: &Shape) -> Option<f32> {
    prescore_outline(ground, area, &shape.outline(240))
}

/// [`prescore`], of any closed outline.
fn prescore_outline(ground: &dyn Ground, area: Area, outline: &[Vec2]) -> Option<f32> {
    let half = area.half_extent - OUTLINE_MARGIN;
    let mut wet = 0usize;
    let mut steep = 0.0f32;
    let mut mountain = 0.0f32;
    for &p in outline {
        let d = (p - area.centre).abs();
        if d.x > half || d.y > half {
            return None;
        }
        if ground.height(p) < WATER_LEVEL + 0.5 {
            wet += 1;
        }
        steep += ground.steepness(p);
        mountain += ground.massif(p);
    }
    let wet = wet as f32 / outline.len() as f32;
    let steep = steep / outline.len() as f32;
    // A lap over a massif cannot hold the race grade, and the outline's own
    // slope samples miss it on the gentle uplift below the ridges.
    let mountain = mountain / outline.len() as f32;
    let (biomes, changes) = biome_tour(ground, outline, 120.0);
    Some(
        biomes as f32 * 3.0 + changes.min(8) as f32 * 0.5
            - wet * 40.0
            - steep * 30.0
            - mountain * 30.0,
    )
}

/// A seeded candidate somewhere in the 4 km arena round the origin the
/// circuit is scouted over, sized `lap_scale` times the default.
fn random_shape(rng: &mut Rng, lap_scale: f32) -> Shape {
    let radius = rng.range(RADIUS.0 * lap_scale, RADIUS.1 * lap_scale);
    let reach = Area::DEFAULT.half_extent
        - (EDGE_MARGIN_CELLS as f32 + 8.0) * ROUTE_SPACING
        - radius * 1.45;
    let centre = Vec2::new(rng.range(-reach, reach), rng.range(-reach, reach));
    random_outline(rng, centre, radius)
}

/// A seeded outline of `radius` round `centre`.
fn random_outline(rng: &mut Rng, centre: Vec2, radius: f32) -> Shape {
    // Keep the summed wobble under ~0.45 so the radius never collapses and
    // the outline stays star-shaped (cannot cross itself).
    let wobble = [
        (
            rng.range(0.08, 0.22),
            2.0,
            rng.range(0.0, std::f32::consts::TAU),
        ),
        (
            rng.range(0.04, 0.14),
            3.0,
            rng.range(0.0, std::f32::consts::TAU),
        ),
        (
            rng.range(0.0, 0.07),
            5.0,
            rng.range(0.0, std::f32::consts::TAU),
        ),
    ];
    Shape {
        centre,
        radius,
        wobble,
        rotation: rng.range(0.0, std::f32::consts::TAU),
    }
}

/// Score of a routed loop, higher is better, plus the reasons it was given,
/// for diagnostics.
pub(crate) fn final_score(terrain: &Terrain, points: &[Vec2]) -> f32 {
    let Some(route) = Route::new(points.to_vec(), true) else {
        return f32::NEG_INFINITY;
    };
    score_lap(terrain, points, &route, route.closest_approach())
}

/// [`final_score`], given how close two separate stretches of it come.
fn score_lap(terrain: &Terrain, points: &[Vec2], route: &Route, approach: f32) -> f32 {
    let length = route.length();
    let (biomes, changes) = biome_tour(terrain, points, TOUR_MIN_RUN);
    let mut wet = 0.0;
    let mut s = 0.0;
    while s < length {
        let p = route.at(s).0;
        if terrain.height(p.x, p.y) < WATER_LEVEL + 0.5 {
            wet += 5.0;
        }
        s += 5.0;
    }
    let mut score = biomes as f32 * 3.0 + changes.min(10) as f32 * 0.4;
    // A lap is meant to be a tour. Provinces kilometres across make one
    // that stays in a single country far easier to find, so touring three
    // or more is worth more than any lap-length preference below.
    if biomes >= TOUR_BIOMES {
        score += TOUR_BONUS;
    }
    // The lap length the params ask for; and a lap much past 4 km (at the
    // default length) is a slog, whatever it passes through.
    let params = terrain.generation();
    score -= (length - params.lap_length).abs() / 400.0;
    score -= ((length - 4000.0 * params.lap_scale()).max(0.0) / 250.0).powi(2);
    score -= wet / 25.0;
    if approach < 60.0 {
        score -= (60.0 - approach) * 0.4;
    }
    if route.has_cusp() {
        score -= 6.0;
    }
    score
}

/// The circuit's centreline as an unclosed loop of points (the last joins
/// back to the first), or `None` if no candidate could be routed: the best of
/// `country`'s candidates that fit in the baked area, judged on the ground
/// baked there. A country scouted for a figure eight routes only its eights
/// ([`figure_eight`]): should none build, the seed moves on to the countries
/// scouted for blobs, as one that never drew an eight would.
pub(crate) fn generate(terrain: &Terrain, country: &Country) -> Option<Vec<Vec2>> {
    if !country.eights.is_empty() {
        return figure_eight::generate(terrain, &country.eights);
    }
    let area = terrain.field().area();
    let mut shapes: Vec<(f32, Shape)> = country
        .shapes
        .iter()
        .filter_map(|shape| prescore(terrain, area, shape).map(|s| (s, shape.clone())))
        .collect();
    shapes.sort_by(|a, b| b.0.total_cmp(&a.0));

    // Each candidate is routed and scored on its own thread: they only read
    // the terrain, and the results are compared in candidate order, so the
    // pick is the same however the threads are scheduled. A batch where
    // nothing routes (mountain country can wall every one in), or nothing
    // tours, moves on to the next-best batch rather than settling.
    let cells = RouteCells::build(terrain);
    let cells = &cells;
    let mut best: Option<Routed> = None;
    for (round, batch) in shapes.chunks(ROUTED).enumerate() {
        let threads = crate::world::generation_threads();
        let scored: Vec<Option<Routed>> = batch
            .chunks(threads)
            .flat_map(|part| {
                std::thread::scope(|scope| {
                    let handles: Vec<_> = part
                        .iter()
                        .map(|(_, shape)| {
                            scope.spawn(move || route_and_score(terrain, cells, shape))
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| h.join().expect("circuit routing thread panicked"))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for routed in scored.into_iter().flatten() {
            if best.as_ref().is_none_or(|b| routed.score > b.score) {
                best = Some(routed);
            }
        }
        // Done once something tours; a lap that stays in one or two
        // provinces is kept only if no batch within `TOUR_BATCHES` routes a
        // better one - every batch costs a few hundred milliseconds.
        let toured = best.as_ref().is_some_and(|b| b.toured);
        if toured || (best.is_some() && round + 1 >= TOUR_BATCHES) {
            break;
        }
    }
    best.map(|b| b.points)
}

/// One candidate that routed: its score, its centreline, and whether the lap
/// built from it tours enough country to stop looking - both judged on the
/// relaxed spline, not the grid path.
struct Routed {
    score: f32,
    points: Vec<Vec2>,
    toured: bool,
}

/// Routes one candidate and scores what would actually be built: the
/// relaxed spline, not the grid path it was fitted to.
fn route_and_score(terrain: &Terrain, cells: &RouteCells, shape: &Shape) -> Option<Routed> {
    let (points, skipped) = route_shape(terrain, cells, shape)?;
    let points = roads::simplify_closed(&points, roads::SIMPLIFY_EPSILON);
    let built: Vec<Vec2> = super::road_geometry::circuit_stations(terrain, &points, &RACE, &[])
        .iter()
        .map(|s| s.pos)
        .collect();
    if built
        .iter()
        .any(|&p| !terrain.field().inside(p, LAP_MARGIN))
    {
        return None;
    }
    let approach = Route::new(built.clone(), true)?.closest_approach();
    if approach < MIN_APPROACH || sharpest_turn(&built) > RACE.max_curvature * MAX_KINK {
        return None;
    }
    // A loop that had to skip control points has drifted from the outline
    // its pre-score judged; it wins only if nothing truer routes as well.
    let score = final_score(terrain, &built) - skipped as f32 * SKIP_PENALTY;
    let toured = biome_tour(terrain, &built, TOUR_MIN_RUN).0 >= TOUR_BIOMES;
    Some(Routed {
        score,
        points,
        toured,
    })
}

/// Tightest turn along a closed station loop, as curvature (1 / radius).
fn sharpest_turn(stations: &[Vec2]) -> f32 {
    let n = stations.len();
    (0..n)
        .map(|i| {
            let (a, b, c) = (
                stations[(i + n - 1) % n],
                stations[i],
                stations[(i + 1) % n],
            );
            let (ab, bc) = (b - a, c - b);
            let run = (ab.length() + bc.length()) * 0.5;
            if run < 1e-3 {
                return 0.0;
            }
            let (t1, t2) = (ab.normalize_or_zero(), bc.normalize_or_zero());
            t1.perp_dot(t2).atan2(t1.dot(t2)).abs() / run
        })
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests;
