//! Network topology: minimum spanning tree plus loop-closing extras.

use super::*;

// ---------------------------------------------------------------------------
// Topology: minimum spanning tree + loop-closing extras
// ---------------------------------------------------------------------------

/// Disjoint-set forest with path compression and union by rank, exactly the
/// textbook structure Kruskal's algorithm needs - nothing about it is
/// specific to roads.
pub(super) struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl UnionFind {
    pub(super) fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            rank: vec![0; n],
        }
    }

    pub(super) fn find(&mut self, x: usize) -> usize {
        if self.parent[x] != x {
            self.parent[x] = self.find(self.parent[x]);
        }
        self.parent[x]
    }

    /// Unions the sets containing `a` and `b`, returning `true` if they were
    /// previously distinct (an edge Kruskal's algorithm should keep) or
    /// `false` if they were already the same set (the edge would only close
    /// a cycle).
    pub(super) fn union(&mut self, a: usize, b: usize) -> bool {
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
pub(super) fn gabriel_edges(sites: &[Site]) -> Vec<(usize, usize)> {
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
pub(super) fn nearest_neighbour_edges(sites: &[Site], k: usize) -> Vec<(usize, usize)> {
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
pub(super) const K_NEAREST: usize = 5;

/// Extra Gabriel edges kept beyond the minimum spanning tree, closing
/// loops so the network circulates rather than radiating from one hub - "a
/// handful," per the issue, rather than every Gabriel edge the MST didn't
/// already use, which would leave the network about as dense as the full
/// Gabriel graph itself.
pub(super) fn max_loop_edges(site_count: usize) -> usize {
    (site_count / 4).max(1)
}
