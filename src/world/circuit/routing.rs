//! Routing one candidate loop: snapping its control points, joining them by A*, untangling the result.

use super::*;

/// Most control points one loop may skip before it is given up on: past
/// this the outline no longer describes the lap that gets built.
const MAX_SKIPPED: usize = 3;

pub(super) fn world_cell(p: Vec2) -> (usize, usize) {
    let half = (ROUTE_RESOLUTION - 1) as f32 * ROUTE_SPACING / 2.0;
    let clamp = |v: f32| {
        (((v + half) / ROUTE_SPACING).round() as i32).clamp(0, ROUTE_RESOLUTION as i32 - 1) as usize
    };
    (clamp(p.x), clamp(p.y))
}

/// The cell near `ideal` with the gentlest, driest ground, mildly preferring
/// to stay put.
pub(super) fn snap(terrain: &Terrain, ideal: Vec2) -> (usize, usize) {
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
            if terrain.height(p.x, p.y) < WATER_LEVEL + 1.0 || terrain.near_river(p, 8.0) {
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
pub(super) struct Crowding {
    near: Vec<bool>,
    /// A disc that is never crowded: where a figure eight crosses itself.
    exempt: Option<(Vec2, f32)>,
}

impl Crowding {
    pub(super) fn new() -> Self {
        Self {
            near: vec![false; ROUTE_RESOLUTION * ROUTE_RESOLUTION],
            exempt: None,
        }
    }

    /// No ground within `radius` of `centre` counts as crowded.
    pub(super) fn exempting(centre: Vec2, radius: f32) -> Self {
        Self {
            exempt: Some((centre, radius)),
            ..Self::new()
        }
    }

    pub(super) fn mark(&mut self, path: &[Vec2]) {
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
        if self
            .exempt
            .is_some_and(|(centre, radius)| p.distance(centre) < radius)
        {
            return false;
        }
        let (ix, iz) = world_cell(p);
        self.near[iz * ROUTE_RESOLUTION + ix]
    }
}

/// Routes a loop through the shape's control points; `None` if it cannot be
/// closed. A control point the race grade cannot reach - a snap that still
/// landed in a mountain's cirque - is skipped and the loop routed on to the
/// next, up to [`MAX_SKIPPED`] of them; only the leg home to the first is
/// never skipped. Returned with how many were.
pub(super) fn route_shape(
    terrain: &Terrain,
    cells: &RouteCells,
    shape: &Shape,
) -> Option<(Vec<Vec2>, usize)> {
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
    let mut skipped = 0;
    let mut a = controls[0];
    for i in 1..=count {
        let b = controls[i % count];
        if a == b {
            continue;
        }
        let Some(world) = route_leg(terrain, cells, &crowding, a, b) else {
            if i == count || skipped == MAX_SKIPPED {
                return None;
            }
            skipped += 1;
            continue;
        };
        crowding.mark(&world);
        if !loop_points.is_empty() {
            loop_points.pop(); // shared with this leg's start
        }
        loop_points.extend(world);
        a = b;
    }
    // The last leg ends where the first began.
    if loop_points.len() > 1 && loop_points[0] == loop_points[loop_points.len() - 1] {
        loop_points.pop();
    }
    if loop_points.len() < 8 {
        return None;
    }
    Some((untangle(loop_points), skipped))
}

/// One leg of a loop from cell `a` to cell `b`, by A* under the race
/// profile, kept off the ground `crowding` marks; `None` if it cannot be
/// routed.
pub(super) fn route_leg(
    terrain: &Terrain,
    cells: &RouteCells,
    crowding: &Crowding,
    a: (usize, usize),
    b: (usize, usize),
) -> Option<Vec<Vec2>> {
    let (start, goal) = (roads::cell_world(a.0, a.1), roads::cell_world(b.0, b.1));
    let extra = |index: usize, p: Vec2| {
        let mut cost = 0.0;
        // Free near this leg's own ends, where it must meet its
        // neighbours anyway.
        if crowding.is_near(p)
            && p.distance(start) > CROWDING_RADIUS
            && p.distance(goal) > CROWDING_RADIUS
        {
            cost += CROWDING_COST;
        }
        // A river is crossed where the lap must, square on, rather than
        // followed down its channel: every cell of one costs as a lake's.
        if cells.height(index) < WATER_LEVEL + 0.5 || terrain.near_river(p, 6.0) {
            cost += 40.0;
        }
        // Mountain country: the grade limit alone lets a leg switchback
        // up a massif, which stacks the lap on top of itself.
        cost + cells.massif(index) * MOUNTAIN_COST
    };
    let (path, _) = roads::astar_with(cells, &RACE, a, b, &extra)?;
    Some(path.iter().map(|&(x, z)| roads::cell_world(x, z)).collect())
}

/// Removes out-and-back spikes where two legs meet: wherever the loop
/// revisits a point it passed shortly before, the excursion between the two
/// visits is cut out.
pub(super) fn untangle(mut points: Vec<Vec2>) -> Vec<Vec2> {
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
