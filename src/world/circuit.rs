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
//!    none crosses itself - dropped at seeded spots across the arena.
//! 2. **Pre-score.** Each candidate's outline is sampled for what a lap round
//!    it would cross: open water (bad), steep ground (bad), and how many
//!    different biome provinces it passes through (good - a lap should be a
//!    tour, not a few kilometres of one kind of country).
//! 3. **Route.** The best few are routed for real: control points round the
//!    outline are nudged onto dry, gentle ground and joined in order by the
//!    same A* solver the network uses, with the ground earlier legs took made
//!    expensive so a later leg can't run back alongside one.
//! 4. **Final score.** The routed loop is scored again on what was actually
//!    built - length, biome count, water, sharpest turn, how close two
//!    separate stretches come - and the best one kept.
//!
//! The result is only a centreline polyline. [`super::road_geometry`] turns it
//! into a smooth closed spline with a smoothed, gently graded height profile.

use macroquad::math::Vec2;

use super::biomes::ARCHETYPES;
use super::roads::{self, RoadProfile, EDGE_MARGIN_CELLS, ROUTE_RESOLUTION, ROUTE_SPACING};
use crate::config::WATER_LEVEL;
use crate::noise::Rng;
use crate::route::Route;
use crate::terrain::Terrain;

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
/// Range of a candidate's base radius, in metres.
const RADIUS: (f32, f32) = (340.0, 520.0);
/// Spacing of a candidate's control points along its outline, in metres.
const CONTROL_SPACING: f32 = 230.0;
/// Lap length the scoring prefers, in metres.
const TARGET_LENGTH: f32 = 3000.0;
/// How far a control point may move to find better ground, in metres.
const SNAP_RADIUS: f32 = 64.0;
/// Ground an earlier leg took is this expensive per metre to a later leg...
const CROWDING_COST: f32 = 30.0;
/// ...within this many metres of it.
const CROWDING_RADIUS: f32 = 70.0;

const SALT: u64 = 0xC1C0_17A0_5EED_0001;

/// A candidate loop's outline: centre plus a radius per angle.
#[derive(Clone)]
struct Shape {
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
pub(crate) fn biome_tour(terrain: &Terrain, points: &[Vec2], min_run: f32) -> (usize, usize) {
    let step = 10.0;
    let route = match Route::new(points.to_vec(), true) {
        Some(r) => r,
        None => return (0, 0),
    };
    let samples: Vec<usize> = (0..)
        .map(|i| i as f32 * step)
        .take_while(|&s| s < route.length())
        .map(|s| dominant_biome(terrain, route.at(s).0))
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

/// Cheap score of a candidate's outline - higher is better. `None` if it
/// strays outside the area the routing grid can reach.
fn prescore(terrain: &Terrain, shape: &Shape) -> Option<f32> {
    let half = (ROUTE_RESOLUTION as f32 / 2.0 - EDGE_MARGIN_CELLS as f32 - 4.0) * ROUTE_SPACING;
    let outline = shape.outline(240);
    let mut wet = 0usize;
    let mut steep = 0.0f32;
    for p in &outline {
        if p.x.abs() > half || p.y.abs() > half {
            return None;
        }
        if terrain.height(p.x, p.y) < WATER_LEVEL + 0.5 {
            wet += 1;
        }
        steep += terrain.steepness(p.x, p.y);
    }
    let wet = wet as f32 / outline.len() as f32;
    let steep = steep / outline.len() as f32;
    let (biomes, changes) = biome_tour(terrain, &outline, 120.0);
    Some(biomes as f32 * 3.0 + changes.min(8) as f32 * 0.5 - wet * 40.0 - steep * 30.0)
}

fn random_shape(rng: &mut Rng) -> Shape {
    let radius = rng.range(RADIUS.0, RADIUS.1);
    let reach = (ROUTE_RESOLUTION as f32 / 2.0 - EDGE_MARGIN_CELLS as f32 - 8.0) * ROUTE_SPACING
        - radius * 1.45;
    let centre = Vec2::new(rng.range(-reach, reach), rng.range(-reach, reach));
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

fn world_cell(p: Vec2) -> (usize, usize) {
    let half = (ROUTE_RESOLUTION - 1) as f32 * ROUTE_SPACING / 2.0;
    let clamp = |v: f32| {
        (((v + half) / ROUTE_SPACING).round() as i32).clamp(0, ROUTE_RESOLUTION as i32 - 1) as usize
    };
    (clamp(p.x), clamp(p.y))
}

/// The cell near `ideal` with the gentlest, driest ground, mildly preferring
/// to stay put.
fn snap(terrain: &Terrain, ideal: Vec2) -> (usize, usize) {
    let (cx, cz) = world_cell(ideal);
    let reach = (SNAP_RADIUS / ROUTE_SPACING).ceil() as i32;
    let mut best = ((cx, cz), f32::INFINITY);
    for dz in -reach..=reach {
        for dx in -reach..=reach {
            let (ix, iz) = (cx as i32 + dx, cz as i32 + dz);
            if ix < 0 || iz < 0 || ix >= ROUTE_RESOLUTION as i32 || iz >= ROUTE_RESOLUTION as i32 {
                continue;
            }
            let p = roads::cell_world(ix as usize, iz as usize);
            let d = p.distance(ideal);
            if d > SNAP_RADIUS {
                continue;
            }
            let mut cost = terrain.steepness(p.x, p.y) * 10.0 + d / SNAP_RADIUS;
            if terrain.height(p.x, p.y) < WATER_LEVEL + 1.0 {
                cost += 100.0;
            }
            if cost < best.1 {
                best = ((ix as usize, iz as usize), cost);
            }
        }
    }
    best.0
}

/// A coarse occupancy grid over the routing grid: which cells sit near a leg
/// that has already been routed.
struct Crowding {
    near: Vec<bool>,
}

impl Crowding {
    fn new() -> Self {
        Self {
            near: vec![false; ROUTE_RESOLUTION * ROUTE_RESOLUTION],
        }
    }

    fn mark(&mut self, path: &[Vec2]) {
        let reach = (CROWDING_RADIUS / ROUTE_SPACING).ceil() as i32;
        for &p in path {
            let (cx, cz) = world_cell(p);
            for dz in -reach..=reach {
                for dx in -reach..=reach {
                    let (ix, iz) = (cx as i32 + dx, cz as i32 + dz);
                    if ix < 0
                        || iz < 0
                        || ix >= ROUTE_RESOLUTION as i32
                        || iz >= ROUTE_RESOLUTION as i32
                    {
                        continue;
                    }
                    if ((dx * dx + dz * dz) as f32).sqrt() * ROUTE_SPACING <= CROWDING_RADIUS {
                        self.near[iz as usize * ROUTE_RESOLUTION + ix as usize] = true;
                    }
                }
            }
        }
    }

    fn is_near(&self, p: Vec2) -> bool {
        let (ix, iz) = world_cell(p);
        self.near[iz * ROUTE_RESOLUTION + ix]
    }
}

/// Routes a loop through the shape's control points; `None` if any leg is
/// unroutable.
fn route_shape(terrain: &Terrain, shape: &Shape) -> Option<Vec<Vec2>> {
    let perimeter: f32 = {
        let outline = shape.outline(120);
        (0..outline.len())
            .map(|i| outline[i].distance(outline[(i + 1) % outline.len()]))
            .sum()
    };
    let count = ((perimeter / CONTROL_SPACING).round() as usize).clamp(8, 18);
    let controls: Vec<(usize, usize)> = (0..count)
        .map(|i| {
            snap(
                terrain,
                shape.point(i as f32 / count as f32 * std::f32::consts::TAU),
            )
        })
        .collect();

    let mut crowding = Crowding::new();
    let mut loop_points: Vec<Vec2> = Vec::new();
    for i in 0..count {
        let (a, b) = (controls[i], controls[(i + 1) % count]);
        if a == b {
            continue;
        }
        let (start, goal) = (roads::cell_world(a.0, a.1), roads::cell_world(b.0, b.1));
        let extra = |p: Vec2| {
            let mut cost = 0.0;
            // Free near this leg's own ends, where it must meet its
            // neighbours anyway.
            if crowding.is_near(p)
                && p.distance(start) > CROWDING_RADIUS
                && p.distance(goal) > CROWDING_RADIUS
            {
                cost += CROWDING_COST;
            }
            if terrain.height(p.x, p.y) < WATER_LEVEL + 0.5 {
                cost += 40.0;
            }
            cost
        };
        let (path, _) = roads::astar_with(terrain, &RACE, a, b, &extra)?;
        let world: Vec<Vec2> = path.iter().map(|&(x, z)| roads::cell_world(x, z)).collect();
        crowding.mark(&world);
        if !loop_points.is_empty() {
            loop_points.pop(); // shared with this leg's start
        }
        loop_points.extend(world);
    }
    // The last leg ends where the first began.
    if loop_points.len() > 1 && loop_points[0] == loop_points[loop_points.len() - 1] {
        loop_points.pop();
    }
    if loop_points.len() < 8 {
        return None;
    }
    Some(untangle(loop_points))
}

/// Removes out-and-back spikes where two legs meet: wherever the loop
/// revisits a point it passed shortly before, the excursion between the two
/// visits is cut out.
fn untangle(mut points: Vec<Vec2>) -> Vec<Vec2> {
    const WINDOW: usize = 24; // 24 routing cells ~ 380 m of path
    loop {
        let n = points.len();
        let mut cut = None;
        'search: for i in 0..n {
            for k in 2..WINDOW.min(n / 2) {
                let j = (i + k) % n;
                if points[i].distance(points[j]) < ROUTE_SPACING * 1.5 {
                    // Keep the shortcut only if the excursion really went away.
                    let far = (1..k)
                        .map(|m| points[(i + m) % n].distance(points[i]))
                        .fold(0.0, f32::max);
                    if far > ROUTE_SPACING * 3.0 {
                        cut = Some((i, k));
                        break 'search;
                    }
                }
            }
        }
        let Some((i, k)) = cut else {
            return points;
        };
        // Remove points i+1 ..= i+k-1 (cyclically).
        let doomed: Vec<usize> = (1..k).map(|m| (i + m) % n).collect();
        let mut keep = vec![true; n];
        for d in doomed {
            keep[d] = false;
        }
        points = points
            .into_iter()
            .zip(keep)
            .filter_map(|(p, k)| k.then_some(p))
            .collect();
        if points.len() < 8 {
            return points;
        }
    }
}

/// Score of a routed loop, higher is better, plus the reasons it was given,
/// for diagnostics.
pub(crate) fn final_score(terrain: &Terrain, points: &[Vec2]) -> f32 {
    let Some(route) = Route::new(points.to_vec(), true) else {
        return f32::NEG_INFINITY;
    };
    let length = route.length();
    let (biomes, changes) = biome_tour(terrain, points, 120.0);
    let mut wet = 0.0;
    let mut s = 0.0;
    while s < length {
        let p = route.at(s).0;
        if terrain.height(p.x, p.y) < WATER_LEVEL + 0.5 {
            wet += 5.0;
        }
        s += 5.0;
    }
    let approach = route.closest_approach();
    let mut score = biomes as f32 * 3.0 + changes.min(10) as f32 * 0.4;
    score -= (length - TARGET_LENGTH).abs() / 400.0;
    // A lap much past 4 km is a slog, whatever it passes through.
    score -= ((length - 4000.0).max(0.0) / 250.0).powi(2);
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
/// back to the first), or `None` if no candidate could be routed.
pub(crate) fn generate(terrain: &Terrain) -> Option<Vec<Vec2>> {
    let mut rng = Rng::new(terrain.seed ^ SALT);
    let mut shapes: Vec<(f32, Shape)> = (0..CANDIDATES)
        .map(|_| random_shape(&mut rng))
        .filter_map(|shape| prescore(terrain, &shape).map(|s| (s, shape)))
        .collect();
    shapes.sort_by(|a, b| b.0.total_cmp(&a.0));

    // Each candidate is routed and scored on its own thread: they only read
    // the terrain, and the results are compared in candidate order, so the
    // pick is the same however the threads are scheduled.
    let scored: Vec<Option<(f32, Vec<Vec2>)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = shapes
            .iter()
            .take(ROUTED)
            .map(|(_, shape)| {
                scope.spawn(move || {
                    let points = route_shape(terrain, shape)?;
                    let points = roads::simplify_closed(&points, roads::SIMPLIFY_EPSILON);
                    // Score what will actually be built: the relaxed spline,
                    // not the grid path it was fitted to.
                    let built: Vec<Vec2> =
                        super::road_geometry::circuit_stations(terrain, &points, &RACE)
                            .iter()
                            .map(|s| s.pos)
                            .collect();
                    Some((final_score(terrain, &built), points))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("circuit routing thread panicked"))
            .collect()
    });
    let mut best: Option<(f32, Vec<Vec2>)> = None;
    for (score, points) in scored.into_iter().flatten() {
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, points));
        }
    }
    best.map(|(_, points)| points)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steepest the stamped circuit climbs over any 8 m of centreline.
    fn steepest(terrain: &Terrain) -> (f32, Vec2) {
        let route = Route::new(terrain.race_circuit().unwrap().to_vec(), true).unwrap();
        let mut worst = (0.0f32, Vec2::ZERO);
        let mut s = 0.0;
        while s < route.length() {
            let (a, b) = (route.at(s).0, route.at(s + 8.0).0);
            let grade = (terrain.height(b.x, b.y) - terrain.height(a.x, a.y)).abs()
                / a.distance(b).max(1e-3);
            if grade > worst.0 {
                worst = (grade, a);
            }
            s += 2.0;
        }
        worst
    }

    /// The circuit is generated on every seed, tours several biome
    /// provinces, and never climbs steeper than its design grade - read back
    /// from the stamped terrain, which is what the buggy actually drives on.
    #[test]
    fn every_circuit_is_a_gentle_multi_biome_loop() {
        for seed in [1u64, 37, 1000] {
            let terrain = Terrain::new(seed);
            let circuit = terrain.race_circuit().expect("every seed has a circuit");
            let (biomes, _) = biome_tour(&terrain, circuit, 120.0);
            assert!(
                biomes >= 3,
                "seed {seed}: the circuit only visits {biomes} biomes"
            );
            let (grade, at) = steepest(&terrain);
            assert!(
                grade <= super::super::road_geometry::CIRCUIT_MAX_GRADE + 0.005,
                "seed {seed}: the circuit climbs {:.1}% at {at}",
                grade * 100.0
            );
        }
    }

    /// Diagnostic: biome counts and lengths over many seeds.
    #[test]
    #[ignore]
    fn print_circuit_stats() {
        for seed in 0..24u64 {
            let terrain = Terrain::new(seed);
            let circuit = terrain.race_circuit().unwrap();
            let route = Route::new(circuit.to_vec(), true).unwrap();
            let (biomes, changes) = biome_tour(&terrain, circuit, 120.0);
            println!(
                "seed {seed:>3}: {:>5.0} m  {biomes} biomes, {changes} provinces  closest approach {:.0} m",
                route.length(),
                route.closest_approach()
            );
        }
    }
}
