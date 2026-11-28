//! Welding, T-junction repair and triangulation of the polygon soup.

use super::*;

impl Soup {
    pub fn add(&mut self, kind: Kind, polygon: Polygon) {
        if polygon.len() >= 3 {
            self.polygons.push((kind, polygon));
        }
    }

    /// Welds, repairs and triangulates.
    ///
    /// # Why the result has no cracks
    ///
    /// 1. Points closer than [`WELD_TOLERANCE`] become one *position*, so the
    ///    sub-`f32`-ulp differences between two independently clipped copies
    ///    of a shared edge cannot leave a gap.
    /// 2. Any position lying on a polygon's edge but not in its vertex list
    ///    (a T-junction: the neighbour subdivided that edge and this polygon
    ///    did not) is inserted into that polygon. Insertion looks at *all*
    ///    positions, road or terrain: the terrain side of a ribbon outline
    ///    gets the ribbon's row vertices this way.
    /// 3. Polygons are triangulated without adding vertices to their
    ///    boundary (a centroid star, or a plain split when nothing was
    ///    inserted), so step 2's work survives.
    ///
    /// `refine_terrain` adds a centroid vertex to every terrain polygon, so
    /// the cut embankment around the road is tessellated finer than the
    /// bare grid.
    pub fn build(self, refine_terrain: bool) -> Built {
        let mut welder = Welder::default();
        let mut polygons: Vec<(Kind, Vec<u32>, bool)> = Vec::with_capacity(self.polygons.len());
        // Positions that belong to a polygon with real area once welded. A
        // sliver that collapses in the weld is decided by float noise - the
        // neighbouring chunk, clipping the same cell from its own origin, may
        // drop it before it ever gets here - so its points must not be
        // inserted into anyone's edges, or the two chunks disagree on the
        // seam and the ground opens a pinhole.
        let mut live: Vec<bool> = Vec::new();
        for (kind, poly) in &self.polygons {
            let mut ids: Vec<u32> = Vec::with_capacity(poly.len());
            for &p in poly {
                let id = welder.id(p);
                if ids.last() != Some(&id) {
                    ids.push(id);
                }
            }
            while ids.len() > 1 && ids.first() == ids.last() {
                ids.pop();
            }
            if ids.len() < 3 {
                continue;
            }
            let welded: Vec<Vec2> = ids.iter().map(|&id| welder.points[id as usize]).collect();
            if crate::clip::double_area(&welded).abs() < MIN_LIVE_DOUBLE_AREA {
                continue;
            }
            live.resize(welder.points.len(), false);
            for &id in &ids {
                live[id as usize] = true;
            }
            if *kind != Kind::Ghost {
                polygons.push((*kind, ids, false));
            }
        }
        live.resize(welder.points.len(), false);

        // T-junction repair against every live position.
        let edge_index = EdgeIndex::new(&welder.points, &live);
        for (_, ids, inserted) in &mut polygons {
            let mut repaired = Vec::with_capacity(ids.len() + 2);
            for i in 0..ids.len() {
                let (a, b) = (ids[i], ids[(i + 1) % ids.len()]);
                repaired.push(a);
                let before = repaired.len();
                edge_index.insert_between(&welder.points, a, b, ids, &mut repaired);
                *inserted |= repaired.len() > before;
            }
            *ids = repaired;
        }

        let mut vertices: Vec<BuiltVertex> = Vec::new();
        let mut vertex_of: HashMap<(u32, Kind), u32> = HashMap::new();
        let mut vertex_for =
            |vertices: &mut Vec<BuiltVertex>, welder: &Welder, pos_id: u32, kind: Kind| -> u32 {
                *vertex_of.entry((pos_id, kind)).or_insert_with(|| {
                    vertices.push(BuiltVertex {
                        pos: welder.points[pos_id as usize],
                        kind,
                        pos_id,
                    });
                    vertices.len() as u32 - 1
                })
            };

        let mut triangles: Vec<[u32; 3]> = Vec::new();
        let mut push_triangle = |vertices: &[BuiltVertex], tri: [u32; 3]| {
            let [a, b, c] = tri.map(|i| vertices[i as usize].pos);
            let area = (b - a).perp_dot(c - a);
            if area.abs() < MIN_TRIANGLE_DOUBLE_AREA {
                return;
            }
            triangles.push(if area > 0.0 {
                tri
            } else {
                [tri[0], tri[2], tri[1]]
            });
        };

        // Centroid-star pieces get an extra, unwelded vertex; `pos_id`s past
        // the welder's own are unique per centroid.
        let mut next_pos_id = welder.points.len() as u32;
        for (kind, ids, inserted) in &polygons {
            let corner: Vec<u32> = ids
                .iter()
                .map(|&id| vertex_for(&mut vertices, &welder, id, *kind))
                .collect();
            let star = (refine_terrain && *kind == Kind::Terrain) || (*inserted && ids.len() > 3);
            if star {
                let centroid = ids
                    .iter()
                    .map(|&id| welder.points[id as usize])
                    .sum::<Vec2>()
                    / ids.len() as f32;
                vertices.push(BuiltVertex {
                    pos: centroid,
                    kind: *kind,
                    pos_id: next_pos_id,
                });
                next_pos_id += 1;
                let centre = vertices.len() as u32 - 1;
                for i in 0..corner.len() {
                    push_triangle(
                        &vertices,
                        [corner[i], corner[(i + 1) % corner.len()], centre],
                    );
                }
            } else if corner.len() == 3 {
                push_triangle(&vertices, [corner[0], corner[1], corner[2]]);
            } else if corner.len() == 4 {
                // A plain quad: split along the shorter diagonal.
                let p = |i: usize| vertices[corner[i] as usize].pos;
                if p(0).distance_squared(p(2)) <= p(1).distance_squared(p(3)) {
                    push_triangle(&vertices, [corner[0], corner[1], corner[2]]);
                    push_triangle(&vertices, [corner[0], corner[2], corner[3]]);
                } else {
                    push_triangle(&vertices, [corner[0], corner[1], corner[3]]);
                    push_triangle(&vertices, [corner[1], corner[2], corner[3]]);
                }
            } else {
                // Unreachable for convex input without insertions, but a
                // fan is still valid for convex polygons.
                for i in 1..corner.len() - 1 {
                    push_triangle(&vertices, [corner[0], corner[i], corner[i + 1]]);
                }
            }
        }
        Built {
            vertices,
            triangles,
        }
    }
}

/// Merges points within [`WELD_TOLERANCE`] into shared position ids.
#[derive(Default)]
struct Welder {
    points: Vec<Vec2>,
    buckets: HashMap<(i32, i32), Vec<u32>>,
}

impl Welder {
    fn bucket(p: Vec2) -> (i32, i32) {
        (
            (p.x / WELD_BUCKET).floor() as i32,
            (p.y / WELD_BUCKET).floor() as i32,
        )
    }

    fn id(&mut self, p: Vec2) -> u32 {
        let (bx, by) = Self::bucket(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(ids) = self.buckets.get(&(bx + dx, by + dy)) {
                    for &id in ids {
                        if self.points[id as usize].distance(p) <= WELD_TOLERANCE {
                            return id;
                        }
                    }
                }
            }
        }
        let id = self.points.len() as u32;
        self.points.push(p);
        self.buckets.entry((bx, by)).or_default().push(id);
        id
    }
}

/// Coarse spatial index over welded positions, for "which positions lie on
/// this edge".
struct EdgeIndex {
    buckets: HashMap<(i32, i32), Vec<u32>>,
}

impl EdgeIndex {
    fn cell(v: f32) -> i32 {
        (v / EDGE_BUCKET).floor() as i32
    }

    fn new(points: &[Vec2], live: &[bool]) -> Self {
        let mut buckets: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (id, p) in points.iter().enumerate() {
            if !live[id] {
                continue;
            }
            buckets
                .entry((Self::cell(p.x), Self::cell(p.y)))
                .or_default()
                .push(id as u32);
        }
        Self { buckets }
    }

    /// Appends, in order along `a -> b`, every position strictly inside the
    /// edge (within tolerance of the segment, clear of both ends).
    fn insert_between(&self, points: &[Vec2], a: u32, b: u32, own: &[u32], out: &mut Vec<u32>) {
        let (pa, pb) = (points[a as usize], points[b as usize]);
        let edge = pb - pa;
        let len2 = edge.length_squared();
        if len2 < 1e-12 {
            return;
        }
        let len = len2.sqrt();
        let lo = pa.min(pb) - Vec2::splat(WELD_TOLERANCE);
        let hi = pa.max(pb) + Vec2::splat(WELD_TOLERANCE);
        let mut found: Vec<(f32, u32)> = Vec::new();
        for cx in Self::cell(lo.x)..=Self::cell(hi.x) {
            for cy in Self::cell(lo.y)..=Self::cell(hi.y) {
                let Some(ids) = self.buckets.get(&(cx, cy)) else {
                    continue;
                };
                for &id in ids {
                    if own.contains(&id) {
                        continue;
                    }
                    let offset = points[id as usize] - pa;
                    let t = offset.dot(edge) / len2;
                    let across = offset.perp_dot(edge).abs() / len;
                    if across <= WELD_TOLERANCE
                        && t * len > WELD_TOLERANCE
                        && (1.0 - t) * len > WELD_TOLERANCE
                    {
                        found.push((t, id));
                    }
                }
            }
        }
        found.sort_by(|x, y| x.0.total_cmp(&y.0));
        out.extend(found.into_iter().map(|(_, id)| id));
    }
}
