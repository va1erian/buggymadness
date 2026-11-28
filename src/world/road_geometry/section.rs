//! Cross-sections of the carriageway and strip coordinates within them.

use super::*;

/// How far past the drivable half-width the stamp stays at full weight - see
/// [`stamp_edge`].
pub(crate) const SHOULDER: f32 = 0.75;

/// One cross-section of a road: where its centre is, the height of the
/// carriageway across the whole of it, and the unit vector it runs along
/// (perpendicular to the road).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CrossSection {
    pub(crate) pos: Vec2,
    pub(crate) height: f32,
    pub(crate) normal: Vec2,
    /// How far from the centre, across the road, the stamp's weight reaches
    /// zero: the drivable half-width, the shoulder and the embankment
    /// margin. Filled in by [`stamp_edge`]; zero from [`cross_sections`]
    /// alone. The ribbon mesh tessellates out to here.
    pub(crate) extent: f32,
}

/// The smooth road surface for one edge: a Catmull-Rom curve through the
/// relaxed stations - height included, so the longitudinal profile is as
/// smooth as the plan - resampled every [`CROSS_SECTION_STEP`] metres of arc
/// length, with a normal at each sample from the central difference of its
/// neighbours (one-sided at the ends).
pub(crate) fn cross_sections(stations: &[Station]) -> Vec<CrossSection> {
    if stations.len() < 2 {
        return Vec::new();
    }
    let mut fine: Vec<(Vec2, f32)> = Vec::with_capacity(stations.len() * SPLINE_SUBSTEPS);
    if stations.len() == 2 {
        fine.extend(stations.iter().map(|s| (s.pos, s.height)));
    } else {
        let last = stations.len() - 1;
        for i in 0..last {
            let (p0, p1, p2, p3) = (
                &stations[i.saturating_sub(1)],
                &stations[i],
                &stations[i + 1],
                &stations[(i + 2).min(last)],
            );
            for step in 0..SPLINE_SUBSTEPS {
                let t = step as f32 / SPLINE_SUBSTEPS as f32;
                fine.push((
                    catmull_rom_point(p0.pos, p1.pos, p2.pos, p3.pos, t),
                    catmull_rom(p0.height, p1.height, p2.height, p3.height, t),
                ));
            }
        }
        fine.push((stations[last].pos, stations[last].height));
    }

    // Resample by arc length, interpolating height alongside position.
    let mut samples: Vec<(Vec2, f32)> = vec![fine[0]];
    let mut carry = 0.0f32;
    for pair in fine.windows(2) {
        let ((a, ha), (b, hb)) = (pair[0], pair[1]);
        let len = a.distance(b);
        if len < 1e-6 {
            continue;
        }
        let mut t = CROSS_SECTION_STEP - carry;
        while t < len {
            let f = t / len;
            samples.push((a + (b - a) * f, ha + (hb - ha) * f));
            t += CROSS_SECTION_STEP;
        }
        carry = len - (t - CROSS_SECTION_STEP);
    }
    let end = *fine.last().unwrap();
    if samples
        .last()
        .is_none_or(|&(p, _)| p.distance(end.0) > CROSS_SECTION_STEP * 0.25)
    {
        samples.push(end);
    } else if let Some(last) = samples.last_mut() {
        // A last sample within a quarter step of the true end is the end.
        *last = end;
    }

    let n = samples.len();
    (0..n)
        .map(|i| {
            let ahead = samples[(i + 1).min(n - 1)].0;
            let behind = samples[i.saturating_sub(1)].0;
            CrossSection {
                pos: samples[i].0,
                height: samples[i].1,
                normal: (ahead - behind).normalize_or_zero().perp(),
                extent: 0.0,
            }
        })
        .collect()
}

/// Where a point falls in the strip between two consecutive cross-sections:
/// `t` along it (0 at the first, 1 at the second) and `lateral`, the signed
/// distance across it. Solves
/// `p = lerp(P0, P1, t) + lateral * lerp(N0, N1, t)` - the point lying on
/// the transverse line interpolated to `t` - so two consecutive strips share
/// their boundary section exactly, and a height written as `lerp(h0, h1, t)`
/// is continuous across every joint and constant across every section.
pub(super) fn strip_coordinates(p: Vec2, a: &CrossSection, b: &CrossSection) -> Option<(f32, f32)> {
    let q = p - a.pos;
    let d = b.pos - a.pos;
    let dn = b.normal - a.normal;
    // cross(q - t d, n0 + t dn) = 0, a quadratic in t.
    let qa = -d.perp_dot(dn);
    let qb = q.perp_dot(dn) - d.perp_dot(a.normal);
    let qc = q.perp_dot(a.normal);
    // A nearly straight strip makes `qa` tiny, where the textbook
    // `(-b +- sqrt(disc)) / 2a` cancels catastrophically in `f32` and loses
    // the root entirely - so use the stable form, `q = -(b + sign(b) sqrt)/2`
    // with roots `q / a` and `c / q`.
    let mut roots = [f32::NAN; 2];
    let disc = qb * qb - 4.0 * qa * qc;
    if disc >= 0.0 {
        let q = -0.5 * (qb + qb.signum() * disc.sqrt());
        if qa != 0.0 {
            roots[0] = q / qa;
        }
        if q != 0.0 {
            roots[1] = qc / q;
        }
    }
    let mut best: Option<(f32, f32)> = None;
    for t in roots {
        // A hair of slack so a cell exactly on the boundary between two
        // strips is claimed by both, never by neither.
        if !(-1e-4..=1.0 + 1e-4).contains(&t) {
            continue;
        }
        let t = t.clamp(0.0, 1.0);
        let normal = a.normal + dn * t;
        let lateral = (q - d * t).dot(normal) / normal.length_squared().max(1e-9);
        if best.is_none_or(|(_, l)| lateral.abs() < l.abs()) {
            best = Some((t, lateral));
        }
    }
    best
}
