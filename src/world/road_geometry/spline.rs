//! Spline fitting, arc-length resampling and curvature and grade relaxation.

use super::*;

/// Fine substep count per input segment when evaluating the Catmull-Rom
/// spline - enough that the arc-length resampling below (accurate only to
/// the fine polyline's own resolution) doesn't itself introduce a visible
/// facet.
pub(super) const SPLINE_SUBSTEPS: usize = 12;
/// Arc-length spacing, in metres, [`fit_and_resample`] resamples the fitted
/// spline at - the scale curvature and grade relaxation actually operate on.
/// Finer than the 16 m routing grid (matching #33's own framing that a
/// grid built for search, not for driving, is too coarse to read as a road)
/// but coarse enough that a network-wide relaxation pass stays cheap.
pub(super) const RESAMPLE_STEP: f32 = 4.0;

/// One dimension of a Catmull-Rom spline through four evenly spaced samples
/// - the exact same formula `crate::world::grid`'s height sampler uses,
///   duplicated rather than shared since that one is private to `grid` and
///   this is a three-line function, not worth coupling two otherwise
///   unrelated modules over.
pub(super) fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

pub(super) fn catmull_rom_point(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, t: f32) -> Vec2 {
    Vec2::new(
        catmull_rom(p0.x, p1.x, p2.x, p3.x, t),
        catmull_rom(p0.y, p1.y, p2.y, p3.y, t),
    )
}

/// Fits a Catmull-Rom spline through `points` (clamping the two end
/// tangents by repeating the endpoints, so the curve starts and ends
/// exactly on the first and last input point rather than overshooting past
/// them) and resamples it at a fixed arc-length `step`, always keeping the
/// exact first and last point.
///
/// Returns `points` unchanged if there are fewer than two of them - nothing
/// to fit a curve through.
pub(crate) fn fit_and_resample(points: &[Vec2], step: f32) -> Vec<Vec2> {
    if points.len() < 2 {
        return points.to_vec();
    }
    if points.len() == 2 {
        // A spline through exactly two points is just the line between
        // them - resampling that is still worth doing so grade/curvature
        // relaxation downstream see the same station spacing everywhere.
        return resample_polyline(points, step);
    }

    // Evaluate the spline densely first, then resample that fine polyline
    // by arc length - simpler and just as accurate as solving for
    // equal-arc-length parameter values on the spline directly, since
    // SPLINE_SUBSTEPS is already fine relative to `step`.
    let mut fine: Vec<Vec2> = Vec::with_capacity(points.len() * SPLINE_SUBSTEPS);
    let last = points.len() - 1;
    for i in 0..last {
        let p0 = points[i.saturating_sub(1)];
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = points[(i + 2).min(last)];
        for s in 0..SPLINE_SUBSTEPS {
            let t = s as f32 / SPLINE_SUBSTEPS as f32;
            fine.push(catmull_rom_point(p0, p1, p2, p3, t));
        }
    }
    fine.push(points[last]);

    resample_polyline(&fine, step)
}

/// Walks `points` and picks samples every `step` metres of arc length,
/// linearly interpolating between the two straddling input points - always
/// including the exact first and last point regardless of where that
/// leaves the last interval.
fn resample_polyline(points: &[Vec2], step: f32) -> Vec<Vec2> {
    let mut out = vec![points[0]];
    let mut carry = 0.0f32;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let seg_len = a.distance(b);
        if seg_len < 1e-6 {
            continue;
        }
        let mut t = step - carry;
        while t < seg_len {
            out.push(a + (b - a) * (t / seg_len));
            t += step;
        }
        carry = seg_len - (t - step);
    }
    let last = *points.last().unwrap();
    if out.last().map(|&p| p.distance(last) > 1e-3).unwrap_or(true) {
        out.push(last);
    }
    out
}

/// Signed turn angle (radians) from segment `a->b` to segment `b->c`, via
/// `atan2` of the cross and dot products - robust at small angles and at
/// angles near +/-pi in a way a bare `acos` of the normalized dot product is
/// not.
pub(super) fn turn_angle(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    let ab = b - a;
    let bc = c - b;
    let cross = ab.x * bc.y - ab.y * bc.x;
    let dot = ab.x * bc.x + ab.y * bc.y;
    cross.atan2(dot)
}

/// Iteratively pulls any interior point whose curvature (turn angle divided
/// by the average of its two adjacent segment lengths) exceeds
/// `max_curvature` towards the midpoint of its neighbours - straightening
/// the curve just enough at that point, then re-checking, the same
/// fixed-sweep local relaxation `crate::world::erosion`'s thermal pass uses
/// for slope. A partial pull (not straight to the midpoint) each sweep
/// keeps the curve moving towards compliance smoothly across several
/// sweeps rather than in one potentially-overshooting jump.
pub(super) fn relax_curvature(points: &mut [Vec2], max_curvature: f32) {
    const SWEEPS: usize = 150;
    const PULL: f32 = 0.35;
    if points.len() < 3 {
        return;
    }
    for _ in 0..SWEEPS {
        let mut changed = false;
        for i in 1..points.len() - 1 {
            let (a, b, c) = (points[i - 1], points[i], points[i + 1]);
            let len_ab = a.distance(b);
            let len_bc = b.distance(c);
            if len_ab < 1e-3 || len_bc < 1e-3 {
                continue;
            }
            let curvature = turn_angle(a, b, c).abs() / ((len_ab + len_bc) * 0.5);
            if curvature > max_curvature {
                let target = (a + c) * 0.5;
                points[i] = b + (target - b) * PULL;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Brings every interior height into grade compliance in two stages,
/// leaving the two endpoints - real site positions another edge may share
/// (see [`stamp_edge`]'s doc comment) - untouched throughout.
///
/// Takes the actual station positions alongside their heights, rather than
/// a single uniform spacing, because [`relax_curvature`] runs first and
/// does not leave stations evenly spaced - it pulls some together and
/// leaves others further apart while straightening a curve. A version of
/// this that assumed every gap was exactly [`RESAMPLE_STEP`] would let a
/// pair curvature relaxation had pulled closer together silently exceed
/// `max_grade` (the same rise now divided by a shorter run), which is
/// exactly the gap the [`RESAMPLE_STEP`]-based bound this replaced left
/// open.
///
/// 1. Pre-clamps each interior height into the band reachable from the two
///    *fixed endpoints alone*, at their real cumulative distance - an
///    O(n), one-shot bound with no iteration needed, since there are only
///    two sources to reach from. This is what turns a wildly unreachable
///    station (this module's own test hands it a spike 100 m tall between
///    two zero endpoints 20 m of travel apart) into something within the
///    right order of magnitude *before* the local pass below has to do
///    any work - without it, that pass would need hundreds of sweeps to
///    walk such a spike down one small step at a time.
/// 2. Iteratively clamps each interior height to whatever range its two
///    *current* neighbours (at their real, individual spacing) allow,
///    repeating until every consecutive pair complies or the sweep budget
///    runs out. The endpoint pre-clamp alone is not enough on its own: two
///    interior points can each individually sit inside their own
///    endpoint-relative band yet still violate the bound against *each
///    other* around a sharp local feature (exactly what stage 1 leaves
///    behind at the spike above) - this stage is what actually reaches
///    pairwise compliance, and only needs a modest sweep count now that it
///    starts from stage 1's much saner baseline instead of the raw data.
pub(super) fn relax_grade(heights: &mut [f32], positions: &[Vec2], max_grade: f32) {
    // The same exact envelope construction as `relax_grade_closed`, along an
    // open polyline: one sweep each way gives the lower envelope (hills cut)
    // and the upper (valleys filled), both `max_grade`-Lipschitz, and their
    // average is the profile. The two ends are pinned - they are junctions
    // another edge meets at the same height - which only bends the rule where
    // the ends themselves are too far apart in height for any profile to
    // obey it.
    let n = heights.len();
    if n < 3 || positions.len() != n {
        return;
    }
    let step = |i: usize, j: usize| max_grade * positions[i].distance(positions[j]);
    let (first, last) = (heights[0], heights[n - 1]);
    let mut lo = heights.to_vec();
    let mut hi = heights.to_vec();
    for i in 1..n {
        lo[i] = lo[i].min(lo[i - 1] + step(i - 1, i));
        hi[i] = hi[i].max(hi[i - 1] - step(i - 1, i));
    }
    for i in (0..n - 1).rev() {
        lo[i] = lo[i].min(lo[i + 1] + step(i + 1, i));
        hi[i] = hi[i].max(hi[i + 1] - step(i + 1, i));
    }
    // Then into the band the pinned ends allow: within `max_grade` of each
    // end by distance along the road. The band's edges obey the grade
    // themselves, so clamping into it keeps the profile obeying it too.
    let mut from_first = vec![0.0f32; n];
    for i in 1..n {
        from_first[i] = from_first[i - 1] + positions[i].distance(positions[i - 1]);
    }
    let total = from_first[n - 1];
    for i in 0..n {
        let (d0, d1) = (from_first[i], total - from_first[i]);
        let upper = (first + max_grade * d0).min(last + max_grade * d1);
        let lower = (first - max_grade * d0).max(last - max_grade * d1);
        let h = (lo[i] + hi[i]) * 0.5;
        heights[i] = if lower <= upper {
            h.clamp(lower, upper)
        } else {
            // The ends are too far apart in height for any profile to obey
            // the grade: split the difference.
            (lower + upper) * 0.5
        };
    }
    heights[0] = first;
    heights[n - 1] = last;
}

pub(super) fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The stamp weight at `distance` from the centreline under a road of
/// `half_width`: `1.0` out to the drivable edge, smoothstepping down to
/// `0.0` over `margin` beyond it - see [`embankment_margin_for`] for how
/// that margin is actually chosen.
pub(super) fn corridor_weight(distance: f32, half_width: f32, margin: f32) -> f32 {
    if distance <= half_width {
        1.0
    } else {
        1.0 - smoothstep((distance - half_width) / margin)
    }
}
