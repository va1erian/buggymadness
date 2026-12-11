//! Surface nets over a bore's density field, on a grid that follows the
//! tunnel: one vertex per cell the surface crosses, one quad per grid edge
//! it crosses, every face turned to look into the open.

use std::collections::HashMap;

use macroquad::prelude::*;

use crate::world::caves::{Bore, GRID_L, GRID_S, GRID_Y};

/// Lowest the grid reaches under the road, in metres: under the floor's
/// dip beneath the carriageway and the pool's basin.
const DEPTH: f32 = 5.0;
/// Cells along the tunnel per slab: each slab is its own run of vertices,
/// so a long cave never outgrows a mesh's `u16` indices.
const SLAB: usize = 10;

/// The field sampled on the tunnel's grid.
pub(super) struct Samples {
    /// Grid points along, across and up.
    pub(super) n: [usize; 3],
    step: Vec3,
    origin: Vec3,
    values: Vec<f32>,
}

impl Samples {
    pub(super) fn new(bore: &Bore) -> Self {
        let length = bore.length();
        let ns = (length / GRID_S).ceil() as usize + 1;
        let nl = (2.0 * bore.lateral / GRID_L).round() as usize + 1;
        let ny = ((bore.height + DEPTH) / GRID_Y).ceil() as usize + 1;
        let step = Vec3::new(length / (ns - 1) as f32, GRID_L, GRID_Y);
        let origin = Vec3::new(0.0, -bore.lateral, -DEPTH);
        let mut values = Vec::with_capacity(ns * nl * ny);
        for i in 0..ns {
            for j in 0..nl {
                for k in 0..ny {
                    let p = origin + step * Vec3::new(i as f32, j as f32, k as f32);
                    // The grid's own faces are rock, so the surface closes.
                    let edge = j == 0 || j == nl - 1 || k == 0 || k == ny - 1;
                    let d = bore.density(p.x, p.y, p.z);
                    values.push(if edge { d.max(0.5) } else { d });
                }
            }
        }
        Self {
            n: [ns, nl, ny],
            step,
            origin,
            values,
        }
    }

    fn value(&self, i: usize, j: usize, k: usize) -> f32 {
        self.values[(i * self.n[1] + j) * self.n[2] + k]
    }

    /// The point of grid coordinates `g`, in the tunnel's frame.
    fn point(&self, g: Vec3) -> Vec3 {
        self.origin + self.step * g
    }
}

/// One vertex of the net: where it is in the tunnel's frame.
pub(super) type Net = (Vec<Vec3>, Vec<[usize; 4]>);

/// The surface's vertices (in the tunnel's frame) and quads for the slab of
/// cells from `first` along, up to [`SLAB`] of them. Each quad's corners run
/// so that, mapped into the world, `(b - a) x (d - a)` faces out of the
/// rock - see [`orient`].
pub(super) fn slab(samples: &Samples, first: usize) -> Net {
    let [ns, nl, ny] = samples.n;
    let last = (first + SLAB).min(ns - 1);
    let mut vertices: Vec<Vec3> = Vec::new();
    let mut cells: HashMap<(usize, usize, usize), usize> = HashMap::new();
    let mut vertex = |i: usize, j: usize, k: usize, vertices: &mut Vec<Vec3>| -> Option<usize> {
        if let Some(&v) = cells.get(&(i, j, k)) {
            return Some(v);
        }
        let corners: [(usize, usize, usize); 8] =
            std::array::from_fn(|c| (i + (c & 1), j + ((c >> 1) & 1), k + ((c >> 2) & 1)));
        let d: [f32; 8] = corners.map(|(a, b, c)| samples.value(a, b, c));
        let mut sum = Vec3::ZERO;
        let mut count = 0.0;
        for (a, b) in EDGES {
            if (d[a] > 0.0) != (d[b] > 0.0) {
                let t = d[a] / (d[a] - d[b]);
                let ga = corner_offset(a);
                let gb = corner_offset(b);
                sum += ga + (gb - ga) * t;
                count += 1.0;
            }
        }
        if count == 0.0 {
            return None;
        }
        let g = Vec3::new(i as f32, j as f32, k as f32) + sum / count;
        vertices.push(samples.point(g));
        let v = vertices.len() - 1;
        cells.insert((i, j, k), v);
        Some(v)
    };
    let mut quads = Vec::new();
    for i in first..last.min(ns - 1) {
        for j in 0..nl {
            for k in 0..ny {
                let here = samples.value(i, j, k) > 0.0;
                // Along: the edge to (i + 1, j, k), shared by cells round it
                // across and up.
                if j >= 1 && k >= 1 && j < nl - 1 && k < ny - 1 {
                    let there = samples.value(i + 1, j, k) > 0.0;
                    if here != there {
                        let ring = [(i, j - 1, k - 1), (i, j, k - 1), (i, j, k), (i, j - 1, k)];
                        push(&mut quads, &mut vertices, &mut vertex, ring, here);
                    }
                }
                // Across: the edge to (i, j + 1, k).
                if i >= 1 && k >= 1 && j + 1 < nl && k < ny - 1 {
                    let there = samples.value(i, j + 1, k) > 0.0;
                    if here != there {
                        let ring = [(i - 1, j, k - 1), (i - 1, j, k), (i, j, k), (i, j, k - 1)];
                        push(&mut quads, &mut vertices, &mut vertex, ring, here);
                    }
                }
                // Up: the edge to (i, j, k + 1).
                if i >= 1 && j >= 1 && j < nl - 1 && k + 1 < ny {
                    let there = samples.value(i, j, k + 1) > 0.0;
                    if here != there {
                        let ring = [(i - 1, j - 1, k), (i, j - 1, k), (i, j, k), (i - 1, j, k)];
                        push(&mut quads, &mut vertices, &mut vertex, ring, here);
                    }
                }
            }
        }
    }
    (vertices, quads)
}

/// The twelve edges of a cell, as pairs of its corners (bit 0 along, bit 1
/// across, bit 2 up).
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

fn corner_offset(c: usize) -> Vec3 {
    Vec3::new((c & 1) as f32, ((c >> 1) & 1) as f32, ((c >> 2) & 1) as f32)
}

/// Adds the quad joining the four cells round one crossed edge. The ring
/// runs one way round the edge's axis; `solid_first` (rock at the edge's
/// near end) flips it, so the face always looks into the open.
fn push(
    quads: &mut Vec<[usize; 4]>,
    vertices: &mut Vec<Vec3>,
    vertex: &mut impl FnMut(usize, usize, usize, &mut Vec<Vec3>) -> Option<usize>,
    ring: [(usize, usize, usize); 4],
    solid_first: bool,
) {
    let mut q = [0; 4];
    for (slot, (i, j, k)) in q.iter_mut().zip(ring) {
        let Some(v) = vertex(i, j, k, vertices) else {
            return;
        };
        *slot = v;
    }
    if solid_first {
        q.reverse();
    }
    quads.push(q);
}

/// Whether a quad of the net, mapped into the world as `corners`, faces the
/// right way: towards `open`, a direction into the open there.
pub(super) fn orient(corners: [Vec3; 4], open: Vec3) -> bool {
    let normal = (corners[1] - corners[0]).cross(corners[3] - corners[0]);
    normal.dot(open) >= 0.0
}
