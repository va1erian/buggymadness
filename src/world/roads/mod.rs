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
//! [`RouteGrid`] at [`ROUTE_SPACING`] metres over the field's baked area,
//! coarser than [`crate::world::WorldField`]'s 4 m coarse layers.
//! Running A* candidate-pair searches directly on the coarse grid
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
use crate::config::WATER_LEVEL;
use crate::terrain::Terrain;

mod cells;
mod profile;
mod search;
mod simplification;
mod sites;
#[cfg(test)]
mod tests;
mod topology;

pub(crate) use cells::RouteCells;
pub(crate) use profile::*;
pub(crate) use search::*;
pub(crate) use simplification::*;
pub(crate) use sites::*;
use topology::*;

/// Spacing of the routing search grid, in metres. Matches [`crate::world`]'s
/// own biome grid spacing - see the module doc's "Search grid" section for
/// why this is coarser than the 4 m coarse layers.
pub(crate) const ROUTE_SPACING: f32 = 16.0;
/// Cells kept clear of the grid's own edge when scanning for sites, so a
/// candidate is never picked from ground already deep in
/// [`crate::world::edge_fade`]'s taper, where the analytic terrain and the
/// biome/flow data it would be costed against are pulling in different
/// directions. `20` cells is 320 m, comfortably past `EDGE_FADE`'s own
/// 300 m band.
pub(crate) const EDGE_MARGIN_CELLS: usize = 20;

/// The routing search grid: [`ROUTE_SPACING`] metres apart over the same
/// square as the field's coarse layers - the same mapping every
/// [`crate::world::Grid`] uses, kept independent of that type since the
/// routing grid stores no per-cell data of its own, only positions to query
/// [`Terrain`] at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RouteGrid {
    /// World position of cell `(0, 0)`, the square's least corner.
    origin: Vec2,
    /// Cells across one edge.
    n: usize,
}

impl RouteGrid {
    /// The routing grid over `field`'s baked area.
    pub(crate) fn of(field: &crate::world::WorldField) -> Self {
        let (lo, hi) = field.bounds();
        Self {
            origin: lo,
            n: ((hi.x - lo.x) / ROUTE_SPACING).floor() as usize + 1,
        }
    }

    /// Cells across one edge.
    pub(crate) fn n(&self) -> usize {
        self.n
    }

    /// World position of a cell.
    pub(crate) fn world(&self, ix: usize, iz: usize) -> Vec2 {
        self.origin + Vec2::new(ix as f32, iz as f32) * ROUTE_SPACING
    }

    /// Index of a cell in a row-major array over the grid.
    pub(crate) fn index(&self, ix: usize, iz: usize) -> usize {
        iz * self.n + ix
    }

    /// The cell nearest `p`, clamped to the grid.
    pub(crate) fn cell(&self, p: Vec2) -> (usize, usize) {
        let clamp = |v: f32, o: f32| {
            (((v - o) / ROUTE_SPACING).round() as i32).clamp(0, self.n as i32 - 1) as usize
        };
        (clamp(p.x, self.origin.x), clamp(p.y, self.origin.y))
    }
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

/// Deepest cut or highest fill a built road may need anywhere along it, in
/// metres. Past this the road is a canyon through a mountain's flank, not
/// a road along it - and a notch far narrower than the far terrain ring's
/// cells, which it cannot follow (see `chunks::ChunkSpec::LOD1`'s seam
/// bias).
const MAX_EARTHWORK: f32 = 16.0;

/// Whether a road along `polyline` can be built as `profile` builds it:
/// judged on the very centreline [`crate::world::road_geometry`] will
/// relax it into, not the A* path. A* holds every step to the grade, but up
/// a mountainside it does so with switchbacks the relaxation straightens,
/// leaving the ends further apart in height than any profile can join (the
/// grade solver can then only split the difference with a cliff at each
/// end); and across a massif's spur the graded profile can run tens of
/// metres under the ground.
fn can_be_built(terrain: &Terrain, profile: &RoadProfile, polyline: &[Vec2]) -> bool {
    let edge = RoadEdge {
        a: 0,
        b: 0,
        cost: 0.0,
        polyline: polyline.to_vec(),
    };
    let stations = crate::world::road_geometry::relaxed_centreline(terrain, &edge, profile);
    let grade = profile
        .max_grade
        .min(crate::world::road_geometry::NETWORK_MAX_GRADE);
    let graded = stations.windows(2).all(|pair| {
        let run = pair[0].pos.distance(pair[1].pos);
        (pair[1].height - pair[0].height).abs() <= grade * run * 1.02 + 1e-3
    });
    graded
        && stations.iter().all(|station| {
            let ground = terrain.height(station.pos.x, station.pos.y);
            (station.height - ground).abs() <= MAX_EARTHWORK
        })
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

    let cells = RouteCells::build(terrain);
    let mut scored: Vec<Scored> = Vec::new();
    for (a, b) in candidates {
        if let Some((path, cost)) = astar(&cells, profile, sites[a].cell, sites[b].cell) {
            let raw: Vec<Vec2> = path
                .iter()
                .map(|&(ix, iz)| cells.grid().world(ix, iz))
                .collect();
            let polyline = simplify(&raw, SIMPLIFY_EPSILON);
            if !can_be_built(terrain, profile, &polyline) {
                continue;
            }
            scored.push(Scored {
                a,
                b,
                cost,
                polyline,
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
