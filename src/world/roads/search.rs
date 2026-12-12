//! The A* solver over the routing grid.

use super::*;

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
pub(super) fn astar(
    cells: &RouteCells,
    profile: &RoadProfile,
    start: (usize, usize),
    goal: (usize, usize),
) -> Option<(Vec<(usize, usize)>, f32)> {
    astar_with(cells, profile, start, goal, &|_, _| 0.0)
}

/// [`astar`] with an extra cost per metre stepped, read at each step's
/// destination (its cell index and world position) - how [`crate::world::circuit`] keeps a lap's later legs off
/// the ground its earlier legs already took. `extra` must be non-negative
/// so the heuristic stays admissible.
pub(crate) fn astar_with(
    cells: &RouteCells,
    profile: &RoadProfile,
    start: (usize, usize),
    goal: (usize, usize),
    extra: &dyn Fn(usize, Vec2) -> f32,
) -> Option<(Vec<(usize, usize)>, f32)> {
    let grid = *cells.grid();
    let n = grid.n();
    let start_i = grid.index(start.0, start.1);
    let goal_i = grid.index(goal.0, goal.1);
    let goal_pos = grid.world(goal.0, goal.1);

    let mut g_score = vec![f32::INFINITY; n * n];
    let mut came_from = vec![usize::MAX; n * n];
    let mut visited = vec![false; n * n];
    let mut heap = BinaryHeap::new();

    g_score[start_i] = 0.0;
    heap.push(QueueEntry {
        priority: heuristic(grid.world(start.0, start.1), goal_pos),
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
        let here = grid.world(ix, iz);
        let g = g_score[index];
        for (dx, dz) in NEIGHBOUR_OFFSETS {
            let (nix, niz) = (ix as i32 + dx, iz as i32 + dz);
            if nix < 0 || niz < 0 || nix >= n as i32 || niz >= n as i32 {
                continue;
            }
            let (nix, niz) = (nix as usize, niz as usize);
            let neighbour_index = grid.index(nix, niz);
            if visited[neighbour_index] {
                continue;
            }
            let there = grid.world(nix, niz);
            let length = here.distance(there);
            let Some(step) = edge_cost(cells, profile, index, neighbour_index, length) else {
                continue;
            };
            let step = step + extra(neighbour_index, there) * length;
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
