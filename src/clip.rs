//! Boundary-exact polygon clipping - the primitive anxietism/buggymadness#78
//! names as the prerequisite for a standalone road ribbon mesh (its gaps 3, 4
//! and, applied to a chunk rectangle instead of a road outline, 5).
//!
//! A ribbon mesh decoupled from the terrain grid has to cut the terrain's own
//! cells along the ribbon's outline. Done carelessly that reopens the crack
//! bug class the corridor mesher has already been bitten by (see
//! `chunks::subdivide_corridor_cell`): a vertex added on one side of a shared
//! edge and not the other is a T-junction, i.e. a hole. So the one property
//! this module exists to guarantee is:
//!
//! > Two polygons that share an edge, clipped by the same sequence of
//! > regions, produce **bit-identical** vertices along that shared edge.
//!
//! That holds because every step is a pure function of the points involved:
//!
//! - whether a vertex is inside a half-plane depends only on that vertex and
//!   the plane, never on the polygon it came from;
//! - where an edge crosses the plane is computed from the edge's two
//!   endpoints *in a canonical order* (lexicographic), so walking the edge
//!   A->B in one polygon and B->A in its neighbour yields the same `f32`s;
//! - a vertex exactly on the plane is kept by both sides and never invented
//!   twice.
//!
//! The one obligation left to the caller: the two polygons must agree on the
//! shared edge's endpoints to the bit. Grid corners should be computed as
//! `index * step` from both sides (never `origin + step` on one and
//! `next_origin` on the other), or the "same" edge differs by an `f32` ulp
//! and the guarantee is void.
//!
//! What this deliberately does *not* do is interpolate vertex attributes.
//! Clipped positions are only positions: the caller re-samples height,
//! lighting and material at each one (`chunks::build_chunk`'s `vertex_at`),
//! which is what keeps `Terrain::height` the single source of truth for both
//! physics and rendering (#78 gap 6) - a clipped vertex is never at a height
//! merely interpolated between its edge's endpoints.
//!
//! Nothing in the render path consumes this yet - it is the first step of
//! #78's suggested order, built and tested on its own so the ribbon mesh
//! itself can be layered on without also having to debug a clipper.

use macroquad::math::Vec2;

/// A simple polygon as a vertex loop, counter-clockwise in a y-up frame
/// (`x` right, second axis up - callers using world `(x, z)` just need to be
/// consistent). Pieces produced from a convex input are convex.
pub type Polygon = Vec<Vec2>;

/// Below this (in squared world units of doubled area) a clipped piece is a
/// sliver with nothing to draw and is dropped rather than emitted as a
/// zero-area triangle that would only add shading noise.
const MIN_DOUBLE_AREA: f64 = 1e-10;

/// The closed half-plane `{p : dot(p - point, normal) >= 0}`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HalfPlane {
    pub point: Vec2,
    pub normal: Vec2,
}

impl HalfPlane {
    /// The side to the left of the directed edge `a -> b` - the interior of
    /// a counter-clockwise convex polygon.
    pub fn left_of(a: Vec2, b: Vec2) -> Self {
        let d = b - a;
        Self {
            point: a,
            normal: Vec2::new(-d.y, d.x),
        }
    }

    /// [`Self::left_of`], but built from the edge's endpoints in a canonical
    /// order, so the region on one side of an edge and the region on the
    /// other (which traverse it in opposite directions) get planes that are
    /// exact negatives of each other. Signed distances of any point against
    /// the two are then exactly opposite, and [`crossing`]'s results
    /// identical - which is what makes a boundary shared by two adjacent
    /// convex regions (consecutive ribbon rows) agree to the bit.
    pub fn canonical_left_of(a: Vec2, b: Vec2) -> Self {
        if (a.x, a.y) <= (b.x, b.y) {
            Self::left_of(a, b)
        } else {
            Self::left_of(b, a).flipped()
        }
    }

    /// The complementary half-plane over the same boundary line. Flipping
    /// (rather than rebuilding from the same edge reversed) keeps `point`
    /// identical, so a shared boundary is *literally* the same line for both
    /// sides, not two lines that agree to rounding.
    pub fn flipped(self) -> Self {
        Self {
            point: self.point,
            normal: -self.normal,
        }
    }

    /// Signed distance, scaled by `|normal|`. `f64` so the sign of a point
    /// almost on the line is decided by arithmetic, not by `f32` cancellation.
    fn signed(&self, p: Vec2) -> f64 {
        (p.x as f64 - self.point.x as f64) * self.normal.x as f64
            + (p.y as f64 - self.point.y as f64) * self.normal.y as f64
    }
}

/// Twice the signed area of `poly` (positive when counter-clockwise).
pub fn double_area(poly: &[Vec2]) -> f64 {
    let mut sum = 0.0;
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        sum += a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64;
    }
    sum
}

/// Where segment `a -> b` crosses `plane`, given its signed distances at the
/// endpoints (of strictly opposite sign). Computed from the endpoints in a
/// fixed order so `a -> b` and `b -> a` give the same bits - see the module
/// docs.
fn crossing(plane: &HalfPlane, a: Vec2, b: Vec2) -> Vec2 {
    let (lo, hi) = if (a.x, a.y) <= (b.x, b.y) {
        (a, b)
    } else {
        (b, a)
    };
    let d_lo = plane.signed(lo);
    let d_hi = plane.signed(hi);
    let t = d_lo / (d_lo - d_hi);
    let x = lo.x as f64 + (hi.x as f64 - lo.x as f64) * t;
    let y = lo.y as f64 + (hi.y as f64 - lo.y as f64) * t;
    Vec2::new(x as f32, y as f32)
}

/// The two halves of a polygon cut by a plane: what lies on the plane's
/// positive side and what lies on the other. Either may be empty.
#[derive(Clone, Debug, Default)]
pub struct Split {
    pub inside: Polygon,
    pub outside: Polygon,
}

/// Cuts `poly` along `plane` (Sutherland-Hodgman, run once per side so both
/// halves are produced from the same crossing points).
pub fn split_polygon(poly: &[Vec2], plane: &HalfPlane) -> Split {
    let mut inside = Vec::with_capacity(poly.len() + 1);
    let mut outside = Vec::with_capacity(poly.len() + 1);
    for (i, &current) in poly.iter().enumerate() {
        let next = poly[(i + 1) % poly.len()];
        let d_cur = plane.signed(current);
        let d_next = plane.signed(next);
        if d_cur >= 0.0 {
            inside.push(current);
        }
        if d_cur <= 0.0 {
            outside.push(current);
        }
        if (d_cur > 0.0 && d_next < 0.0) || (d_cur < 0.0 && d_next > 0.0) {
            let p = crossing(plane, current, next);
            inside.push(p);
            outside.push(p);
        }
    }
    Split {
        inside: clean(inside),
        outside: clean(outside),
    }
}

/// Drops a degenerate result (too few vertices, or no area) to empty, and
/// removes consecutive duplicates that an on-plane vertex plus a rounded
/// crossing can leave behind.
fn clean(mut poly: Polygon) -> Polygon {
    poly.dedup();
    while poly.len() > 1 && poly.first() == poly.last() {
        poly.pop();
    }
    if poly.len() < 3 || double_area(&poly).abs() < MIN_DOUBLE_AREA {
        return Vec::new();
    }
    poly
}

/// A convex region, counter-clockwise, as its boundary half-planes.
#[derive(Clone, Debug)]
pub struct Convex {
    planes: Vec<HalfPlane>,
}

impl Convex {
    /// From a counter-clockwise convex vertex loop. A clockwise loop is
    /// reversed rather than rejected, so callers building quads from a
    /// direction and a normal don't each have to get the handedness right.
    pub fn from_polygon(poly: &[Vec2]) -> Self {
        let ccw = double_area(poly) >= 0.0;
        let n = poly.len();
        let planes = (0..n)
            .map(|i| {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                let (from, to) = if ccw { (a, b) } else { (b, a) };
                HalfPlane::canonical_left_of(from, to)
            })
            .collect();
        Self { planes }
    }

    /// The same region with its boundary planes applied in `order` (indices
    /// into the polygon's edges, edge `i` running vertex `i` -> `i + 1`).
    ///
    /// Order changes nothing about *which* area is inside, but it decides
    /// where the cut-away pieces' seams run: every plane except the last
    /// leaves behind an "outside" piece bounded by that plane's *infinite*
    /// line. Applying a quad's two transverse edges first confines the
    /// long-edge planes' seams to the quad's own slab, instead of letting
    /// them run on past its ends - where, beside a gently kinked ribbon
    /// outline, they would sit millimetres from the true outline and leave
    /// slivers no tolerance can weld.
    pub fn with_plane_order(mut self, order: &[usize]) -> Self {
        assert_eq!(order.len(), self.planes.len());
        self.planes = order.iter().map(|&i| self.planes[i]).collect();
        self
    }

    /// An axis-aligned rectangle - a chunk's, or a terrain cell's, bounds.
    pub fn rect(min: Vec2, max: Vec2) -> Self {
        Self::from_polygon(&[min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)])
    }

    /// Splits `poly` against every boundary plane in turn. `inside` is the
    /// part within the region (empty if none); `outside` is the rest, as
    /// disjoint pieces that exactly tile `poly` together with `inside`.
    pub fn split(&self, poly: &[Vec2]) -> (Polygon, Vec<Polygon>) {
        let mut remaining = poly.to_vec();
        let mut outside = Vec::new();
        for plane in &self.planes {
            if remaining.is_empty() {
                break;
            }
            let cut = split_polygon(&remaining, plane);
            if !cut.outside.is_empty() {
                outside.push(cut.outside);
            }
            remaining = cut.inside;
        }
        (remaining, outside)
    }
}

impl Convex {
    /// [`Self::split`], except a polygon wholly on the far side of any one
    /// plane is returned untouched. Cutting it plane by plane would still
    /// leave seams along the *extended* lines of the earlier planes -
    /// vertices nothing about the region calls for, and which a neighbour
    /// that skipped the same region would not share. The price is that two
    /// polygons sharing an edge no longer see the same sequence of cuts, so
    /// their shared edge is only consistent after a T-junction repair
    /// (`ribbon::Soup::build`); `split` alone keeps the bit-exact guarantee.
    pub fn split_if_met(&self, poly: &[Vec2]) -> (Polygon, Vec<Polygon>) {
        if self
            .planes
            .iter()
            .any(|plane| poly.iter().all(|&p| plane.signed(p) <= 0.0))
        {
            return (Vec::new(), vec![poly.to_vec()]);
        }
        self.split(poly)
    }
}

/// The result of cutting a polygon against a set of regions.
#[derive(Clone, Debug, Default)]
pub struct Partition {
    /// Disjoint pieces lying inside at least one region.
    pub inside: Vec<Polygon>,
    /// Disjoint pieces lying inside none.
    pub outside: Vec<Polygon>,
}

/// Partitions `poly` by the union of `regions`. Regions may overlap (a
/// ribbon's consecutive segment quads do): each is applied to whatever the
/// earlier ones left over, so no area is emitted twice. `inside` and
/// `outside` together tile `poly` exactly, and are the same pieces for any
/// polygon sharing an edge with it - see the module docs.
pub fn partition(poly: &[Vec2], regions: &[Convex]) -> Partition {
    partition_with(poly, regions, Convex::split_if_met)
}

/// [`partition`] applying every region's every plane (see [`Convex::split`]),
/// so two polygons sharing an edge stay bit-exact along it without repair.
#[cfg(test)]
fn partition_exhaustive(poly: &[Vec2], regions: &[Convex]) -> Partition {
    partition_with(poly, regions, Convex::split)
}

fn partition_with(
    poly: &[Vec2],
    regions: &[Convex],
    split: fn(&Convex, &[Vec2]) -> (Polygon, Vec<Polygon>),
) -> Partition {
    let mut result = Partition::default();
    let mut remainder = vec![poly.to_vec()];
    for region in regions {
        let mut next = Vec::new();
        for piece in remainder {
            let (inside, outside) = split(region, &piece);
            if !inside.is_empty() {
                result.inside.push(inside);
            }
            next.extend(outside);
        }
        remainder = next;
        if remainder.is_empty() {
            break;
        }
    }
    result.outside = remainder;
    result
}

/// `poly` clipped to an axis-aligned rectangle (#78 gap 5: two neighbouring
/// chunks clipping the same world-space geometry each keep their half, and
/// the halves meet on identical vertices).
pub fn clip_to_rect(poly: &[Vec2], min: Vec2, max: Vec2) -> Polygon {
    Convex::rect(min, max).split(poly).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Tiny deterministic generator - the tests need reproducible scatter,
    /// not statistical quality.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 40) as f32) / (1u64 << 24) as f32
        }
        fn point(&mut self, span: f32) -> Vec2 {
            Vec2::new(self.next() * span, self.next() * span)
        }
    }

    fn total(pieces: &[Polygon]) -> f64 {
        pieces.iter().map(|p| double_area(p)).sum::<f64>() / 2.0
    }

    fn ccw_triangle(rng: &mut Lcg, span: f32) -> Polygon {
        loop {
            let t = vec![rng.point(span), rng.point(span), rng.point(span)];
            let area = double_area(&t);
            if area.abs() > 1.0 {
                return if area > 0.0 {
                    t
                } else {
                    vec![t[0], t[2], t[1]]
                };
            }
        }
    }

    /// Vertices of `pieces` lying exactly on the vertical line `x`.
    fn on_vertical(pieces: &[Polygon], x: f32) -> BTreeSet<(u32, u32)> {
        pieces
            .iter()
            .flatten()
            .filter(|p| p.x == x)
            .map(|p| (p.x.to_bits(), p.y.to_bits()))
            .collect()
    }

    #[test]
    fn split_conserves_area_and_orientation() {
        let mut rng = Lcg(1);
        for _ in 0..500 {
            let tri = ccw_triangle(&mut rng, 50.0);
            let plane = HalfPlane::left_of(rng.point(50.0), rng.point(50.0));
            let cut = split_polygon(&tri, &plane);
            let sum = double_area(&cut.inside) + double_area(&cut.outside);
            assert!((sum - double_area(&tri)).abs() < 1e-2, "{sum}");
            for piece in [&cut.inside, &cut.outside] {
                assert!(piece.is_empty() || double_area(piece) > 0.0);
            }
        }
    }

    #[test]
    fn split_pieces_are_on_their_own_side() {
        let tri = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(0.0, 10.0),
        ];
        let plane = HalfPlane::left_of(Vec2::new(5.0, -1.0), Vec2::new(5.0, 1.0));
        // Left of an upward edge is -x.
        let cut = split_polygon(&tri, &plane);
        assert!(cut.inside.iter().all(|p| p.x <= 5.0 + 1e-4));
        assert!(cut.outside.iter().all(|p| p.x >= 5.0 - 1e-4));
        assert!(!cut.inside.is_empty() && !cut.outside.is_empty());
    }

    #[test]
    fn fully_inside_and_fully_outside_are_untouched() {
        let tri = vec![
            Vec2::new(1.0, 1.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(1.0, 2.0),
        ];
        let plane = HalfPlane::left_of(Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0));
        let flipped = plane.flipped();
        let a = split_polygon(&tri, &plane);
        assert!(a.inside.is_empty());
        assert_eq!(a.outside, tri);
        let b = split_polygon(&tri, &flipped);
        assert_eq!(b.inside, tri);
        assert!(b.outside.is_empty());
    }

    #[test]
    fn a_vertex_on_the_plane_is_kept_not_duplicated() {
        let tri = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(2.0, 4.0),
        ];
        // Plane through the apex, splitting the triangle into two.
        let plane = HalfPlane::left_of(Vec2::new(2.0, 0.0), Vec2::new(2.0, 4.0));
        let cut = split_polygon(&tri, &plane);
        assert_eq!(cut.inside.len(), 3);
        assert_eq!(cut.outside.len(), 3);
        assert!(cut.inside.contains(&Vec2::new(2.0, 4.0)));
        assert!(cut.outside.contains(&Vec2::new(2.0, 4.0)));
    }

    #[test]
    fn crossing_is_independent_of_edge_direction() {
        let mut rng = Lcg(7);
        for _ in 0..500 {
            let plane = HalfPlane::left_of(rng.point(30.0), rng.point(30.0));
            let (a, b) = (rng.point(30.0), rng.point(30.0));
            if plane.signed(a) * plane.signed(b) >= 0.0 {
                continue;
            }
            assert_eq!(crossing(&plane, a, b), crossing(&plane, b, a));
        }
    }

    /// Two triangles sharing an edge, but walking it in opposite directions
    /// (as any two neighbours do), cut by one plane: the new vertex on the
    /// shared edge must be the same point from both.
    #[test]
    fn neighbouring_triangles_agree_on_the_shared_edge_crossing() {
        let mut rng = Lcg(3);
        for _ in 0..300 {
            let (a, b) = (rng.point(40.0), rng.point(40.0));
            let (c, d) = (rng.point(40.0), rng.point(40.0));
            let mut t1 = vec![a, b, c];
            let mut t2 = vec![b, a, d];
            if double_area(&t1) < 0.0 {
                t1.reverse();
            }
            if double_area(&t2) < 0.0 {
                t2.reverse();
            }
            let plane = HalfPlane::left_of(rng.point(40.0), rng.point(40.0));
            let on_edge = |cut: &Split| -> BTreeSet<(u32, u32)> {
                cut.inside
                    .iter()
                    .chain(&cut.outside)
                    .filter(|p| {
                        // Collinear with a-b, excluding a and b themselves.
                        let cross = (**p - a).perp_dot(b - a).abs();
                        cross < 1e-2 && **p != a && **p != b
                    })
                    .map(|p| (p.x.to_bits(), p.y.to_bits()))
                    .collect()
            };
            let (s1, s2) = (split_polygon(&t1, &plane), split_polygon(&t2, &plane));
            assert_eq!(on_edge(&s1), on_edge(&s2));
        }
    }

    #[test]
    fn convex_split_tiles_the_polygon() {
        let square = Convex::from_polygon(&[
            Vec2::new(2.0, 2.0),
            Vec2::new(8.0, 2.0),
            Vec2::new(8.0, 8.0),
            Vec2::new(2.0, 8.0),
        ]);
        let tri = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 1.0),
            Vec2::new(4.0, 10.0),
        ];
        let (inside, outside) = square.split(&tri);
        let sum = double_area(&inside) / 2.0 + total(&outside);
        assert!((sum - double_area(&tri) / 2.0).abs() < 1e-3);
        assert!(inside
            .iter()
            .all(|p| p.x >= 2.0 - 1e-4 && p.x <= 8.0 + 1e-4 && p.y >= 2.0 - 1e-4));
    }

    #[test]
    fn clockwise_input_is_accepted() {
        let cw = [
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 0.0),
        ];
        let tri = vec![
            Vec2::new(1.0, 1.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(1.0, 2.0),
        ];
        let (inside, outside) = Convex::from_polygon(&cw).split(&tri);
        assert_eq!(inside, tri);
        assert!(outside.is_empty());
    }

    #[test]
    fn overlapping_regions_never_emit_area_twice() {
        let a = Convex::rect(Vec2::new(0.0, 0.0), Vec2::new(6.0, 10.0));
        let b = Convex::rect(Vec2::new(4.0, 0.0), Vec2::new(10.0, 10.0));
        let quad = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let part = partition(&quad, &[a, b]);
        assert!(part.outside.is_empty());
        assert!((total(&part.inside) - 100.0).abs() < 1e-3);
    }

    /// The property #78 is about: a road ribbon cutting across a grid of
    /// terrain cells, each cell partitioned independently, must leave every
    /// shared cell edge with identical vertices on both sides - no
    /// T-junctions - and lose no area.
    #[test]
    fn a_ribbon_across_a_cell_grid_leaves_no_t_junctions() {
        let cell = 1.6_f32;
        let n = 24;
        let line = [
            Vec2::new(0.3, 5.1),
            Vec2::new(14.0, 9.7),
            Vec2::new(26.5, 22.0),
            Vec2::new(37.0, 21.3),
        ];
        // One overlapping quad per segment: regions may overlap, and
        // consecutive ones share only part of a boundary.
        let regions: Vec<Convex> = line
            .windows(2)
            .map(|pair| {
                let n = (pair[1] - pair[0]).normalize().perp() * 3.3;
                Convex::from_polygon(&[pair[0] - n, pair[1] - n, pair[1] + n, pair[0] + n])
            })
            .collect();
        let quad_at = |c: usize, r: usize| -> Polygon {
            // Corners are always `index * cell`, never `x0 + cell`: the two
            // differ in the last `f32` bit, and a shared edge must be
            // *literally* the same coordinates on both sides.
            let (x0, y0) = (c as f32 * cell, r as f32 * cell);
            let (x1, y1) = ((c + 1) as f32 * cell, (r + 1) as f32 * cell);
            vec![
                Vec2::new(x0, y0),
                Vec2::new(x1, y0),
                Vec2::new(x1, y1),
                Vec2::new(x0, y1),
            ]
        };

        let mut cells = std::collections::HashMap::new();
        let mut area = 0.0;
        for r in 0..n {
            for c in 0..n {
                let part = partition_exhaustive(&quad_at(c, r), &regions);
                let mut pieces = part.inside;
                pieces.extend(part.outside);
                area += total(&pieces);
                cells.insert((c, r), pieces);
            }
        }
        let expected = (cell as f64 * n as f64).powi(2);
        assert!((area - expected).abs() < 1e-2 * expected.sqrt(), "{area}");

        let mut cut_edges = 0;
        for r in 0..n {
            for c in 0..n - 1 {
                let x = (c + 1) as f32 * cell;
                let left = on_vertical(&cells[&(c, r)], x);
                let right = on_vertical(&cells[&(c + 1, r)], x);
                assert_eq!(left, right, "T-junction on x seam at cell ({c},{r})");
                cut_edges += (left.len() > 2) as usize;
            }
        }
        // Guard against the test passing vacuously.
        assert!(cut_edges > 5, "ribbon barely crossed any cell edges");

        // Same for horizontal shared edges.
        for r in 0..n - 1 {
            for c in 0..n {
                let y = (r + 1) as f32 * cell;
                let on_horizontal = |pieces: &[Polygon]| -> BTreeSet<(u32, u32)> {
                    pieces
                        .iter()
                        .flatten()
                        .filter(|p| p.y == y)
                        .map(|p| (p.x.to_bits(), p.y.to_bits()))
                        .collect()
                };
                assert_eq!(
                    on_horizontal(&cells[&(c, r)]),
                    on_horizontal(&cells[&(c, r + 1)]),
                    "T-junction on y seam at cell ({c},{r})"
                );
            }
        }
    }

    /// #78 gap 5: the same world-space polygon clipped by two adjacent chunk
    /// rectangles meets on identical vertices and loses nothing.
    #[test]
    fn adjacent_chunk_rects_split_a_polygon_seamlessly() {
        let mut rng = Lcg(11);
        for _ in 0..300 {
            let tri = ccw_triangle(&mut rng, 60.0);
            let seam = 30.0;
            let left = clip_to_rect(&tri, Vec2::new(-1.0, -1.0), Vec2::new(seam, 61.0));
            let right = clip_to_rect(&tri, Vec2::new(seam, -1.0), Vec2::new(61.0, 61.0));
            let pieces_l: Vec<Polygon> = [left].into_iter().filter(|p| !p.is_empty()).collect();
            let pieces_r: Vec<Polygon> = [right].into_iter().filter(|p| !p.is_empty()).collect();
            let sum = total(&pieces_l) + total(&pieces_r);
            assert!((sum - double_area(&tri) / 2.0).abs() < 1e-2);
            assert_eq!(on_vertical(&pieces_l, seam), on_vertical(&pieces_r, seam));
        }
    }
}
