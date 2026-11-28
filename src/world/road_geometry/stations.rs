//! Relaxed centreline stations for one open road edge.

use super::*;

/// One relaxed centreline station: a position and the height the corridor
/// stamp should blend towards there.
#[derive(Clone)]
pub(crate) struct Station {
    pub(crate) pos: Vec2,
    pub(crate) height: f32,
}

/// Drops any interior point that doubles the path back on itself.
///
/// The edge's fixed end point can land behind the last station the spacing
/// filter kept ([`drop_near_duplicate_stations`]), leaving a hook a few
/// metres long. That is harmless to a naive stamp, but a road surface built
/// from cross-sections (see [`cross_sections`]) folds over itself there and
/// leaves a hole where the two halves disagree. No real road turns that
/// sharply at a station - curvature is bounded well under it - so such a tip
/// is removed, the two end points always kept.
fn drop_cusps(points: &mut Vec<Vec2>) {
    while let Some(i) = (1..points.len().saturating_sub(1))
        .find(|&i| (points[i] - points[i - 1]).dot(points[i + 1] - points[i]) < 0.0)
    {
        points.remove(i);
    }
}

/// Fits, relaxes and returns the final centreline for one edge - the
/// shared pipeline [`stamp_edge`] and this module's tests both need,
/// without either duplicating the fit/relax steps or `stamp_edge` needing
/// to return its intermediate stations just so a test can inspect them.
pub(crate) fn relaxed_centreline(
    terrain: &Terrain,
    edge: &RoadEdge,
    profile: &RoadProfile,
) -> Vec<Station> {
    let mut xz = fit_and_resample(&edge.polyline, RESAMPLE_STEP);
    relax_curvature(&mut xz, profile.max_curvature);
    drop_near_duplicate_stations(&mut xz);
    drop_cusps(&mut xz);

    let raw: Vec<f32> = xz.iter().map(|p| terrain.height(p.x, p.y)).collect();
    // Blur the ground's height along the road before limiting the grade, as
    // the race circuit does, so the road rides the country's swells but not
    // its bumps. The ends stay at the ground's own height - another edge
    // meets each there - easing into the blur over the first stretch.
    let blurred = smooth_along(&raw, NETWORK_HEIGHT_BLUR, 3);
    let mut along = vec![0.0f32; xz.len()];
    for i in 1..xz.len() {
        along[i] = along[i - 1] + xz[i].distance(xz[i - 1]);
    }
    let total = *along.last().unwrap_or(&0.0);
    let mut heights: Vec<f32> = (0..xz.len())
        .map(|i| {
            let from_end = along[i].min(total - along[i]);
            let w = smoothstep((from_end / END_EASE).clamp(0.0, 1.0));
            raw[i] + (blurred[i] - raw[i]) * w
        })
        .collect();
    relax_grade(&mut heights, &xz, profile.max_grade.min(NETWORK_MAX_GRADE));

    xz.into_iter()
        .zip(heights)
        .map(|(pos, height)| Station { pos, height })
        .collect()
}

/// Radius, in stations, of the blur taken along a network road's height
/// before its grade is limited.
const NETWORK_HEIGHT_BLUR: usize = 6;
/// Distance over which a network road's profile eases from the ground's own
/// height at a junction into the blurred one, in metres.
const END_EASE: f32 = 40.0;
/// Steepest a built network road may climb, rise over run - gentler than
/// the routing limit, since cut and fill can take up the difference.
pub(crate) const NETWORK_MAX_GRADE: f32 = 0.2;

/// Shortest gap [`drop_near_duplicate_stations`] leaves between two
/// consecutive stations, in metres.
const MIN_STATION_SPACING: f32 = 2.5;

/// Drops any station [`relax_curvature`] pulled close enough to its
/// predecessor to be functionally a duplicate, always keeping the first
/// and last (the two fixed site endpoints).
///
/// Pulling a point towards its neighbours' chord, repeated, can bunch
/// several consecutive stations within a few tens of centimetres of each
/// other on a sharply-curved stretch - harmless to the curve's own shape
/// (they were already nearly coincident) but a real problem one step
/// later: [`relax_grade`] costs a segment's grade as `rise / run`, and a
/// real terrain height difference of even a few tens of centimetres over a
/// run that short reads as an enormous, spurious grade - not because the
/// road is actually that steep, but because the discretisation briefly
/// collapsed to almost a single point. Removing the near-duplicate before
/// grade relaxation ever runs is what keeps that from happening, rather
/// than asking grade relaxation to somehow "smooth" a division that was
/// never physically meaningful to begin with.
fn drop_near_duplicate_stations(points: &mut Vec<Vec2>) {
    if points.len() < 3 {
        return;
    }
    let last = *points.last().unwrap();
    let mut kept = Vec::with_capacity(points.len());
    kept.push(points[0]);
    for &p in &points[1..points.len() - 1] {
        // Far enough from both the last *kept* station and the fixed final
        // endpoint - the latter is what stops a short final segment from
        // sneaking in the other way, via a station that was fine relative
        // to its predecessor but ended up close to the finish line itself.
        if p.distance(*kept.last().unwrap()) >= MIN_STATION_SPACING
            && p.distance(last) >= MIN_STATION_SPACING
        {
            kept.push(p);
        }
    }
    kept.push(last);
    *points = kept;
}

/// Spacing, in metres, of the cross-sections the road surface is built from:
/// the stamp and the chunk mesher's ribbon (`crate::ribbon`) both work from
/// the same rows, so what is drawn is what is driven on.
pub(crate) const CROSS_SECTION_STEP: f32 = 2.0;

/// Cross-sections either side over which the embankment margin is averaged
/// (a box blur, applied [`stamp_edge`]'s few times over) - about 12 m of road.
pub(super) const MARGIN_BLUR_RADIUS: usize = 6;

/// `values` box-blurred `passes` times with a window of `radius` samples each
/// side, clamped at the ends - which approaches a Gaussian and never
/// overshoots, so a margin can neither shrink below its neighbours' range nor
/// grow past it.
pub(super) fn smooth_along(values: &[f32], radius: usize, passes: usize) -> Vec<f32> {
    let mut current = values.to_vec();
    for _ in 0..passes {
        let n = current.len();
        current = (0..n)
            .map(|i| {
                let lo = i.saturating_sub(radius);
                let hi = (i + radius).min(n - 1);
                current[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32
            })
            .collect();
    }
    current
}
