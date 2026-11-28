//! Douglas-Peucker simplification of routed paths.

use super::*;

// ---------------------------------------------------------------------------
// Douglas-Peucker simplification
// ---------------------------------------------------------------------------

/// How far (in metres) a raw path point may stray from the straight line
/// between two kept points before it earns a kept point of its own. Well
/// under [`ROUTE_SPACING`] but comfortably past the largest deviation a
/// diagonal zig-zag along an otherwise-straight run can produce
/// (`ROUTE_SPACING / 2`, about 8 m), so a staircase that is really just a
/// straight line collapses to one, while a genuine turn does not.
pub(crate) const SIMPLIFY_EPSILON: f32 = 6.0;

fn perpendicular_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-6 {
        return p.distance(a);
    }
    let t = (p - a).dot(ab) / len_sq;
    let projection = a + ab * t;
    p.distance(projection)
}

/// Ramer-Douglas-Peucker simplification of a raw grid-staircase path into a
/// polyline that keeps only the points a straight run between its
/// neighbours can't already stand in for.
/// [`simplify`] for a closed loop (the last point joins back to the first,
/// and is not repeated): split at the first point and the point farthest
/// from it, simplify each half, and join them.
pub(crate) fn simplify_closed(points: &[Vec2], epsilon: f32) -> Vec<Vec2> {
    if points.len() < 4 {
        return points.to_vec();
    }
    let far = (0..points.len())
        .max_by(|&a, &b| {
            points[a]
                .distance_squared(points[0])
                .total_cmp(&points[b].distance_squared(points[0]))
        })
        .unwrap_or(0);
    let mut first = simplify(&points[..=far], epsilon);
    let mut second_half: Vec<Vec2> = points[far..].to_vec();
    second_half.push(points[0]);
    let second = simplify(&second_half, epsilon);
    first.pop();
    first.extend(second);
    first.pop(); // the loop's first point again
    first
}

pub(crate) fn simplify(points: &[Vec2], epsilon: f32) -> Vec<Vec2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let (first, last) = (points[0], points[points.len() - 1]);
    let mut max_dist = 0.0f32;
    let mut split = 0;
    for (i, &p) in points.iter().enumerate().take(points.len() - 1).skip(1) {
        let d = perpendicular_distance(p, first, last);
        if d > max_dist {
            max_dist = d;
            split = i;
        }
    }
    if max_dist > epsilon {
        let mut left = simplify(&points[..=split], epsilon);
        let right = simplify(&points[split..], epsilon);
        left.pop(); // shared with `right`'s first point - keep one copy
        left.extend(right);
        left
    } else {
        vec![first, last]
    }
}
