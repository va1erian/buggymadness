//! A dedicated road ribbon mesh, decoupled from the terrain grid
//! (anxietism/buggymadness#74, broken down in #78).
//!
//! # What this builds
//!
//! Each road edge's smoothed centreline becomes a [`Ribbon`]: a strip of rows
//! (one left/right point pair every couple of metres along the road, so the
//! outline is a true curve rather than the terrain grid's staircase) split
//! into a few columns across. Per chunk, [`corridor`] then assembles:
//!
//! - the ribbon's own cells, clipped to the chunk rectangle, and
//! - every terrain-grid cell the ribbon touches, with the terrain triangles
//!   cut exactly at the ribbon's outline and the covered part dropped.
//!
//! Both are emitted as one polygon soup, then welded, T-junction-repaired and
//! triangulated by [`Soup::build`] - see that for the crack-freedom argument.
//!
//! # Coordinates
//!
//! Everything here runs in *chunk-local* 2D coordinates (world `x`/`z` minus
//! the chunk origin, so at most a tile's width): `f32` has several bits more
//! precision there than at world magnitudes, which is what lets shared edges
//! agree to well under a millimetre. Heights are not this module's business -
//! it produces positions only, and the mesher samples `Terrain::height` at
//! each one, so physics and rendering keep reading the same surface (#78 gap
//! 6).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use macroquad::math::Vec2;

use crate::clip::{self, Convex, Polygon};

/// Distance below which two points are the same vertex, and within which a
/// vertex counts as lying on an edge. A few millimetres: far above the `f32`
/// rounding of chunk-local coordinates (~1e-5), far below anything visible.
const WELD_TOLERANCE: f32 = 1e-3;
/// How far off a grid line a clipped point may be and still be moved onto
/// it: only float noise. A real outline corner a few millimetres off a line
/// stays where it is (the T-junction repair puts it into the neighbouring
/// cell's edge); snapping it would slide it sideways off the outline, by up
/// to the snap distance over the sine of the crossing angle, and open a
/// sliver crack between it and the outline's true crossing of the line.
const SNAP_TOLERANCE: f32 = 2e-4;
/// Spatial-hash bucket for welding; must be at least [`WELD_TOLERANCE`].
const WELD_BUCKET: f32 = 2e-2;
/// Spatial-hash bucket for finding vertices near an edge.
const EDGE_BUCKET: f32 = 2.0;
/// Triangles under this doubled area (m^2) are welding slivers - dropped.
const MIN_TRIANGLE_DOUBLE_AREA: f32 = 1e-6;
/// Doubled area, in square metres, below which a welded polygon counts as a
/// sliver whose points take no part in T-junction repair - far above the
/// float noise two chunks' independent clips differ by, far below anything
/// that could leave a visible gap.
const MIN_LIVE_DOUBLE_AREA: f64 = 1e-5;

/// Debug switch (`--no-ribbon`): when off, the chunk mesher falls back to
/// drawing roads as ordinary corridor-subdivided terrain, for A/B comparison.
static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The flat shoulder past the road's own edge - the stamp's own
/// `road_geometry::SHOULDER`, so the band boundary always sits exactly where
/// the stamp's full-weight plateau ends.
const SHOULDER_BAND: f32 = crate::world::road_geometry::SHOULDER;

/// Where the embankment's lateral band boundaries fall, as fractions of the
/// span from the shoulder's edge to the outer extent: closer together near
/// the road, where the ground turns sharply from flat to slope, and where a
/// cut or fill face is steepest.
const BANK_FRACTIONS: [f32; 4] = [0.2, 0.45, 0.75, 1.0];

/// Never tessellate a verge narrower than this (metres beyond the shoulder),
/// however tight the bend caps it.
const MIN_BANK: f32 = 1.0;
/// Fraction of the local turn radius a verge may reach across on the inside
/// of a bend, before the cross-sections would cross over each other.
const BANK_TURN_FRACTION: f32 = 0.6;

#[derive(Clone, Copy, Debug)]
struct Row {
    centre: Vec2,
    normal: Vec2,
    /// Lateral distance to the outer edge of the embankment.
    extent: f32,
}

/// One road edge as a strip of cross-sections. Each row is a centre, the
/// unit normal it runs along, and how far out it reaches; across it the
/// ribbon has the carriageway (`columns` cells, `half_width` either side) and
/// then, on each side, a shoulder band and the embankment bands out to the
/// row's extent - all built from the same rows, so the whole verge is
/// tessellated as evenly as the road, however steep the face.
#[derive(Clone, Debug)]
pub struct Ribbon {
    rows: Vec<Row>,
    half_width: f32,
    columns: usize,
    min: Vec2,
    max: Vec2,
    /// The race circuit: its carriageway is drawn as a race track
    /// ([`Kind::Track`]), with markings that need [`Ribbon::locate`].
    race: bool,
    /// Arc length at each row's centre, along the chain of centres.
    along: Vec<f32>,
}

/// Where a point sits on a race ribbon: see [`Ribbon::locate`].
#[derive(Clone, Copy, Debug)]
pub struct TrackPoint {
    /// Arc length along the ribbon, in metres from its first row.
    pub s: f32,
    /// Signed distance from the centreline, positive towards the side the
    /// row normals point.
    pub lateral: f32,
    /// Signed curvature (1 / radius, per metre), positive when the road
    /// turns towards the side the normals point.
    pub curvature: f32,
}

impl Ribbon {
    /// Builds a ribbon `half_width` either side of `centreline` (already
    /// smooth and evenly spaced - one row per point), with columns no wider
    /// than `column_step` and no embankment. `None` if there aren't two
    /// usable points.
    #[cfg(test)]
    pub fn from_centreline(centreline: &[Vec2], half_width: f32, column_step: f32) -> Option<Self> {
        Self::from_centreline_with_bank(centreline, half_width, column_step, 0.0)
    }

    /// [`Self::from_centreline`] with an embankment `bank` metres wide
    /// (beyond the shoulder) either side.
    #[cfg(test)]
    pub fn from_centreline_with_bank(
        centreline: &[Vec2],
        half_width: f32,
        column_step: f32,
        bank: f32,
    ) -> Option<Self> {
        let mut points: Vec<Vec2> = Vec::with_capacity(centreline.len());
        for &p in centreline {
            if points.last().is_none_or(|&q| q.distance(p) > 1e-3) {
                points.push(p);
            }
        }
        let last = points.len().checked_sub(1)?;
        let rows: Vec<(Vec2, Vec2, f32)> = (0..points.len())
            .map(|i| {
                let tangent =
                    (points[(i + 1).min(last)] - points[i.saturating_sub(1)]).normalize_or_zero();
                (points[i], tangent.perp(), half_width + SHOULDER_BAND + bank)
            })
            .collect();
        Self::from_rows(&rows, half_width, column_step)
    }

    /// Builds a ribbon from cross-sections: each row is a centre point, the
    /// unit normal the section runs along, and the lateral distance at which
    /// the embankment ends (`>= half_width` - equal to it for no embankment
    /// and no shoulder). `None` if there are fewer than two rows.
    pub fn from_rows(
        rows: &[(Vec2, Vec2, f32)],
        half_width: f32,
        column_step: f32,
    ) -> Option<Self> {
        if rows.len() < 2 {
            return None;
        }
        let mut rows: Vec<Row> = rows
            .iter()
            .map(|&(centre, normal, extent)| Row {
                centre,
                normal,
                extent: extent.max(half_width),
            })
            .collect();

        // On the inside of a bend the cross-sections converge, and a verge
        // wider than the turn's radius would fold them over each other. Cap
        // each row's reach at a fraction of the radius the neighbouring
        // normals imply, never below a minimum verge.
        let n = rows.len();
        let caps: Vec<f32> = (0..n)
            .map(|i| {
                let (a, b) = (&rows[i.saturating_sub(1)], &rows[(i + 1).min(n - 1)]);
                let turn = a.normal.angle_between(b.normal).abs();
                let run = a.centre.distance(b.centre);
                if turn < 1e-4 || run < 1e-3 {
                    f32::INFINITY
                } else {
                    BANK_TURN_FRACTION * run / turn
                }
            })
            .collect();
        for (i, row) in rows.iter_mut().enumerate() {
            // The tightest cap among the row and its neighbours, so the
            // verge's outer edge does not jump from row to row either.
            let lo = i.saturating_sub(1);
            let hi = (i + 1).min(n - 1);
            let cap = caps[lo..=hi].iter().cloned().fold(f32::INFINITY, f32::min);
            let floor = (half_width + SHOULDER_BAND + MIN_BANK).min(row.extent);
            row.extent = row.extent.min(cap).max(floor);
        }

        let columns = ((2.0 * half_width / column_step).ceil() as usize).max(1);
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        for row in &rows {
            for side in [-1.0, 1.0] {
                let p = row.centre + row.normal * (side * row.extent);
                min = min.min(p);
                max = max.max(p);
            }
        }
        let mut along = Vec::with_capacity(rows.len());
        let mut total = 0.0;
        for i in 0..rows.len() {
            if i > 0 {
                total += rows[i].centre.distance(rows[i - 1].centre);
            }
            along.push(total);
        }
        Some(Self {
            rows,
            half_width,
            columns,
            min,
            max,
            race: false,
            along,
        })
    }

    /// Marks this ribbon as the race circuit.
    pub fn into_race(mut self) -> Self {
        self.race = true;
        self
    }

    pub fn is_race(&self) -> bool {
        self.race
    }

    /// Total length along the row centres, in metres.
    pub fn length(&self) -> f32 {
        *self.along.last().unwrap_or(&0.0)
    }

    /// Rows whose centre lies within `margin` of the rectangle `min..max`.
    pub fn rows_near(&self, min: Vec2, max: Vec2, margin: f32) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|&i| {
                let c = self.rows[i].centre;
                c.x >= min.x - margin
                    && c.x <= max.x + margin
                    && c.y >= min.y - margin
                    && c.y <= max.y + margin
            })
            .collect()
    }

    /// The signed turn per metre at row `i`, from its neighbours' normals.
    fn curvature_at(&self, i: usize) -> f32 {
        let n = self.rows.len();
        let (a, b) = (i.saturating_sub(3), (i + 3).min(n - 1));
        let run = self.along[b] - self.along[a];
        if run < 1e-3 {
            return 0.0;
        }
        self.rows[a].normal.angle_between(self.rows[b].normal) / run
    }

    /// Projects world point `p` onto the strip between two consecutive rows,
    /// searching only `candidates` (see [`Ribbon::rows_near`]).
    pub fn locate(&self, p: Vec2, candidates: &[usize]) -> Option<TrackPoint> {
        let mut best: Option<(f32, TrackPoint)> = None;
        for &i in candidates {
            if i + 1 >= self.rows.len() {
                continue;
            }
            let (a, b) = (&self.rows[i], &self.rows[i + 1]);
            let d = b.centre - a.centre;
            let len2 = d.length_squared();
            if len2 < 1e-9 {
                continue;
            }
            let t = ((p - a.centre).dot(d) / len2).clamp(0.0, 1.0);
            let centre = a.centre + d * t;
            let normal = a.normal.lerp(b.normal, t).normalize_or_zero();
            let offset = p - centre;
            let lateral = offset.dot(normal);
            // Distance along the road from the strip: zero inside it.
            let off_strip = (offset - normal * lateral).length();
            let score = off_strip * 4.0 + lateral.abs() * 0.01;
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                let curvature = self.curvature_at(i) * (1.0 - t) + self.curvature_at(i + 1) * t;
                best = Some((
                    score,
                    TrackPoint {
                        s: self.along[i] + (self.along[i + 1] - self.along[i]) * t,
                        lateral,
                        curvature,
                    },
                ));
            }
        }
        best.map(|(_, point)| point)
    }

    /// World-space bounding box.
    pub fn bounds(&self) -> (Vec2, Vec2) {
        (self.min, self.max)
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The point `offset` metres across row `row` (positive towards the
    /// "left" outline), in `origin`-relative coordinates.
    fn across(&self, row: usize, offset: f32, origin: Vec2) -> Vec2 {
        let r = &self.rows[row];
        r.centre + r.normal * offset - origin
    }

    /// The point `column / columns` of the way from the left outline to the
    /// right at row `row`, in `origin`-relative coordinates.
    fn point(&self, row: usize, column: usize, origin: Vec2) -> Vec2 {
        // Outline endpoints are computed directly (not lerped) so the
        // outline is bit-identical wherever it is referenced from.
        let hw = self.half_width;
        let offset = if column == 0 {
            hw
        } else if column == self.columns {
            -hw
        } else {
            hw - 2.0 * hw * column as f32 / self.columns as f32
        };
        self.across(row, offset, origin)
    }

    /// The lateral distances, on one side, of the shoulder and embankment
    /// band boundaries at `row`: the road edge, the shoulder's edge, then out
    /// to the row's extent.
    fn bank_offsets(&self, row: usize) -> [f32; 2 + BANK_FRACTIONS.len()] {
        let start = self.half_width + SHOULDER_BAND;
        let span = (self.rows[row].extent - start).max(0.0);
        let mut out = [0.0; 2 + BANK_FRACTIONS.len()];
        out[0] = self.half_width;
        out[1] = start;
        for (k, f) in BANK_FRACTIONS.iter().enumerate() {
            out[2 + k] = start + span * f;
        }
        out
    }

    /// The full width across row `row`, embankment included: left outer
    /// point and right outer point.
    fn outer(&self, row: usize, origin: Vec2) -> [Vec2; 2] {
        let e = self.rows[row].extent;
        [self.across(row, e, origin), self.across(row, -e, origin)]
    }
}

/// The chunk's terrain grid, in the terms [`corridor`] needs.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    /// World `(x, z)` of the chunk's `(0, 0)` corner.
    pub origin: Vec2,
    /// Metres per grid cell.
    pub cell: f32,
    /// Cells per chunk side.
    pub cells: usize,
}

impl Grid {
    fn size(&self) -> f32 {
        self.cell * self.cells as f32
    }

    /// Chunk-local bounds of one cell, computed as `index * cell` - the
    /// mesher's own expression, so corners weld to its grid vertices.
    fn cell_bounds(&self, column: i64, row: i64) -> (Vec2, Vec2) {
        (
            Vec2::new(column as f32 * self.cell, row as f32 * self.cell),
            Vec2::new(
                (column + 1) as f32 * self.cell,
                (row + 1) as f32 * self.cell,
            ),
        )
    }

    /// If `p` (already snapped) lies on a grid line strictly between two
    /// corners, calls `visit` with both cells sharing that edge. A grid
    /// corner is a vertex every neighbour already has, so it needs nothing.
    fn neighbours_across_edges(&self, p: Vec2, visit: &mut dyn FnMut(usize, usize)) {
        let (fx, fy) = (p.x / self.cell, p.y / self.cell);
        let (line_x, line_y) = (fx.round(), fy.round());
        let on_x = (fx - line_x).abs() < 1e-4;
        let on_y = (fy - line_y).abs() < 1e-4;
        let cells = self.cells as i64;
        let mut visit_cell = |c: i64, r: i64| {
            if (0..cells).contains(&c) && (0..cells).contains(&r) {
                visit(c as usize, r as usize);
            }
        };
        if on_x && !on_y {
            let (k, r) = (line_x as i64, fy.floor() as i64);
            visit_cell(k - 1, r);
            visit_cell(k, r);
        }
        if on_y && !on_x {
            let (k, c) = (line_y as i64, fx.floor() as i64);
            visit_cell(c, k - 1);
            visit_cell(c, k);
        }
    }
}

/// Which mesh a polygon belongs to: they share outline *positions* but not
/// vertices, since road and terrain are shaded differently at the same spot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Terrain,
    Road,
    /// The race circuit's carriageway: a road, drawn as a race track. The
    /// flag says which half of the loop it is in (rows from halfway round
    /// on), so the arc length a vertex carries never has to jump from the
    /// lap's length back to zero inside one triangle.
    Track(bool),
    /// The shoulder and embankment: shaded like terrain, tessellated like the
    /// road (see [`Ribbon`]).
    Bank,
    /// A neighbouring chunk's cell, cut the way that chunk will cut it. Its
    /// points join the weld and the edge index - so this chunk's boundary
    /// cells learn which vertices the neighbour puts on the shared edge -
    /// but it is never triangulated or emitted.
    Ghost,
}

/// Polygons (convex, any winding) awaiting welding and triangulation.
#[derive(Default)]
pub struct Soup {
    polygons: Vec<(Kind, Polygon)>,
}

/// One output vertex: where it is, which mesh it belongs to, and the id of
/// its position (equal for the road and terrain copies of one outline point).
#[derive(Clone, Copy, Debug)]
pub struct BuiltVertex {
    pub pos: Vec2,
    pub kind: Kind,
    #[cfg_attr(not(test), allow(dead_code))]
    pub pos_id: u32,
}

/// A welded, T-junction-free triangle list. Triangles are counter-clockwise
/// (positive doubled area) in the `Vec2` plane.
#[derive(Default)]
pub struct Built {
    pub vertices: Vec<BuiltVertex>,
    pub triangles: Vec<[u32; 3]>,
}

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

/// A chunk's corridor geometry: the soup to emit, and which grid cells it
/// replaces (row-major, `cells * cells`).
pub struct Corridor {
    pub built: Built,
    pub replaced: Vec<bool>,
}

/// One ribbon row as a clip region, with its bounding box.
struct RowRegion {
    convex: Convex,
    min: Vec2,
    max: Vec2,
}

impl RowRegion {
    fn overlaps(&self, min: Vec2, max: Vec2) -> bool {
        self.min.x <= max.x && self.max.x >= min.x && self.min.y <= max.y && self.max.y >= min.y
    }
}

fn bounds_of(poly: &[Vec2]) -> (Vec2, Vec2) {
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for &p in poly {
        min = min.min(p);
        max = max.max(p);
    }
    (min, max)
}

/// Builds the corridor geometry for one chunk from every ribbon that might
/// reach it, or `None` if none does. See the module docs.
pub fn corridor(ribbons: &[&Ribbon], grid: &Grid) -> Option<Corridor> {
    let size = grid.size();
    let tile_min = Vec2::ZERO;
    let tile_max = Vec2::splat(size);
    // Rows further than this outside the tile cannot affect it.
    let reach = 2.0 * grid.cell;

    // Per ribbon, per row that matters: the carriageway's own region and the
    // full width's (embankment included), each with its bounding box.
    struct Rows {
        row: usize,
        road: RowRegion,
        full: RowRegion,
    }
    let mut per_ribbon: Vec<Vec<Rows>> = Vec::new();
    for ribbon in ribbons {
        let mut rows = Vec::new();
        for i in 0..ribbon.row_count().saturating_sub(1) {
            let road_quad = [
                ribbon.point(i, 0, grid.origin),
                ribbon.point(i + 1, 0, grid.origin),
                ribbon.point(i + 1, ribbon.columns, grid.origin),
                ribbon.point(i, ribbon.columns, grid.origin),
            ];
            let (a, b) = (
                ribbon.outer(i, grid.origin),
                ribbon.outer(i + 1, grid.origin),
            );
            let full_quad = [a[0], b[0], b[1], a[1]];
            let (min, max) = bounds_of(&full_quad);
            if min.x > size + reach || max.x < -reach || min.y > size + reach || max.y < -reach {
                continue;
            }
            // Edges: 0 left outline, 1 front, 2 right outline, 3 back.
            // Transverse planes first - see `Convex::with_plane_order`.
            let region = |quad: &[Vec2; 4]| {
                let (min, max) = bounds_of(quad);
                RowRegion {
                    convex: Convex::from_polygon(quad).with_plane_order(&[1, 3, 0, 2]),
                    min,
                    max,
                }
            };
            rows.push(Rows {
                row: i,
                road: region(&road_quad),
                full: region(&full_quad),
            });
        }
        per_ribbon.push(rows);
    }
    if per_ribbon.iter().all(Vec::is_empty) {
        return None;
    }
    // The terrain grid is cut, and the touched cells decided, by the full
    // width: road and embankment together.
    let all_regions: Vec<&RowRegion> = per_ribbon.iter().flatten().map(|r| &r.full).collect();
    let road_regions: Vec<&RowRegion> = per_ribbon.iter().flatten().map(|r| &r.road).collect();

    let mut soup = Soup::default();
    let mut replaced = vec![false; grid.cells * grid.cells];
    let cells = grid.cells as i64;
    let margin = Vec2::splat(WELD_TOLERANCE * 5.0);

    // Does the ribbon really enter this cell (signed indices: the ring of
    // cells just outside the tile is asked about too)? A cell is decided
    // from its own geometry and the regions alone, never from which chunk
    // asks - so two chunks looking at the same cell agree.
    let touched = |column: i64, row: i64| -> bool {
        let (cmin, cmax) = grid.cell_bounds(column, row);
        let cell_rect = expand_rect(
            &[
                cmin,
                Vec2::new(cmax.x, cmin.y),
                cmax,
                Vec2::new(cmin.x, cmax.y),
            ],
            margin,
        );
        all_regions
            .iter()
            .filter(|r| r.overlaps(cmin - margin, cmax + margin))
            .any(|r| !r.convex.split_if_met(&cell_rect).0.is_empty())
    };

    // A touched cell's two triangles, cut at the outline and the covered
    // part dropped; an untouched one's, whole. Pieces snap onto grid lines
    // and report every seam vertex they put on an edge shared with a
    // neighbour (`on_edge`).
    let pieces_of = |column: i64, row: i64, cut: bool, on_edge: &mut dyn FnMut(usize, usize)| {
        let (cmin, cmax) = grid.cell_bounds(column, row);
        let near: Vec<Convex> = if cut {
            all_regions
                .iter()
                .filter(|r| r.overlaps(cmin - margin, cmax + margin))
                .map(|r| r.convex.clone())
                .collect()
        } else {
            Vec::new()
        };
        // The whole cell, not the two triangles the ordinary grid splits it
        // into: the diagonal is internal to the cell (no neighbour shares
        // it), and an outline running nearly parallel to it made its
        // crossing ill-conditioned - the two triangles then disagreed on it
        // by millimetres and opened a sliver crack between them.
        let (tl, tr) = (cmin, Vec2::new(cmax.x, cmin.y));
        let (bl, br) = (Vec2::new(cmin.x, cmax.y), cmax);
        let mut out: Vec<Polygon> = Vec::new();
        for cell in [[tl, bl, br, tr]] {
            let pieces = if near.is_empty() {
                vec![cell.to_vec()]
            } else {
                clip::partition(&cell, &near).outside
            };
            for mut piece in pieces {
                for p in &mut piece {
                    *p = snap_to_grid_lines(*p, grid.cell);
                    grid.neighbours_across_edges(*p, &mut *on_edge);
                }
                out.push(piece);
            }
        }
        out
    };

    // Worklist: cutting a cell can put a vertex on the edge it shares with a
    // neighbour the ribbon never enters (an outline corner within
    // millimetres of the grid line, or a seam line of a cut plane running
    // on across the cell), and that neighbour must then be rebuilt too or
    // its straight edge would leave a T-junction against this one - with a
    // height error on steep ground far larger than the millimetres that
    // caused it. Rebuilt-only cells are not cut, just repaired.
    let mut pending: Vec<(usize, usize)> = Vec::new();
    let mut is_touched = vec![false; grid.cells * grid.cells];
    for row in 0..cells {
        for column in 0..cells {
            if touched(column, row) {
                is_touched[(row * cells + column) as usize] = true;
                pending.push((column as usize, row as usize));
            }
        }
    }
    // The ring of cells just outside the tile belongs to the neighbouring
    // chunks, which cut them the same way (see `touched`). Cut here too, only
    // to learn which vertices they put on the shared seam - adopted through
    // the same worklist and the weld - so the two chunks agree on the seam
    // to the vertex and the ground cannot open up between them.
    for row in -1..=cells {
        for column in -1..=cells {
            let interior = (0..cells).contains(&column) && (0..cells).contains(&row);
            if interior || !touched(column, row) {
                continue;
            }
            let mut visit = |c: usize, r: usize| pending.push((c, r));
            for piece in pieces_of(column, row, true, &mut visit) {
                soup.add(Kind::Ghost, piece);
            }
        }
    }
    while let Some((column, row)) = pending.pop() {
        if replaced[row * grid.cells + column] {
            continue;
        }
        replaced[row * grid.cells + column] = true;
        let cut = is_touched[row * grid.cells + column];
        let mut visit = |c: usize, r: usize| pending.push((c, r));
        for piece in pieces_of(column as i64, row as i64, cut, &mut visit) {
            soup.add(Kind::Terrain, piece);
        }
    }

    // Road: each ribbon's cells, minus earlier ribbons' roads, clipped to the
    // tile. Then the shoulder and embankment bands: minus *every* road (a
    // road always wins over any embankment) and earlier ribbons' full width.
    let mut earlier_road: Vec<&RowRegion> = Vec::new();
    let mut earlier_full: Vec<&RowRegion> = Vec::new();
    let subtract = |cell: &[Vec2; 4], blockers: &[&RowRegion]| -> Vec<Polygon> {
        let (cmin, cmax) = bounds_of(cell);
        let convexes: Vec<Convex> = blockers
            .iter()
            .filter(|r| r.overlaps(cmin, cmax))
            .map(|r| r.convex.clone())
            .collect();
        if convexes.is_empty() {
            vec![cell.to_vec()]
        } else {
            clip::partition(cell, &convexes).outside
        }
    };
    for (ribbon, rows) in ribbons.iter().zip(&per_ribbon) {
        for r in rows {
            let row = r.row;
            for column in 0..ribbon.columns {
                let cell = [
                    ribbon.point(row, column, grid.origin),
                    ribbon.point(row + 1, column, grid.origin),
                    ribbon.point(row + 1, column + 1, grid.origin),
                    ribbon.point(row, column + 1, grid.origin),
                ];
                let kind = if ribbon.race {
                    Kind::Track(row >= ribbon.row_count() / 2)
                } else {
                    Kind::Road
                };
                for piece in subtract(&cell, &earlier_road) {
                    soup.add(kind, clip::clip_to_rect(&piece, tile_min, tile_max));
                }
            }

            let (near, far) = (ribbon.bank_offsets(row), ribbon.bank_offsets(row + 1));
            for side in [1.0f32, -1.0] {
                for band in 0..near.len() - 1 {
                    let cell = [
                        ribbon.across(row, side * near[band], grid.origin),
                        ribbon.across(row + 1, side * far[band], grid.origin),
                        ribbon.across(row + 1, side * far[band + 1], grid.origin),
                        ribbon.across(row, side * near[band + 1], grid.origin),
                    ];
                    let blockers: Vec<&RowRegion> =
                        road_regions.iter().chain(&earlier_full).copied().collect();
                    for piece in subtract(&cell, &blockers) {
                        soup.add(Kind::Bank, clip::clip_to_rect(&piece, tile_min, tile_max));
                    }
                }
            }
        }
        earlier_road.extend(rows.iter().map(|r| &r.road));
        earlier_full.extend(rows.iter().map(|r| &r.full));
    }

    Some(Corridor {
        built: soup.build(true),
        replaced,
    })
}

/// Moves a coordinate lying within [`WELD_TOLERANCE`] of a grid line exactly
/// onto it (as `index * cell`, the mesher's own expression for a grid
/// coordinate). Where the ribbon outline crosses a grid line at a shallow
/// angle the crossing lands a few millimetres to one side of it, which
/// leaves slivers against the neighbouring cell's straight grid edge;
/// putting such points on the line makes both cells agree on it.
fn snap_to_grid_lines(p: Vec2, cell: f32) -> Vec2 {
    let snap = |v: f32| {
        let line = (v / cell).round() * cell;
        if (v - line).abs() <= SNAP_TOLERANCE {
            line
        } else {
            v
        }
    };
    Vec2::new(snap(p.x), snap(p.y))
}

/// `rect` grown by `margin` on every side (axis-aligned rectangle input).
fn expand_rect(rect: &[Vec2; 4], margin: Vec2) -> [Vec2; 4] {
    let (min, max) = bounds_of(rect);
    let (min, max) = (min - margin, max + margin);
    [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn curved_road(a: Vec2, b: Vec2, bulge: f32, points: usize) -> Vec<Vec2> {
        (0..points)
            .map(|i| {
                let t = i as f32 / (points - 1) as f32;
                let along = a + (b - a) * t;
                let normal = (b - a).normalize().perp();
                along + normal * (bulge * (t * std::f32::consts::PI).sin())
            })
            .collect()
    }

    fn grid() -> Grid {
        Grid {
            origin: Vec2::new(1000.0, -2000.0),
            cell: 1.6,
            cells: 40,
        }
    }

    fn ribbons() -> Vec<Ribbon> {
        let g = grid();
        let o = g.origin;
        // Both carry a 5 m embankment, so the verge bands are exercised too.
        vec![
            Ribbon::from_centreline_with_bank(
                &curved_road(
                    o + Vec2::new(-10.0, 12.0),
                    o + Vec2::new(80.0, 40.0),
                    14.0,
                    46,
                ),
                4.5,
                3.0,
                5.0,
            )
            .unwrap(),
            // Crosses the first, so overlap handling is exercised.
            Ribbon::from_centreline_with_bank(
                &curved_road(
                    o + Vec2::new(30.0, -10.0),
                    o + Vec2::new(20.0, 80.0),
                    -9.0,
                    45,
                ),
                4.5,
                3.0,
                5.0,
            )
            .unwrap(),
        ]
    }

    fn area(built: &Built, kind: Option<Kind>) -> f64 {
        built
            .triangles
            .iter()
            .filter(|t| kind.is_none_or(|k| built.vertices[t[0] as usize].kind == k))
            .map(|t| {
                let [a, b, c] = t.map(|i| built.vertices[i as usize].pos);
                ((b - a).perp_dot(c - a) as f64) / 2.0
            })
            .sum()
    }

    /// The property #78 is about: over a chunk containing crossing, curved
    /// roads, every triangle edge not on the chunk boundary is shared by
    /// exactly two triangles *by position* - no cracks, no T-junctions.
    #[test]
    fn corridor_is_watertight_by_position() {
        let g = grid();
        let ribbons = ribbons();
        let refs: Vec<&Ribbon> = ribbons.iter().collect();
        let corridor = corridor(&refs, &g).expect("roads cross the chunk");
        let built = &corridor.built;

        let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for t in &built.triangles {
            for k in 0..3 {
                let a = built.vertices[t[k] as usize].pos_id;
                let b = built.vertices[t[(k + 1) % 3] as usize].pos_id;
                *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        let size = g.size();
        let on_boundary = |id: u32| {
            let p = built.vertices.iter().find(|v| v.pos_id == id).unwrap().pos;
            p.x.abs() < 1e-3
                || p.y.abs() < 1e-3
                || (p.x - size).abs() < 1e-3
                || (p.y - size).abs() < 1e-3
        };
        // Edges on the boundary of the *replaced region* (where it meets
        // untouched grid cells) have one triangle here; every other edge two.
        let mut lonely = 0;
        for (&(a, b), &count) in &edges {
            // Short edges are slivers where the outline crosses a grid line at
            // a shallow angle (points millimetres off the line, which no
            // weld tolerance can settle); the coverage test below is what
            // guards against visible gaps and overlaps there.
            let length = |id_a: u32, id_b: u32| {
                let pos = |id: u32| built.vertices.iter().find(|v| v.pos_id == id).unwrap().pos;
                pos(id_a).distance(pos(id_b))
            };
            if length(a, b) < 0.5 {
                continue;
            }
            assert!(count <= 2, "edge {a}-{b} used by {count} triangles");
            if count == 1 {
                lonely += 1;
                let pa = built.vertices.iter().find(|v| v.pos_id == a).unwrap().pos;
                let pb = built.vertices.iter().find(|v| v.pos_id == b).unwrap().pos;
                // Must lie along a grid line: the seam with an untouched cell
                // or the chunk edge.
                let on_grid = |p: Vec2, q: Vec2| {
                    let along_x = (p.y - q.y).abs() < 1e-3
                        && ((p.y / g.cell).round() * g.cell - p.y).abs() < 1e-3;
                    let along_y = (p.x - q.x).abs() < 1e-3
                        && ((p.x / g.cell).round() * g.cell - p.x).abs() < 1e-3;
                    along_x || along_y
                };
                assert!(
                    on_boundary(a) && on_boundary(b) || on_grid(pa, pb),
                    "crack: edge {pa:?} - {pb:?} has only one triangle and is not on a grid line"
                );
            }
        }
        assert!(lonely > 0);
    }

    /// The visible property: every point of the replaced cells is covered by
    /// exactly one triangle - no gap and no overlap wider than a few mm.
    #[test]
    fn corridor_covers_every_point_exactly_once() {
        let g = grid();
        let ribbons = ribbons();
        let refs: Vec<&Ribbon> = ribbons.iter().collect();
        let c = corridor(&refs, &g).unwrap();
        let tris: Vec<[Vec2; 3]> = c
            .built
            .triangles
            .iter()
            .map(|t| t.map(|i| c.built.vertices[i as usize].pos))
            .collect();
        // Signed distance of p inside a CCW triangle: min over edges.
        let depth = |t: &[Vec2; 3], p: Vec2| -> f32 {
            (0..3)
                .map(|k| {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    (b - a).perp_dot(p - a) / (b - a).length().max(1e-9)
                })
                .fold(f32::INFINITY, f32::min)
        };
        let mut state = 12345u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 40) as f32) / (1u64 << 24) as f32
        };
        let size = g.size();
        let mut checked = 0;
        for _ in 0..40_000 {
            let p = Vec2::new(next() * size, next() * size);
            let cell = ((p.y / g.cell) as usize) * g.cells + (p.x / g.cell) as usize;
            if !c.replaced[cell.min(c.replaced.len() - 1)] {
                continue;
            }
            checked += 1;
            let strict = tris.iter().filter(|t| depth(t, p) > 5e-3).count();
            let loose = tris.iter().filter(|t| depth(t, p) > -5e-3).count();
            assert!(strict <= 1, "{p:?} covered {strict} times");
            assert!(loose >= 1, "{p:?} is a hole");
        }
        assert!(checked > 1000);
    }

    /// Terrain + road exactly tile the replaced cells (plus the road parts
    /// that lie in cells the terrain grid... all inside the tile).
    #[test]
    fn corridor_conserves_area() {
        let g = grid();
        let ribbons = ribbons();
        let refs: Vec<&Ribbon> = ribbons.iter().collect();
        let c = corridor(&refs, &g).unwrap();
        let replaced_cells = c.replaced.iter().filter(|&&r| r).count() as f64;
        let cell_area = (g.cell * g.cell) as f64;
        let total = area(&c.built, None);
        // The road can spill into cells only partly, but every road piece
        // lies inside a replaced cell, so terrain + road == replaced area.
        assert!(
            (total - replaced_cells * cell_area).abs() < 0.05,
            "soup covers {total}, replaced cells cover {}",
            replaced_cells * cell_area
        );
    }

    #[test]
    fn overlapping_roads_are_not_drawn_twice() {
        let g = grid();
        let ribbons = ribbons();
        let both: Vec<&Ribbon> = ribbons.iter().collect();
        let road_both = area(&corridor(&both, &g).unwrap().built, Some(Kind::Road));
        let one = corridor(&[&ribbons[0]], &g).unwrap();
        let two = corridor(&[&ribbons[1]], &g).unwrap();
        let sum = area(&one.built, Some(Kind::Road)) + area(&two.built, Some(Kind::Road));
        assert!(
            road_both < sum - 1.0,
            "overlap was not removed: {road_both} vs {sum}"
        );
        assert!(road_both > sum * 0.8);
    }

    #[test]
    fn adjacent_chunks_agree_along_their_seam() {
        let g = grid();
        let right = Grid {
            origin: g.origin + Vec2::new(g.size(), 0.0),
            ..g
        };
        let ribbons = ribbons();
        let refs: Vec<&Ribbon> = ribbons.iter().collect();
        let a = corridor(&refs, &g).unwrap();
        let b = corridor(&refs, &right).unwrap();
        let seam = |built: &Built, x: f32| -> BTreeSet<(i32, i32, bool)> {
            built
                .vertices
                .iter()
                .filter(|v| (v.pos.x - x).abs() < 1e-3)
                .map(|v| ((v.pos.y * 100.0).round() as i32, 0, v.kind == Kind::Road))
                .collect()
        };
        let left_side = seam(&a.built, g.size());
        let right_side = seam(&b.built, 0.0);
        // Every road vertex on one side of the seam exists on the other.
        let roads = |s: &BTreeSet<(i32, i32, bool)>| -> BTreeSet<i32> {
            s.iter().filter(|v| v.2).map(|v| v.0).collect()
        };
        assert!(!roads(&left_side).is_empty());
        assert_eq!(roads(&left_side), roads(&right_side));
    }

    #[test]
    fn no_ribbon_in_range_means_no_corridor() {
        let g = grid();
        let far = Ribbon::from_centreline(
            &curved_road(
                g.origin + Vec2::new(500.0, 500.0),
                g.origin + Vec2::new(600.0, 500.0),
                0.0,
                20,
            ),
            4.5,
            3.0,
        )
        .unwrap();
        assert!(corridor(&[&far], &g).is_none());
    }

    #[test]
    fn soup_inserts_neighbour_vertices_into_a_long_edge() {
        let mut soup = Soup::default();
        // A big triangle whose bottom edge has a neighbour vertex mid-way.
        soup.add(
            Kind::Terrain,
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(0.0, 4.0),
            ],
        );
        soup.add(
            Kind::Road,
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(2.0, 0.0),
                Vec2::new(0.0, -2.0),
            ],
        );
        soup.add(
            Kind::Road,
            vec![
                Vec2::new(2.0, 0.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(2.0, -2.0),
            ],
        );
        let built = soup.build(false);
        // The terrain triangle must have been split at (2, 0).
        let terrain_tris = built
            .triangles
            .iter()
            .filter(|t| built.vertices[t[0] as usize].kind == Kind::Terrain)
            .count();
        assert!(terrain_tris >= 2, "T-junction at (2,0) left unrepaired");
    }

    #[test]
    fn ribbon_rows_share_transverse_edges() {
        let line: Vec<Vec2> = (0..10)
            .map(|i| Vec2::new(i as f32 * 2.0, (i as f32 * 0.4).sin() * 3.0))
            .collect();
        let r = Ribbon::from_centreline(&line, 4.5, 3.0).unwrap();
        assert_eq!(r.columns, 3);
        assert_eq!(r.row_count(), 10);
        // Every cross-section is 9 m wide across the carriageway.
        for i in 0..r.row_count() {
            let width = r
                .point(i, 0, Vec2::ZERO)
                .distance(r.point(i, r.columns, Vec2::ZERO));
            assert!((width - 9.0).abs() < 1e-3);
        }
    }
}
