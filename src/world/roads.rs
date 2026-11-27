//! Route finding: an anisotropic least-cost solver joins a handful of
//! terrain-picked sites - mountain passes, river fords and flat valley
//! floors - into one connected network, closed into loops rather than left
//! as a tree radiating from a single hub.
//!
//! Switchbacks, contour-hugging traverses and mountain passes are never
//! authored directly anywhere in this module - they fall out of the cost
//! function the way Galin et al. (2010, "Procedural Generation of Roads")
//! describe: length, grade, earthwork and water crossings are the only
//! things a route ever pays for, and the shape that minimises that sum
//! *is* the switchback. Two profiles share the exact same solver and cost
//! terms, just weighted differently ([`GRADED`], [`TRACK`]) - a graded road
//! reshapes the ground to keep its own grade gentle, a track just follows
//! whatever is there (Galin et al. 2011).
//!
//! This is deliberately a *routing* pass, not a *building* one: it never
//! touches [`crate::world::WorldField::overlay`] or bakes anything into a
//! mesh itself. [`crate::world::road_geometry`] is what turns a
//! [`RoadNetwork`]'s polylines into cut-and-fill overlay stamps and a
//! drivable centreline; this module's own job ends at "here is where the
//! roads go and roughly what they cost." [`crate::terrain::Terrain::new`]
//! runs both passes back to back, *after* constructing the `Terrain` erosion
//! and biomes already wrote into (this module reads `Terrain::height` and
//! `Terrain::steepness`, which need biome and erosion data already baked in
//! to mean anything) rather than the bare `WorldField` those two passes
//! work from directly - see that constructor for the exact sequencing.
//!
//! # Determinism
//!
//! Same rules as every other generation pass in [`crate::world`] (see its
//! module doc and [`crate::world::erosion`]'s): fixed iteration order (a
//! row-major site scan), a priority queue that tie-breaks on a fixed grid
//! index rather than push order or raw float bits (see [`QueueEntry`]), and
//! every sort resolved to a total order rather than left to rely on `NaN`
//! never showing up. Route costs are ordinary `f32` rather than the
//! fixed-point integers [`crate::world::WorldField`]'s own layers use for
//! hashing, because nothing here is hashed into a `content_hash` yet - the
//! module's own tests check bit-identical output by comparing the network's
//! site positions and edge endpoints directly, which is exact regardless of
//! how the underlying floats were computed.
//!
//! # Search grid
//!
//! Site selection and the A* solver both run on their own dedicated
//! [`ROUTE_RESOLUTION`]x[`ROUTE_RESOLUTION`] grid at [`ROUTE_SPACING`]
//! metres, coarser than [`crate::world::WorldField`]'s 4 m coarse layers.
//! Running A* candidate-pair searches directly on the 1024x1024 coarse grid
//! (over a million nodes) would multiply erosion's own near-1.2 s budget by
//! however many candidate site pairs the topology step considers - the
//! 16 m spacing here (matching the biome grid's own resolution) keeps each
//! search's node count small enough that dozens of pairwise searches stay
//! fast, at the cost of a route's raw path being coarser before Douglas-
//! Peucker ever simplifies it. That coarseness is exactly what the
//! simplification step (and, later, #32's spline fit) exists to smooth back
//! out - this pass only needs to find *where* the network goes, not draw
//! its final centreline.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};

use macroquad::math::Vec2;

use super::biomes;
use super::erosion::{FLOW_LOG_SCALE, RIVER_THRESHOLD};
use crate::terrain::Terrain;

/// Cells across one edge of the routing search grid. Matches
/// [`crate::world`]'s own biome grid resolution - see the module doc's
/// "Search grid" section for why this is coarser than the 4 m coarse layers.
pub(crate) const ROUTE_RESOLUTION: usize = 256;
/// Spacing of the routing search grid, in metres.
pub(crate) const ROUTE_SPACING: f32 = 16.0;
/// Cells kept clear of the grid's own edge when scanning for sites, so a
/// candidate is never picked from ground already deep in
/// [`crate::world::edge_fade`]'s taper, where the analytic terrain and the
/// biome/flow data it would be costed against are pulling in different
/// directions. `20` cells is 320 m, comfortably past `EDGE_FADE`'s own
/// 300 m band.
pub(crate) const EDGE_MARGIN_CELLS: usize = 20;

fn route_half_extent() -> f32 {
    (ROUTE_RESOLUTION - 1) as f32 * ROUTE_SPACING / 2.0
}

/// World position of a routing grid cell - the same `resolution * spacing -
/// half_extent` mapping every [`crate::world::Grid`] uses, kept independent
/// of that type since the routing grid stores no per-cell data of its own,
/// only positions to query [`Terrain`] at.
pub(crate) fn cell_world(ix: usize, iz: usize) -> Vec2 {
    let half = route_half_extent();
    Vec2::new(
        ix as f32 * ROUTE_SPACING - half,
        iz as f32 * ROUTE_SPACING - half,
    )
}

fn cell_index(ix: usize, iz: usize) -> usize {
    iz * ROUTE_RESOLUTION + ix
}

// ---------------------------------------------------------------------------
// Sites
// ---------------------------------------------------------------------------

/// What kind of terrain feature a [`Site`] was picked for - purely
/// descriptive today (diagnostics, `--road-stats`), but the anchor a future
/// settlement-siting pass (#34) will want to tell apart from a mid-route
/// waypoint.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SiteKind {
    /// A saddle between two locally lower and two locally higher
    /// neighbours - the low-cost way through a ridge instead of over it.
    Pass,
    /// A crossing over ground the hydrology pass considers a real river
    /// (see [`RIVER_THRESHOLD`]), shallow and gentle enough to ford rather
    /// than needing a bridge.
    Ford,
    /// Flat, low-lying ground - a valley bottom a route can run along for
    /// free rather than fighting its way across a slope.
    ValleyFloor,
}

/// One candidate network node: a terrain feature worth connecting to,
/// picked once by [`select_sites`] and never moved afterward.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Site {
    pub pos: Vec2,
    pub kind: SiteKind,
    /// The routing grid cell this site was picked at, kept alongside `pos`
    /// so the A* solver can start/end exactly on a grid node rather than
    /// re-deriving one from `pos` through another round of float rounding.
    cell: (usize, usize),
}

/// Steepness ([`Terrain::steepness`]) below which ground counts as flat
/// enough for a valley floor or a ford crossing - see [`classify_site`].
const FLAT_STEEPNESS: f32 = 0.05;
/// Steepness range a mountain pass must sit inside: steep enough that it is
/// actually saddle-shaped rather than open plain, shallow enough that the
/// buggy could stand there at all rather than clinging to a cliff face.
const PASS_STEEPNESS: std::ops::Range<f32> = 0.02..0.35;
/// Steepness ceiling for a ford - a real crossing, not a rapids.
const FORD_STEEPNESS: f32 = 0.12;
/// How far below the mean of its own neighbourhood a flat cell's height
/// must sit to count as a valley floor rather than a plateau - the
/// difference between "the ground here happens to be flat" and "this is
/// actually the bottom of something."
const VALLEY_DEPTH_MARGIN: f32 = 1.0;

/// Classifies one routing grid cell as a candidate site, or rules it out.
///
/// Reads only [`Terrain`]'s own public queries (`height`, `steepness`,
/// `is_underwater`, the flow and biome grids under [`Terrain::field`]) -
/// this runs after `Terrain::new` has fully finished, so unlike
/// `crate::world::erosion` or `crate::world::biomes` it never needs the
/// free-function forms those two passes use to work from a bare
/// `WorldField` alone.
fn classify_site(terrain: &Terrain, ix: usize, iz: usize) -> Option<SiteKind> {
    let pos = cell_world(ix, iz);
    if terrain.is_underwater(pos.x, pos.y) {
        return None;
    }

    let h = terrain.height(pos.x, pos.y);
    let steepness = terrain.steepness(pos.x, pos.y);

    // The four cardinal and four diagonal neighbours one grid step away -
    // enough to tell a saddle from a slope from a bowl without needing a
    // wider (and slower) stencil.
    let hn = terrain.height(pos.x, pos.y - ROUTE_SPACING);
    let hs = terrain.height(pos.x, pos.y + ROUTE_SPACING);
    let he = terrain.height(pos.x + ROUTE_SPACING, pos.y);
    let hw = terrain.height(pos.x - ROUTE_SPACING, pos.y);
    let hne = terrain.height(pos.x + ROUTE_SPACING, pos.y - ROUTE_SPACING);
    let hnw = terrain.height(pos.x - ROUTE_SPACING, pos.y - ROUTE_SPACING);
    let hse = terrain.height(pos.x + ROUTE_SPACING, pos.y + ROUTE_SPACING);
    let hsw = terrain.height(pos.x - ROUTE_SPACING, pos.y + ROUTE_SPACING);

    // Ford: sits on a channel the hydrology pass considers a real river -
    // see `write_flow` in `crate::world::erosion` for the encoding this
    // inverts - and is shallow enough on the banks to actually cross.
    if let Some(flow_raw) = terrain.field().flow().sample_nearest(pos.x, pos.y) {
        let drainage_area = (flow_raw as f32 / FLOW_LOG_SCALE).exp() - 1.0;
        if drainage_area > RIVER_THRESHOLD && steepness < FORD_STEEPNESS {
            return Some(SiteKind::Ford);
        }
    }

    // Pass: a saddle - lower on one axis, higher on the perpendicular one -
    // checked on both the cardinal and diagonal axes so a saddle rotated
    // 45 degrees from the grid still gets caught.
    let cardinal_saddle =
        (hn < h && hs < h && he > h && hw > h) || (he < h && hw < h && hn > h && hs > h);
    let diagonal_saddle =
        (hne < h && hsw < h && hnw > h && hse > h) || (hnw < h && hse < h && hne > h && hsw > h);
    if (cardinal_saddle || diagonal_saddle) && PASS_STEEPNESS.contains(&steepness) {
        return Some(SiteKind::Pass);
    }

    // Valley floor: flat, and sitting below its own neighbourhood rather
    // than merely flat at whatever the local elevation happens to be - the
    // latter would also catch plateaus and ridge-top benches.
    let neighbour_mean = (hn + hs + he + hw + hne + hnw + hse + hsw) / 8.0;
    if steepness < FLAT_STEEPNESS && h < neighbour_mean - VALLEY_DEPTH_MARGIN {
        return Some(SiteKind::ValleyFloor);
    }

    None
}

/// Minimum distance kept between any two selected sites, in metres - without
/// this, a cluster of adjacent grid cells all satisfying [`classify_site`]
/// (a whole saddle's worth of qualifying cells, say) would all get kept as
/// separate sites a few metres apart, standing in for what is really one
/// terrain feature.
const MIN_SITE_SPACING: f32 = 220.0;
/// Hard cap on how many sites one seed's network ever carries - bounds the
/// candidate-edge and A* work below regardless of how generous
/// [`classify_site`] turns out to be on an unusually rugged seed.
const MAX_SITES: usize = 28;

/// The three [`SiteKind`]s in a fixed priority order for
/// [`select_sites`]'s round-robin fill - see that function's doc comment.
const SITE_KIND_ORDER: [SiteKind; 3] = [SiteKind::Pass, SiteKind::Ford, SiteKind::ValleyFloor];

/// Scans the routing grid for candidate sites of every kind, then fills the
/// final list round-robin across kinds (in [`SITE_KIND_ORDER`]) rather than
/// in raw scan order.
///
/// Valley floors are common - most of a typical seed's low, gentle ground
/// qualifies - while passes and fords are comparatively rare and often
/// classified later in a plain row-major scan. Filling [`MAX_SITES`]
/// straight from the scan would let whichever kind happens to be abundant
/// (and appears early, near the grid's own top-left) crowd out the other
/// two before the scan ever reaches them - not "no fords this seed" but "no
/// fords found before the cap filled up with valley floors." Round-robin
/// gives every kind a turn each pass, so the final mix actually reflects
/// what the terrain offers rather than an accident of scan order.
fn select_sites(terrain: &Terrain) -> Vec<Site> {
    let mut candidates: [Vec<(usize, usize)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for iz in EDGE_MARGIN_CELLS..(ROUTE_RESOLUTION - EDGE_MARGIN_CELLS) {
        for ix in EDGE_MARGIN_CELLS..(ROUTE_RESOLUTION - EDGE_MARGIN_CELLS) {
            if let Some(kind) = classify_site(terrain, ix, iz) {
                let slot = SITE_KIND_ORDER.iter().position(|k| *k == kind).unwrap();
                candidates[slot].push((ix, iz));
            }
        }
    }

    let mut sites: Vec<Site> = Vec::new();
    let mut cursors = [0usize; 3];
    loop {
        if sites.len() >= MAX_SITES {
            break;
        }
        let mut progressed = false;
        for (slot, kind) in SITE_KIND_ORDER.iter().enumerate() {
            if sites.len() >= MAX_SITES {
                break;
            }
            while let Some(&(ix, iz)) = candidates[slot].get(cursors[slot]) {
                cursors[slot] += 1;
                let pos = cell_world(ix, iz);
                if sites
                    .iter()
                    .any(|s: &Site| s.pos.distance(pos) < MIN_SITE_SPACING)
                {
                    continue;
                }
                sites.push(Site {
                    pos,
                    kind: *kind,
                    cell: (ix, iz),
                });
                progressed = true;
                break;
            }
        }
        if !progressed {
            break;
        }
    }
    sites
}

// ---------------------------------------------------------------------------
// Cost profiles
// ---------------------------------------------------------------------------

/// Coefficient of friction [`max_curvature_for_design_speed`] assumes -
/// matches the grip limit `crate::vehicle`'s own rollover-threshold test
/// documents (`vehicle.rs`: "a grip limit of 1.45"), so a road's tightest
/// allowed turn is exactly the tightest turn the tyre model can actually
/// hold, not an independently-guessed number that could drift from it.
const ASSUMED_TYRE_GRIP: f32 = 1.45;
const GRAVITY: f32 = 9.81;

/// How many half-widths a turn's radius must clear before the road's own
/// embankment can start folding over itself on the inside of the curve -
/// see [`max_curvature_for_design_speed`]'s own doc comment for why this
/// exists as a second, independent ceiling on top of the tyre-grip one.
/// `4.0` keeps real margin even for [`TRACK`] (the narrower, more tightly
/// curved of the two profiles) rather than binding exactly at the fold
/// threshold, where ordinary relaxation noise could still tip a station
/// over it.
const GEOMETRIC_TURN_MARGIN: f32 = 4.0;

/// The tightest turn (1/turn-radius, per metre) the tyre model can hold at
/// `design_speed` m/s - `mu * g / v^2` - intersected with a *geometric*
/// ceiling of `1 / (half_width * GEOMETRIC_TURN_MARGIN)`: a road curving
/// tighter than roughly its own half-width can fold its embankment stamp
/// over itself, the inside edge crossing the centreline and stamping the
/// same ground twice at two different heights a few centimetres apart -
/// exactly the "weird geometry" a too-tight turn produces underfoot,
/// distinct from (and not prevented by) the tyre-grip bound alone, which
/// only cares whether the *car* can hold the turn, not whether the *road's
/// own drawn width* still makes geometric sense at that radius. A `const
/// fn` rather than hand-computed decimal literals in [`GRADED`]/[`TRACK`]
/// so neither profile's `max_curvature` can quietly drift from the
/// derivation its own doc comment claims.
pub(crate) const fn max_curvature_for_design_speed(design_speed: f32, half_width: f32) -> f32 {
    let grip_bound = ASSUMED_TYRE_GRIP * GRAVITY / (design_speed * design_speed);
    let geometry_bound = 1.0 / (half_width * GEOMETRIC_TURN_MARGIN);
    if grip_bound < geometry_bound {
        grip_bound
    } else {
        geometry_bound
    }
}

/// Assumed cruising speed, in m/s, [`GRADED`]'s `max_curvature` is derived
/// from - 65 km/h, not a full highway pace: this world's terrain features
/// (roughly the biome grid's own 240 m Worley cells) sit close enough
/// together that a genuinely highway-speed curvature bound left real,
/// well-behaved routes with no feasible way to turn tightly enough between
/// two close, fixed sites - see `crate::world::road_geometry`'s acceptance
/// test notes for how that was diagnosed.
const GRADED_DESIGN_SPEED: f32 = 18.0;
/// As [`GRADED_DESIGN_SPEED`], for [`TRACK`] - roughly 32 km/h, a track
/// nobody engineered for speed.
const TRACK_DESIGN_SPEED: f32 = 9.0;

/// [`GRADED`]'s half-width, in metres - a broad carriageway (18 m drivable,
/// doubled from 9 m: a real two-lane-plus road's width is comfortable, but
/// this game's buggy is fast and the road is the thing you steer by), wide
/// enough that the buggy has genuine room to correct a line at speed
/// without putting a wheel over the embankment edge.
const GRADED_HALF_WIDTH: f32 = 9.0;
/// [`TRACK`]'s half-width - narrower than [`GRADED_HALF_WIDTH`] (a track is
/// still meant to read as worn-in rather than engineered) but wide enough
/// (4.5 m drivable) for confident off-road driving rather than a
/// single-tyre rut.
const TRACK_HALF_WIDTH: f32 = 2.25;

/// Weights turning terrain into a cost the A* solver minimises. Two
/// profiles ([`GRADED`], [`TRACK`]) share this shape and the same
/// [`astar`]/[`edge_cost`] code - Galin et al. (2011)'s point that a graded
/// road and a worn track are the same routing problem with different
/// weights, not two different algorithms.
pub(crate) struct RoadProfile {
    pub(crate) name: &'static str,
    /// Grade (rise over run) above which this profile's solver will never
    /// propose a step at all, full stop - not merely expensive, structurally
    /// absent from the search. This is what makes "no route climbs a face
    /// the buggy cannot" true by construction rather than by hoping the
    /// weights below discourage it enough. Also the bound
    /// `crate::world::road_geometry`'s longitudinal relaxation (#32) holds
    /// the final, smoothed profile to - the same number, so a route the
    /// solver accepted can't come out of relaxation steeper than it went in.
    pub(crate) max_grade: f32,
    /// Weight on `grade^2` in [`edge_cost`] - a graded road is built to stay
    /// gentle, so its cost turns up fast as grade climbs; a track already
    /// tolerates rougher going, so this matters less to it.
    pub(crate) slope_weight: f32,
    /// Weight on absolute height change, standing in for the cut-and-fill
    /// earthwork a graded profile pays for in full and a track mostly
    /// avoids by just following the ground instead of reshaping it.
    pub(crate) cutfill_weight: f32,
    /// Flat cost added to a step that touches water - standing in for a
    /// bridge or ford until #32/#33 give either a real structure. Higher
    /// for [`TRACK`]: nothing case for a track to ford deep, cold water the
    /// way a graded road's future bridge could span it.
    pub(crate) water_penalty: f32,
    /// Weight (times step length) on the wetland archetype's blended
    /// weight at the step's midpoint - marsh is expensive going for either
    /// profile, worse for a graded road's earthwork than for a track that
    /// can pick a drier line through it.
    pub(crate) biome_weight: f32,
    /// Half the drivable width of this profile's road, in metres - a graded
    /// road built to carry the buggy at speed vs. a track barely wider than
    /// the tyres that wore it in. Read by `crate::world::road_geometry`'s
    /// corridor stamp; #31 itself has no notion of width.
    pub(crate) half_width: f32,
    /// Curvature bound (1/turn-radius, per metre) `crate::world::road_geometry`'s
    /// lateral relaxation holds the centreline to - see
    /// [`max_curvature_for_design_speed`]. Tying it to the tyre model's
    /// actual grip limit rather than an arbitrary "looks curvy enough"
    /// number is what makes a finished road drivable at speed by
    /// construction, per the issue's own framing.
    pub(crate) max_curvature: f32,
}

pub(crate) const GRADED: RoadProfile = RoadProfile {
    name: "graded",
    max_grade: 0.30,
    slope_weight: 40.0,
    cutfill_weight: 3.0,
    water_penalty: 140.0,
    biome_weight: 6.0,
    half_width: GRADED_HALF_WIDTH,
    max_curvature: max_curvature_for_design_speed(GRADED_DESIGN_SPEED, GRADED_HALF_WIDTH),
};

pub(crate) const TRACK: RoadProfile = RoadProfile {
    name: "track",
    max_grade: 0.50,
    slope_weight: 14.0,
    cutfill_weight: 0.6,
    water_penalty: 260.0,
    biome_weight: 2.0,
    half_width: TRACK_HALF_WIDTH,
    max_curvature: max_curvature_for_design_speed(TRACK_DESIGN_SPEED, TRACK_HALF_WIDTH),
};

/// Cost of one routing-grid step from `a` to `b` under `profile`, or `None`
/// if `profile.max_grade` rules the step out entirely.
fn edge_cost(terrain: &Terrain, profile: &RoadProfile, a: Vec2, b: Vec2) -> Option<f32> {
    let length = a.distance(b);
    let rise = (terrain.height(b.x, b.y) - terrain.height(a.x, a.y)).abs();
    let grade = rise / length;
    if grade > profile.max_grade {
        return None;
    }

    let mut cost = length;
    cost += length * profile.slope_weight * grade * grade;
    cost += rise * profile.cutfill_weight;

    if terrain.is_underwater(a.x, a.y) || terrain.is_underwater(b.x, b.y) {
        cost += profile.water_penalty;
    }

    let mid = (a + b) * 0.5;
    if let Some(wetland) =
        terrain
            .field()
            .biome()
            .sample_archetype_weight(biomes::WETLAND as u8, mid.x, mid.y)
    {
        cost += wetland * profile.biome_weight * length;
    }

    Some(cost)
}

// ---------------------------------------------------------------------------
// A* solver
// ---------------------------------------------------------------------------

/// One entry in [`astar`]'s open set. Tie-breaks on `index` rather than
/// insertion order or raw priority-float bits, the same discipline
/// `crate::world::erosion`'s `FloodEntry` uses for its own priority-flood
/// heap - two runs against the same seed must pop ties in exactly the same
/// order for the search to be reproducible.
#[derive(Clone, Copy)]
struct QueueEntry {
    priority: f32,
    index: usize,
}

impl PartialEq for QueueEntry {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.index == other.index
    }
}
impl Eq for QueueEntry {}

impl Ord for QueueEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap is a max-heap and the search wants the lowest priority
        // popped first, so the natural float order is reversed; ties then
        // fall back to the grid index, smallest first, rather than being
        // left to whichever entry happened to be pushed first.
        other
            .priority
            .partial_cmp(&self.priority)
            .unwrap_or(Ordering::Equal)
            .then_with(|| other.index.cmp(&self.index))
    }
}
impl PartialOrd for QueueEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The 8 grid steps a routing node can take, in a fixed order - determinism
/// does not actually depend on this order (the heap's own tie-break
/// handles that), but a fixed order still means nothing about the search's
/// behaviour is left to `HashMap`-style incidental iteration.
const NEIGHBOUR_OFFSETS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

/// Admissible A* heuristic: straight-line distance to the goal, times the
/// cheapest a step could ever cost per metre (flat, dry, no earthwork,
/// grade zero) - see [`edge_cost`], where that floor is exactly `length`
/// itself. Never overestimates the true remaining cost, which is what
/// keeps the search optimal.
fn heuristic(from: Vec2, goal: Vec2) -> f32 {
    from.distance(goal)
}

/// Least-cost path between two routing grid cells under `profile`, as a
/// sequence of grid coordinates from `start` to `goal` inclusive, alongside
/// its total cost. `None` if `profile.max_grade` walls off every route
/// between them.
fn astar(
    terrain: &Terrain,
    profile: &RoadProfile,
    start: (usize, usize),
    goal: (usize, usize),
) -> Option<(Vec<(usize, usize)>, f32)> {
    astar_with(terrain, profile, start, goal, &|_| 0.0)
}

/// [`astar`] with an extra cost per metre stepped, read at each step's
/// destination - how [`crate::world::circuit`] keeps a lap's later legs off
/// the ground its earlier legs already took. `extra` must be non-negative
/// so the heuristic stays admissible.
pub(crate) fn astar_with(
    terrain: &Terrain,
    profile: &RoadProfile,
    start: (usize, usize),
    goal: (usize, usize),
    extra: &dyn Fn(Vec2) -> f32,
) -> Option<(Vec<(usize, usize)>, f32)> {
    let n = ROUTE_RESOLUTION;
    let start_i = cell_index(start.0, start.1);
    let goal_i = cell_index(goal.0, goal.1);
    let goal_pos = cell_world(goal.0, goal.1);

    let mut g_score = vec![f32::INFINITY; n * n];
    let mut came_from = vec![usize::MAX; n * n];
    let mut visited = vec![false; n * n];
    let mut heap = BinaryHeap::new();

    g_score[start_i] = 0.0;
    heap.push(QueueEntry {
        priority: heuristic(cell_world(start.0, start.1), goal_pos),
        index: start_i,
    });

    while let Some(QueueEntry { index, .. }) = heap.pop() {
        if visited[index] {
            continue;
        }
        visited[index] = true;
        if index == goal_i {
            let mut path = vec![(goal_i % n, goal_i / n)];
            let mut cur = goal_i;
            while cur != start_i {
                cur = came_from[cur];
                path.push((cur % n, cur / n));
            }
            path.reverse();
            return Some((path, g_score[goal_i]));
        }

        let (ix, iz) = (index % n, index / n);
        let here = cell_world(ix, iz);
        let g = g_score[index];
        for (dx, dz) in NEIGHBOUR_OFFSETS {
            let (nix, niz) = (ix as i32 + dx, iz as i32 + dz);
            if nix < 0 || niz < 0 || nix >= n as i32 || niz >= n as i32 {
                continue;
            }
            let (nix, niz) = (nix as usize, niz as usize);
            let neighbour_index = cell_index(nix, niz);
            if visited[neighbour_index] {
                continue;
            }
            let there = cell_world(nix, niz);
            let Some(step) = edge_cost(terrain, profile, here, there) else {
                continue;
            };
            let step = step + extra(there) * here.distance(there);
            let tentative = g + step;
            if tentative < g_score[neighbour_index] {
                g_score[neighbour_index] = tentative;
                came_from[neighbour_index] = index;
                heap.push(QueueEntry {
                    priority: tentative + heuristic(there, goal_pos),
                    index: neighbour_index,
                });
            }
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Douglas-Peucker simplification
// ---------------------------------------------------------------------------

/// How far (in metres) a raw path point may stray from the straight line
/// between two kept points before it earns a kept point of its own. Well
/// under [`ROUTE_SPACING`] but comfortably past the largest deviation a
/// diagonal zig-zag along an otherwise-straight run can produce
/// (`ROUTE_SPACING / 2`, about 8 m), so a staircase that is really just a
/// straight line collapses to one, while a genuine turn does not.
pub(crate) const SIMPLIFY_EPSILON: f32 = 6.0;

fn perpendicular_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-6 {
        return p.distance(a);
    }
    let t = (p - a).dot(ab) / len_sq;
    let projection = a + ab * t;
    p.distance(projection)
}

/// Ramer-Douglas-Peucker simplification of a raw grid-staircase path into a
/// polyline that keeps only the points a straight run between its
/// neighbours can't already stand in for.
/// [`simplify`] for a closed loop (the last point joins back to the first,
/// and is not repeated): split at the first point and the point farthest
/// from it, simplify each half, and join them.
pub(crate) fn simplify_closed(points: &[Vec2], epsilon: f32) -> Vec<Vec2> {
    if points.len() < 4 {
        return points.to_vec();
    }
    let far = (0..points.len())
        .max_by(|&a, &b| {
            points[a]
                .distance_squared(points[0])
                .total_cmp(&points[b].distance_squared(points[0]))
        })
        .unwrap_or(0);
    let mut first = simplify(&points[..=far], epsilon);
    let mut second_half: Vec<Vec2> = points[far..].to_vec();
    second_half.push(points[0]);
    let second = simplify(&second_half, epsilon);
    first.pop();
    first.extend(second);
    first.pop(); // the loop's first point again
    first
}

pub(crate) fn simplify(points: &[Vec2], epsilon: f32) -> Vec<Vec2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let (first, last) = (points[0], points[points.len() - 1]);
    let mut max_dist = 0.0f32;
    let mut split = 0;
    for (i, &p) in points.iter().enumerate().take(points.len() - 1).skip(1) {
        let d = perpendicular_distance(p, first, last);
        if d > max_dist {
            max_dist = d;
            split = i;
        }
    }
    if max_dist > epsilon {
        let mut left = simplify(&points[..=split], epsilon);
        let right = simplify(&points[split..], epsilon);
        left.pop(); // shared with `right`'s first point - keep one copy
        left.extend(right);
        left
    } else {
        vec![first, last]
    }
}

// ---------------------------------------------------------------------------
// Topology: minimum spanning tree + loop-closing extras
// ---------------------------------------------------------------------------

/// Disjoint-set forest with path compression and union by rank, exactly the
/// textbook structure Kruskal's algorithm needs - nothing about it is
/// specific to roads.
struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            rank: vec![0; n],
        }
    }

    fn find(&mut self, x: usize) -> usize {
        if self.parent[x] != x {
            self.parent[x] = self.find(self.parent[x]);
        }
        self.parent[x]
    }

    /// Unions the sets containing `a` and `b`, returning `true` if they were
    /// previously distinct (an edge Kruskal's algorithm should keep) or
    /// `false` if they were already the same set (the edge would only close
    /// a cycle).
    fn union(&mut self, a: usize, b: usize) -> bool {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra == rb {
            return false;
        }
        match self.rank[ra].cmp(&self.rank[rb]) {
            Ordering::Less => self.parent[ra] = rb,
            Ordering::Greater => self.parent[rb] = ra,
            Ordering::Equal => {
                self.parent[rb] = ra;
                self.rank[ra] += 1;
            }
        }
        true
    }
}

/// Every Gabriel-graph edge among `sites`: `(a, b)` qualifies iff no third
/// site lies inside the circle with `a`-`b` as its diameter (Gabriel 1969).
/// This is the β=1 skeleton the issue's "β-skeleton extra edges" refers to -
/// a well-known way to keep a geometric graph planar-ish and free of long
/// edges that pass needlessly close to an uninvolved site, without the
/// combinatorial cost of a full Delaunay triangulation this project has no
/// other use for.
fn gabriel_edges(sites: &[Site]) -> Vec<(usize, usize)> {
    let mut edges = Vec::new();
    for a in 0..sites.len() {
        for b in (a + 1)..sites.len() {
            let mid = (sites[a].pos + sites[b].pos) * 0.5;
            let radius_sq = sites[a].pos.distance_squared(sites[b].pos) / 4.0;
            let blocked = (0..sites.len())
                .filter(|&c| c != a && c != b)
                .any(|c| mid.distance_squared(sites[c].pos) < radius_sq);
            if !blocked {
                edges.push((a, b));
            }
        }
    }
    edges
}

/// The `k` nearest other sites to each site, as a safety net alongside the
/// Gabriel graph: on an unusual layout the Gabriel graph alone can leave a
/// site with very few candidate edges (or, in a degenerate case, none), and
/// this guarantees every site offers the solver at least `k` plausible
/// connections to try before topology gives up on it.
fn nearest_neighbour_edges(sites: &[Site], k: usize) -> Vec<(usize, usize)> {
    let mut edges = Vec::new();
    for a in 0..sites.len() {
        let mut others: Vec<usize> = (0..sites.len()).filter(|&b| b != a).collect();
        others.sort_by(|&x, &y| {
            let dx = sites[a].pos.distance_squared(sites[x].pos);
            let dy = sites[a].pos.distance_squared(sites[y].pos);
            dx.partial_cmp(&dy)
                .unwrap_or(Ordering::Equal)
                .then(x.cmp(&y))
        });
        for &b in others.iter().take(k) {
            edges.push((a.min(b), a.max(b)));
        }
    }
    edges
}

/// How many nearest neighbours [`nearest_neighbour_edges`] offers each site
/// as a fallback candidate set alongside the Gabriel graph.
const K_NEAREST: usize = 5;

/// Extra Gabriel edges kept beyond the minimum spanning tree, closing
/// loops so the network circulates rather than radiating from one hub - "a
/// handful," per the issue, rather than every Gabriel edge the MST didn't
/// already use, which would leave the network about as dense as the full
/// Gabriel graph itself.
fn max_loop_edges(site_count: usize) -> usize {
    (site_count / 4).max(1)
}

// ---------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------

/// One least-cost connection between two [`Site`]s.
pub(crate) struct RoadEdge {
    pub a: usize,
    pub b: usize,
    pub cost: f32,
    /// Simplified route from `sites[a]` to `sites[b]`, in that order.
    pub polyline: Vec<Vec2>,
}

/// The routed network for one seed: every site [`select_sites`] kept, and
/// every edge the minimum-spanning-tree-plus-loops topology step kept
/// between them.
pub(crate) struct RoadNetwork {
    pub sites: Vec<Site>,
    pub edges: Vec<RoadEdge>,
}

/// Builds the road network for `terrain` under `profile`.
///
/// Candidate edges come from the union of the Gabriel graph and each site's
/// `K_NEAREST` nearest neighbours (Euclidean, not path cost - route cost
/// isn't known until A* has actually run) rather than every possible site
/// pair: with up to [`MAX_SITES`] sites that would be `O(n^2)` real A*
/// searches over a grid already sized for dozens of them, not hundreds.
/// Kruskal's algorithm then picks the minimum spanning tree from the
/// candidates A* actually found a path for, and a handful of the remaining
/// Gabriel edges whose endpoints the tree already connects are added back
/// to close loops - see [`max_loop_edges`].
pub(crate) fn generate(terrain: &Terrain, profile: &RoadProfile) -> RoadNetwork {
    let sites = select_sites(terrain);
    if sites.len() < 2 {
        return RoadNetwork {
            sites,
            edges: Vec::new(),
        };
    }

    let mut candidates: Vec<(usize, usize)> = gabriel_edges(&sites);
    candidates.extend(nearest_neighbour_edges(&sites, K_NEAREST));
    candidates.sort_unstable();
    candidates.dedup();

    struct Scored {
        a: usize,
        b: usize,
        cost: f32,
        polyline: Vec<Vec2>,
    }

    let mut scored: Vec<Scored> = Vec::new();
    for (a, b) in candidates {
        if let Some((path, cost)) = astar(terrain, profile, sites[a].cell, sites[b].cell) {
            let raw: Vec<Vec2> = path.iter().map(|&(ix, iz)| cell_world(ix, iz)).collect();
            scored.push(Scored {
                a,
                b,
                cost,
                polyline: simplify(&raw, SIMPLIFY_EPSILON),
            });
        }
    }
    // Ascending cost, ties broken by the fixed (a, b) order `candidates`
    // already carries (a stable sort preserves that) - never left to
    // whatever order A* happened to finish its searches in.
    scored.sort_by(|x, y| x.cost.partial_cmp(&y.cost).unwrap_or(Ordering::Equal));

    let mut spanning = UnionFind::new(sites.len());
    let mut mst: HashSet<usize> = HashSet::new();
    for (i, edge) in scored.iter().enumerate() {
        if spanning.union(edge.a, edge.b) {
            mst.insert(i);
        }
    }

    let mut edges: Vec<RoadEdge> = mst
        .iter()
        .map(|&i| RoadEdge {
            a: scored[i].a,
            b: scored[i].b,
            cost: scored[i].cost,
            polyline: scored[i].polyline.clone(),
        })
        .collect();
    // `HashSet` iteration order is not fixed - sort the kept MST edges into
    // a deterministic order before anything downstream (tests, later a
    // stamping pass) walks `edges` expecting a repeatable order.
    edges.sort_by_key(|e| (e.a, e.b));

    let mut final_forest = UnionFind::new(sites.len());
    for i in &mst {
        final_forest.union(scored[*i].a, scored[*i].b);
    }
    let cap = max_loop_edges(sites.len());
    let mut extras = 0;
    for (i, edge) in scored.iter().enumerate() {
        if extras >= cap {
            break;
        }
        if mst.contains(&i) {
            continue;
        }
        if final_forest.find(edge.a) == final_forest.find(edge.b) {
            edges.push(RoadEdge {
                a: edge.a,
                b: edge.b,
                cost: edge.cost,
                polyline: edge.polyline.clone(),
            });
            extras += 1;
        }
    }

    RoadNetwork { sites, edges }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: u64 = 2024;

    /// An exact-integer summary of a network's sites: position (rounded to
    /// millimetres) and kind. Comparable with plain `==` without needing
    /// `RoadNetwork`/`Site` themselves to implement `PartialEq` just for
    /// tests - paired with [`edge_endpoints`] for the edges themselves.
    fn network_signature(network: &RoadNetwork) -> Vec<(i64, i64, SiteKindTag)> {
        network
            .sites
            .iter()
            .map(|s| {
                (
                    (s.pos.x * 1000.0).round() as i64,
                    (s.pos.y * 1000.0).round() as i64,
                    SiteKindTag::from(s.kind),
                )
            })
            .collect()
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum SiteKindTag {
        Pass,
        Ford,
        ValleyFloor,
    }
    impl From<SiteKind> for SiteKindTag {
        fn from(kind: SiteKind) -> Self {
            match kind {
                SiteKind::Pass => SiteKindTag::Pass,
                SiteKind::Ford => SiteKindTag::Ford,
                SiteKind::ValleyFloor => SiteKindTag::ValleyFloor,
            }
        }
    }

    fn edge_endpoints(network: &RoadNetwork) -> Vec<(usize, usize)> {
        network.edges.iter().map(|e| (e.a, e.b)).collect()
    }

    #[test]
    fn generation_is_bit_for_bit_deterministic() {
        let terrain = Terrain::new(SEED);
        let a = generate(&terrain, &GRADED);
        let b = generate(&terrain, &GRADED);
        assert_eq!(
            network_signature(&a),
            network_signature(&b),
            "two runs against the same seed picked different sites"
        );
        assert_eq!(
            edge_endpoints(&a),
            edge_endpoints(&b),
            "two runs against the same seed picked different edges"
        );
    }

    #[test]
    fn different_seeds_do_not_always_pick_identical_networks() {
        let a = generate(&Terrain::new(SEED), &GRADED);
        let b = generate(&Terrain::new(SEED + 1), &GRADED);
        assert!(
            network_signature(&a) != network_signature(&b)
                || edge_endpoints(&a) != edge_endpoints(&b),
            "two different seeds produced exactly the same network - suspiciously seed-independent"
        );
    }

    /// #31's own acceptance criterion: no route ever proposes a grade a
    /// profile's own `max_grade` forbids, across a real spread of seeds -
    /// checked directly against the simplified polyline actually kept, not
    /// just the raw A* search that produced it (simplification could in
    /// principle straight-line across a grade the raw staircase avoided).
    #[test]
    fn networks_never_climb_a_face_the_profile_forbids() {
        // A handful of seeds, not the issue's full 50 - each one pays for a
        // real `Terrain::new` (erosion + biomes), and this already runs
        // twice per seed (once per profile). `--road-stats` on an explicit
        // seed is the tool for a deeper one-off check; this is the fast
        // regression gate `cargo test` pays for on every run.
        for seed in 0..6u64 {
            let terrain = Terrain::new(seed * 97 + 3);
            for profile in [&GRADED, &TRACK] {
                let network = generate(&terrain, profile);
                for edge in &network.edges {
                    for pair in edge.polyline.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        let length = a.distance(b);
                        if length < 1e-3 {
                            continue;
                        }
                        let rise = (terrain.height(b.x, b.y) - terrain.height(a.x, a.y)).abs();
                        let grade = rise / length;
                        assert!(
                            grade <= profile.max_grade + 1e-3,
                            "{} profile, seed {seed}: simplified edge segment grade {grade:.3} \
                             exceeds max_grade {}",
                            profile.name,
                            profile.max_grade
                        );
                    }
                }
            }
        }
    }

    /// #31's other acceptance criterion: a network with more than four sites
    /// should circulate rather than radiate from one hub. Checked over a
    /// spread of seeds rather than asserted on every single one - terrain is
    /// under no obligation to offer a loop-closing Gabriel edge that also
    /// clears `GRADED`'s `max_grade`, so this demands it holds on most seeds
    /// tried.
    ///
    /// 18 seeds here, not the issue's full 50 - see
    /// `networks_never_climb_a_face_the_profile_forbids`'s comment on the
    /// same tradeoff. `--road-stats` against an explicit seed is how to
    /// check any specific one by hand.
    #[test]
    fn most_multi_site_networks_contain_a_loop() {
        let mut checked = 0;
        let mut looped = 0;
        for seed in 0..18u64 {
            let terrain = Terrain::new(seed * 733 + 11);
            let network = generate(&terrain, &GRADED);
            if network.sites.len() <= 4 {
                continue;
            }
            checked += 1;
            // A tree over n sites has exactly n-1 edges; any more than that
            // means at least one edge closes a cycle somewhere in the graph.
            if network.edges.len() > network.sites.len() - 1 {
                looped += 1;
            }
        }
        assert!(
            checked >= 6,
            "too few seeds produced more than four sites ({checked}) to judge this on"
        );
        assert!(
            looped * 100 >= checked * 80,
            "only {looped}/{checked} multi-site seeds contained a loop, expected most of them to"
        );
    }

    #[test]
    // Both sides are `const`, so clippy sees this as pointless - it's a
    // regression test pinning the profiles' relative ordering, not a runtime
    // check, and belongs in the test suite next to the rest of that ordering
    // rather than as a silent `const _: () = assert!(...)` no one runs.
    #[allow(clippy::assertions_on_constants)]
    fn track_tolerates_steeper_ground_than_graded() {
        assert!(
            TRACK.max_grade > GRADED.max_grade,
            "a track that merely wears a line into the ground should tolerate a steeper grade \
             than a road that cuts and fills to stay gentle"
        );
    }

    #[test]
    fn douglas_peucker_collapses_a_straight_line_to_its_endpoints() {
        let points: Vec<Vec2> = (0..20).map(|i| Vec2::new(i as f32 * 5.0, 0.0)).collect();
        let simplified = simplify(&points, SIMPLIFY_EPSILON);
        assert_eq!(
            simplified,
            vec![points[0], points[points.len() - 1]],
            "a perfectly straight run should collapse to just its two endpoints"
        );
    }

    #[test]
    fn douglas_peucker_keeps_a_real_corner() {
        let mut points: Vec<Vec2> = (0..10).map(|i| Vec2::new(i as f32 * 5.0, 0.0)).collect();
        for i in 0..10 {
            points.push(Vec2::new(45.0, i as f32 * 5.0));
        }
        let simplified = simplify(&points, SIMPLIFY_EPSILON);
        assert!(
            simplified.len() >= 3,
            "a route with a genuine right-angle turn simplified away to a straight line"
        );
    }

    #[test]
    fn gabriel_graph_excludes_an_edge_with_a_site_in_the_way() {
        let sites = vec![
            Site {
                pos: Vec2::new(-100.0, 0.0),
                kind: SiteKind::Pass,
                cell: (0, 0),
            },
            Site {
                pos: Vec2::new(100.0, 0.0),
                kind: SiteKind::Pass,
                cell: (0, 0),
            },
            Site {
                pos: Vec2::new(0.0, 0.0),
                kind: SiteKind::Pass,
                cell: (0, 0),
            },
        ];
        let edges = gabriel_edges(&sites);
        assert!(
            !edges.contains(&(0, 1)),
            "a site sitting exactly between two others should block their direct Gabriel edge"
        );
        assert!(edges.contains(&(0, 2)));
        assert!(edges.contains(&(1, 2)));
    }

    #[test]
    fn union_find_reports_an_edge_within_the_same_set_as_redundant() {
        let mut uf = UnionFind::new(4);
        assert!(uf.union(0, 1));
        assert!(uf.union(1, 2));
        assert!(!uf.union(0, 2), "0 and 2 were already joined via 1");
        assert!(uf.union(2, 3));
    }
}
