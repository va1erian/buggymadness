//! Tests for polygon clipping and partitioning.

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
