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
mod tests;
