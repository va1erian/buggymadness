//! Side roads leaving the race circuit: their relaxed profile and stamp.

use super::*;
use crate::world::roads::GRADED;

/// Steepest a side road may climb, rise over run.
const SPUR_MAX_GRADE: f32 = 0.14;
/// How far a side road runs level with the circuit before easing into the
/// ground's own swells, in metres...
const SPUR_LEVEL: f32 = 12.0;
/// ...and over how far it eases, at each end.
const SPUR_EASE: f32 = 45.0;

/// The relaxed stations of a side road along `path` (a rough polyline from
/// the circuit outwards): fitted, held to the graded road's curvature, and
/// given a profile that leaves the circuit at `start_height`, rides the
/// blurred natural ground and - if it joins another road - arrives at
/// `end_height`.
pub(crate) fn spur_stations(
    terrain: &Terrain,
    path: &[Vec2],
    start_height: f32,
    end_height: Option<f32>,
) -> Vec<Station> {
    let mut xz = fit_and_resample(path, RESAMPLE_STEP);
    relax_curvature(&mut xz, GRADED.max_curvature);
    if xz.len() < 3 {
        return Vec::new();
    }
    let raw: Vec<f32> = xz
        .iter()
        .map(|p| terrain.natural_height(p.x, p.y))
        .collect();
    let blurred = smooth_along(&raw, 6, 3);
    let mut along = vec![0.0f32; xz.len()];
    for i in 1..xz.len() {
        along[i] = along[i - 1] + xz[i].distance(xz[i - 1]);
    }
    let total = *along.last().unwrap_or(&0.0);
    let mut heights: Vec<f32> = (0..xz.len())
        .map(|i| {
            let w = smoothstep((along[i] - SPUR_LEVEL) / SPUR_EASE);
            let mut h = start_height + (blurred[i] - start_height) * w;
            if let Some(end) = end_height {
                let w = smoothstep((total - along[i] - 4.0) / SPUR_EASE);
                h = end + (h - end) * w;
            }
            h
        })
        .collect();
    relax_grade(&mut heights, &xz, SPUR_MAX_GRADE);
    xz.into_iter()
        .zip(heights)
        .map(|(pos, height)| Station { pos, height })
        .collect()
}

/// Stamps a side road's stations into `overlay` as a graded dirt road, and
/// returns its cross-sections with their extents filled in.
pub(crate) fn stamp_spur(
    terrain: &Terrain,
    stations: &[Station],
    overlay: &mut Overlay,
) -> Vec<CrossSection> {
    let sections = cross_sections(stations);
    stamp_sections(terrain, sections, &GRADED, overlay, false, &[], &|_| {
        Pavement::Dirt
    })
}

/// Steepest a town street may climb, rise over run.
const STREET_MAX_GRADE: f32 = 0.2;

/// The relaxed stations of a town street along `path`, at the heights
/// `height` gives - one function for every street in a town, so two streets
/// that cross agree on the ground where they meet.
pub(crate) fn street_stations(path: &[Vec2], height: &dyn Fn(Vec2) -> f32) -> Vec<Station> {
    let xz = fit_and_resample(path, RESAMPLE_STEP);
    if xz.len() < 3 {
        return Vec::new();
    }
    let mut heights: Vec<f32> = xz.iter().map(|&p| height(p)).collect();
    relax_grade(&mut heights, &xz, STREET_MAX_GRADE);
    xz.into_iter()
        .zip(heights)
        .map(|(pos, height)| Station { pos, height })
        .collect()
}

/// Stamps a town street's stations into `overlay`, paved, and returns its
/// cross-sections with their extents filled in.
pub(crate) fn stamp_street(
    terrain: &Terrain,
    stations: &[Station],
    overlay: &mut Overlay,
) -> Vec<CrossSection> {
    let sections = cross_sections(stations);
    stamp_sections(terrain, sections, &GRADED, overlay, false, &[], &|_| {
        Pavement::Tarmac
    })
}
