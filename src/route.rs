//! A drivable route over the road network: the line a road race follows.
//!
//! [`crate::world::roads`] produces a *network* - sites joined by edges - which
//! is not something a race can be run on directly. A race wants one line with a
//! start and a finish, so [`plan`] picks one out of the network: a closed lap if
//! the roads loop back on themselves (the cleanest such loop there is, since most
//! loops in a real network have some defect), otherwise a there-and-back along the
//! longest run of road that suits a race.
//!
//! The graph is tiny (at most a few dozen sites), so this favours the obvious
//! algorithm over a clever one: a plain Dijkstra, run once per candidate.

use macroquad::math::Vec2;

use crate::terrain::Terrain;

/// Lap length the planner aims for, in metres. A lap this long takes a minute
/// or so at the buggy's cruising speed, about what a flag circuit takes.
const TARGET_LAP: f32 = 2000.0;
/// Shortest closed lap worth racing; anything smaller is a roundabout.
const MIN_LAP: f32 = 600.0;
/// Shortest one-way run for the there-and-back fallback.
const MIN_OUT_AND_BACK: f32 = 300.0;
/// Spacing of the samples [`Route::nearest`] searches, in metres.
const SEARCH_STEP: f32 = 4.0;
/// Closest two separate legs of a lap may come, in metres: a couple of road
/// widths, so a driver on one can never be mistaken for one on the other.
const MIN_SEPARATION: f32 = 30.0;
/// Stretches of route nearer than this along it are one bend, not two legs, so
/// their closeness doesn't count. Also the longest hairpin that is allowed to
/// fold back on itself.
const NEIGHBOUR_ARC: f32 = 150.0;
/// Spacing of the samples [`Route::runs_alongside_itself`] compares, in metres.
const OVERLAP_STEP: f32 = 10.0;
/// A lap that turns more than this within [`CUSP_SPAN`] metres, in radians (about
/// 145 degrees), has a cusp: a right-angle junction is fine, a near reversal is not.
const MAX_TURN: f32 = 2.5;
/// Stretch of road [`Route::has_cusp`] measures a turn over, in metres, and
/// how often it measures.
const CUSP_SPAN: f32 = 10.0;
const CUSP_STEP: f32 = 5.0;

/// One line of road, as a polyline with cumulative arc length.
///
/// Positions along it are addressed by arc length `s` in metres. On a closed
/// route `s` wraps, so a lap can be described by an unbroken run of `s` past
/// the route's own length; on an open one it clamps at the ends.
pub struct Route {
    points: Vec<Vec2>,
    /// Arc length at each point; `cumulative[0]` is `0.0`.
    cumulative: Vec<f32>,
    closed: bool,
}

impl Route {
    /// Builds a route from a polyline. `closed` means the last point joins
    /// back to the first, which is added as the final point if it isn't there
    /// already.
    pub(crate) fn new(mut points: Vec<Vec2>, closed: bool) -> Option<Self> {
        points.dedup_by(|a, b| a.distance_squared(*b) < 1e-6);
        if closed && points.len() > 2 && points[0].distance_squared(points[points.len() - 1]) > 1e-6
        {
            points.push(points[0]);
        }
        if points.len() < 2 {
            return None;
        }
        let mut cumulative = Vec::with_capacity(points.len());
        let mut total = 0.0;
        cumulative.push(0.0);
        for pair in points.windows(2) {
            total += pair[0].distance(pair[1]);
            cumulative.push(total);
        }
        Some(Self {
            points,
            cumulative,
            closed,
        })
    }

    pub fn length(&self) -> f32 {
        *self.cumulative.last().unwrap_or(&0.0)
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The most the route turns within [`CUSP_SPAN`] metres anywhere along it,
    /// in radians: `0` is dead straight, `PI` is a full reversal.
    ///
    /// The roads' own curvature is bounded so a car can follow them, but two
    /// edges meeting at a junction are not: their directions can differ by
    /// almost a half turn, a V-shaped tip that no buggy can round on a road
    /// this wide. Driven at any pace it ends up on the verge.
    pub fn sharpest_turn(&self) -> f32 {
        (0..)
            .map(|i| i as f32 * CUSP_STEP)
            .take_while(|&s| s < self.length())
            .map(|s| {
                let (here, ahead) = (self.at(s).1, self.at(s + CUSP_SPAN).1);
                here.dot(ahead).clamp(-1.0, 1.0).acos()
            })
            .fold(0.0, f32::max)
    }

    /// Whether the route turns back on itself within a few metres somewhere;
    /// see [`Route::sharpest_turn`].
    pub fn has_cusp(&self) -> bool {
        self.sharpest_turn() > MAX_TURN
    }

    /// How close two stretches of the route, far apart along it, come to each
    /// other, in metres - `INFINITY` if it has no such stretches.
    ///
    /// The road network routes each edge on its own, so two edges of a lap can
    /// run out and back over almost the same ground. Driven, that is a spur
    /// with a hairpin at the end, and worse for a race: a checkpoint on the
    /// return leg is within reach of a car still on the outbound one, and a
    /// driver's position on the route becomes ambiguous.
    pub fn closest_approach(&self) -> f32 {
        let samples: Vec<(f32, Vec2)> = (0..)
            .map(|i| i as f32 * OVERLAP_STEP)
            .take_while(|&s| s < self.length())
            .map(|s| (s, self.at(s).0))
            .collect();

        let mut closest = f32::INFINITY;
        for (i, &(si, pi)) in samples.iter().enumerate() {
            for &(sj, pj) in &samples[i + 1..] {
                // Along the route, either way round a lap.
                let apart = if self.closed {
                    (sj - si).min(self.length() - (sj - si))
                } else {
                    sj - si
                };
                if apart >= NEIGHBOUR_ARC {
                    closest = closest.min(pi.distance(pj));
                }
            }
        }
        closest
    }

    /// Whether two far-apart stretches of the route come close enough to be the
    /// same piece of road; see [`Route::closest_approach`].
    pub fn runs_alongside_itself(&self) -> bool {
        self.closest_approach() < MIN_SEPARATION
    }

    /// Position and unit direction of travel at arc length `s`.
    pub fn at(&self, s: f32) -> (Vec2, Vec2) {
        let length = self.length();
        let s = if self.closed {
            s.rem_euclid(length)
        } else {
            s.clamp(0.0, length)
        };
        let next = self
            .cumulative
            .partition_point(|&c| c <= s)
            .clamp(1, self.points.len() - 1);
        let (a, b) = (self.points[next - 1], self.points[next]);
        let span = self.cumulative[next] - self.cumulative[next - 1];
        let t = if span > 0.0 {
            (s - self.cumulative[next - 1]) / span
        } else {
            0.0
        };
        (a.lerp(b, t), (b - a).normalize_or(Vec2::Y))
    }

    /// The arc length within `lo..=hi` whose point is closest to `pos`.
    ///
    /// Searching a window rather than the whole route is what keeps this
    /// honest where the route passes near itself: a driver only ever means the
    /// stretch of road between the checkpoint it last took and the next one.
    pub fn nearest(&self, pos: Vec2, lo: f32, hi: f32) -> f32 {
        let steps = ((hi - lo) / SEARCH_STEP).ceil().max(1.0) as u32;
        let mut best = (f32::INFINITY, lo);
        for step in 0..=steps {
            let s = (lo + step as f32 * SEARCH_STEP).min(hi);
            let distance = self.at(s).0.distance_squared(pos);
            if distance < best.0 {
                best = (distance, s);
            }
        }
        best.1
    }
}

/// A journey along the graph: the links in travel order, each as
/// `(link, forward)` where `forward` means travelling `a` to `b`.
type Walk = Vec<(usize, bool)>;

/// A candidate lap and how it ranks against the others.
struct Lap {
    /// Lower is better: a lap with no [`Route::has_cusp`] beats one with, then
    /// one that doesn't [`Route::runs_alongside_itself`] beats one that does,
    /// and only then does the length closest to [`TARGET_LAP`] decide, in
    /// centimetres. The link it was built round breaks any remaining tie, so
    /// the choice never depends on search order.
    rank: (bool, bool, u32, usize),
    route: Route,
}

impl Lap {
    fn new(link: usize, route: Route) -> Self {
        let miss = ((route.length() - TARGET_LAP).abs() * 100.0) as u32;
        Self {
            rank: (route.has_cusp(), route.runs_alongside_itself(), miss, link),
            route,
        }
    }
}

/// One usable road edge, with its length.
struct Link {
    a: usize,
    b: usize,
    length: f32,
}

impl Link {
    fn other(&self, node: usize) -> usize {
        if self.a == node {
            self.b
        } else {
            self.a
        }
    }
}

/// The road network as a graph: nodes are sites, links are road edges.
struct Graph<'a> {
    links: Vec<Link>,
    /// Indices into `links` touching each node.
    adjacent: Vec<Vec<usize>>,
    /// The terrain's centreline for each link, in `links` order.
    lines: Vec<&'a [Vec2]>,
}

/// Shortest distances from one node, and the link each node was reached by.
#[derive(Clone)]
struct Paths {
    distance: Vec<f32>,
    via: Vec<Option<usize>>,
}

impl<'a> Graph<'a> {
    fn from_terrain(terrain: &'a Terrain) -> Self {
        let mut links = Vec::new();
        let mut lines = Vec::new();
        for (line, &(a, b)) in terrain.road_centrelines().iter().zip(terrain.road_links()) {
            let length: f32 = line.windows(2).map(|w| w[0].distance(w[1])).sum();
            // A stub shorter than a couple of grid rows is a junction detail,
            // not a road anyone could race along.
            if line.len() >= 2 && length > 20.0 && a != b {
                links.push(Link { a, b, length });
                lines.push(line.as_slice());
            }
        }
        let nodes = links.iter().map(|l| l.a.max(l.b) + 1).max().unwrap_or(0);
        let mut adjacent = vec![Vec::new(); nodes];
        for (index, link) in links.iter().enumerate() {
            adjacent[link.a].push(index);
            adjacent[link.b].push(index);
        }
        Self {
            links,
            adjacent,
            lines,
        }
    }

    /// Dijkstra from `from`, never crossing `banned`.
    fn paths(&self, from: usize, banned: Option<usize>) -> Paths {
        let n = self.adjacent.len();
        let mut distance = vec![f32::INFINITY; n];
        let mut via = vec![None; n];
        let mut done = vec![false; n];
        distance[from] = 0.0;
        for _ in 0..n {
            // O(n^2) selection: n is a few dozen, so a heap would only add code.
            let Some(node) = (0..n)
                .filter(|&i| !done[i] && distance[i].is_finite())
                .min_by(|&x, &y| distance[x].total_cmp(&distance[y]).then(x.cmp(&y)))
            else {
                break;
            };
            done[node] = true;
            for &edge in &self.adjacent[node] {
                if Some(edge) == banned {
                    continue;
                }
                let next = self.links[edge].other(node);
                let candidate = distance[node] + self.links[edge].length;
                if candidate < distance[next] {
                    distance[next] = candidate;
                    via[next] = Some(edge);
                }
            }
        }
        Paths { distance, via }
    }

    /// The links from `from` to `to`, in travel order, as `(link, forward)`
    /// where `forward` means travelling `a` to `b`.
    fn walk(&self, paths: &Paths, from: usize, to: usize) -> Walk {
        let mut walk = Vec::new();
        let mut node = to;
        while node != from {
            let edge = paths.via[node].expect("walk called for an unreachable node");
            let previous = self.links[edge].other(node);
            walk.push((edge, self.links[edge].a == previous));
            node = previous;
        }
        walk.reverse();
        walk
    }

    /// The polyline along a walk.
    fn trace(&self, walk: &[(usize, bool)]) -> Vec<Vec2> {
        let mut points: Vec<Vec2> = Vec::new();
        for &(edge, forward) in walk {
            if forward {
                points.extend(self.lines[edge].iter());
            } else {
                points.extend(self.lines[edge].iter().rev());
            }
        }
        points
    }

    /// The best closed lap: for each link, the shortest way back around
    /// without it makes a simple cycle, and the best of those cycles wins.
    ///
    /// Best is ranked, not filtered - see [`Lap::rank`]. Most cycles in a real
    /// network have some defect, since the edges are routed one at a time and
    /// often share ground, so demanding a clean one would leave most seeds with
    /// nothing; this takes the cleanest there is.
    fn best_lap(&self) -> Option<Route> {
        let mut best: Option<Lap> = None;
        for (index, link) in self.links.iter().enumerate() {
            let paths = self.paths(link.b, Some(index));
            if !paths.distance[link.a].is_finite() {
                continue;
            }
            let length = paths.distance[link.a] + link.length;
            if length < MIN_LAP {
                continue;
            }
            // Round the far side back, then close the loop over `index`.
            let mut walk = self.walk(&paths, link.b, link.a);
            walk.push((index, true));
            let Some(route) = Route::new(self.trace(&walk), true) else {
                continue;
            };

            let lap = Lap::new(index, route);
            if best.as_ref().is_none_or(|best| lap.rank < best.rank) {
                best = Some(lap);
            }
        }
        best.map(|lap| lap.route)
    }

    /// The best there-and-back: the pair of sites whose shortest connection
    /// sits closest to half of [`TARGET_LAP`].
    fn best_run(&self) -> Option<Walk> {
        let mut best: Option<(f32, usize, usize, Paths)> = None;
        for from in 0..self.adjacent.len() {
            let paths = self.paths(from, None);
            for to in 0..self.adjacent.len() {
                let length = paths.distance[to];
                if !length.is_finite() || length < MIN_OUT_AND_BACK {
                    continue;
                }
                let miss = (length - TARGET_LAP / 2.0).abs();
                if best
                    .as_ref()
                    .is_none_or(|(best_miss, ..)| miss < *best_miss)
                {
                    best = Some((miss, from, to, paths.clone()));
                }
            }
        }
        best.map(|(_, from, to, paths)| self.walk(&paths, from, to))
    }
}

/// Picks a route out of `terrain`'s road network, or `None` when the roads
/// give nothing worth racing on (no network at all, or only stubs).
pub fn plan(terrain: &Terrain) -> Option<Route> {
    if let Some(circuit) = terrain.race_circuit() {
        if let Some(route) = Route::new(circuit.to_vec(), true) {
            return Some(route);
        }
    }
    let graph = Graph::from_terrain(terrain);
    if let Some(lap) = graph.best_lap() {
        return Some(lap);
    }

    let walk = graph.best_run()?;
    let mut points = graph.trace(&walk);
    // Out to the far end, then back the way it came.
    let back: Vec<Vec2> = points.iter().rev().skip(1).copied().collect();
    points.extend(back);
    Route::new(points, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Route {
        let corners = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 100.0),
            Vec2::new(0.0, 100.0),
        ];
        Route::new(corners, true).unwrap()
    }

    #[test]
    fn a_closed_route_gains_its_closing_segment() {
        let route = square();
        assert!((route.length() - 400.0).abs() < 1e-3);
    }

    #[test]
    fn arc_length_wraps_on_a_closed_route_and_clamps_on_an_open_one() {
        let closed = square();
        let (wrapped, _) = closed.at(450.0);
        let (direct, _) = closed.at(50.0);
        assert!(wrapped.distance(direct) < 1e-3);

        let open = Route::new(vec![Vec2::ZERO, Vec2::new(10.0, 0.0)], false).unwrap();
        assert_eq!(open.at(-5.0).0, Vec2::ZERO);
        assert_eq!(open.at(99.0).0, Vec2::new(10.0, 0.0));
    }

    #[test]
    fn direction_follows_the_segment() {
        let route = square();
        assert!(route.at(50.0).1.distance(Vec2::X) < 1e-4);
        assert!(route.at(150.0).1.distance(Vec2::Y) < 1e-4);
    }

    #[test]
    fn nearest_only_looks_inside_its_window() {
        let route = square();
        // (0, 1) is beside the start, and also beside the very end of the lap.
        let pos = Vec2::new(0.0, 1.0);
        let early = route.nearest(pos, 0.0, 50.0);
        let late = route.nearest(pos, 350.0, 400.0);
        assert!(early < 5.0, "early window found s = {early}");
        assert!(late > 395.0, "late window found s = {late}");
    }

    #[test]
    fn a_degenerate_polyline_is_no_route() {
        assert!(Route::new(vec![Vec2::ZERO, Vec2::ZERO], false).is_none());
        assert!(Route::new(vec![Vec2::ZERO], true).is_none());
    }

    /// A graph over `lines`, one link per line, joining the given site pair.
    fn graph_of<'a>(links: &[(usize, usize)], lines: &'a [Vec<Vec2>]) -> Graph<'a> {
        let links: Vec<Link> = links
            .iter()
            .zip(lines)
            .map(|(&(a, b), line)| Link {
                a,
                b,
                length: line.windows(2).map(|w| w[0].distance(w[1])).sum(),
            })
            .collect();
        let nodes = links.iter().map(|l| l.a.max(l.b) + 1).max().unwrap();
        let mut adjacent = vec![Vec::new(); nodes];
        for (i, l) in links.iter().enumerate() {
            adjacent[l.a].push(i);
            adjacent[l.b].push(i);
        }
        Graph {
            links,
            adjacent,
            lines: lines.iter().map(|l| l.as_slice()).collect(),
        }
    }

    #[test]
    fn dijkstra_finds_the_short_way_round() {
        // A triangle a-b-c with a long direct a-c link: the lap must not use
        // the link it was asked to go round.
        let lines = [
            vec![Vec2::new(0.0, 0.0), Vec2::new(400.0, 0.0)],
            vec![Vec2::new(400.0, 0.0), Vec2::new(400.0, 400.0)],
            vec![Vec2::new(0.0, 0.0), Vec2::new(400.0, 400.0)],
        ];
        let graph = graph_of(&[(0, 1), (1, 2), (0, 2)], &lines);

        let lap = graph.best_lap().expect("a triangle has a lap");
        assert!((lap.length() - 1365.0).abs() < 1.0);
    }

    #[test]
    fn a_square_lap_does_not_run_alongside_itself() {
        let square = Route::new(
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(300.0, 0.0),
                Vec2::new(300.0, 300.0),
                Vec2::new(0.0, 300.0),
            ],
            true,
        )
        .unwrap();
        assert!(!square.runs_alongside_itself());
    }

    #[test]
    fn a_lap_that_is_a_spur_out_and_back_runs_alongside_itself() {
        // Out along one road and back along another 10 m away: the shape of the
        // lap that a checkpoint on the return leg could be taken from the
        // outbound one.
        let spur = Route::new(
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(1000.0, 0.0),
                Vec2::new(1000.0, 10.0),
                Vec2::new(0.0, 10.0),
            ],
            true,
        )
        .unwrap();
        assert!(spur.runs_alongside_itself());
    }

    #[test]
    fn a_v_shaped_tip_is_a_cusp_and_a_right_angle_is_not() {
        // A long thin wedge: the lap turns almost all the way round at the tip.
        let wedge = Route::new(
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(300.0, 0.0),
                Vec2::new(0.0, 30.0),
            ],
            true,
        )
        .unwrap();
        assert!(wedge.has_cusp());

        let square = square();
        assert!(!square.has_cusp());
    }
    #[test]
    fn a_hairpin_with_wide_legs_is_fine() {
        let hairpin = Route::new(
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(400.0, 0.0),
                Vec2::new(400.0, 120.0),
                Vec2::new(0.0, 120.0),
            ],
            true,
        )
        .unwrap();
        assert!(!hairpin.runs_alongside_itself());
    }

    #[test]
    fn the_planner_prefers_a_clean_lap_to_one_nearer_the_target_length() {
        // Two separate networks. One is a spur lap right on the target length,
        // two parallel roads 10 m apart; the other is a square lap well off it.
        // The square is the one worth racing.
        let lines = [
            vec![Vec2::new(5000.0, 5000.0), Vec2::new(5300.0, 5000.0)],
            vec![Vec2::new(5300.0, 5000.0), Vec2::new(5300.0, 5300.0)],
            vec![Vec2::new(5300.0, 5300.0), Vec2::new(5000.0, 5300.0)],
            vec![Vec2::new(5000.0, 5300.0), Vec2::new(5000.0, 5000.0)],
            vec![Vec2::new(0.0, 0.0), Vec2::new(1000.0, 0.0)],
            vec![Vec2::new(0.0, 10.0), Vec2::new(1000.0, 10.0)],
        ];
        let graph = graph_of(&[(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (4, 5)], &lines);

        let lap = graph.best_lap().expect("the square is a lap");
        assert!(
            (lap.length() - 1200.0).abs() < 1.0,
            "picked a lap of {} m",
            lap.length()
        );
    }

    #[test]
    fn the_planner_still_returns_a_lap_when_every_lap_has_a_defect() {
        // Only the spur: a poor lap, but a lap, and better than none.
        let lines = [
            vec![Vec2::new(0.0, 0.0), Vec2::new(1000.0, 0.0)],
            vec![Vec2::new(0.0, 10.0), Vec2::new(1000.0, 10.0)],
        ];
        let graph = graph_of(&[(0, 1), (0, 1)], &lines);

        let lap = graph.best_lap().expect("a defective lap is still a lap");
        assert!(lap.runs_alongside_itself());
    }
}
