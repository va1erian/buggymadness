//! Closed loops: the race circuit's centreline, cross-sections and stamp.

use super::*;
use crate::world::circuit::{DirtSectors, Zone};
use crate::world::structures::{Kind as StructureKind, Structure};

// ---------------------------------------------------------------------------
// Closed loops (the race circuit)
// ---------------------------------------------------------------------------

/// Box blur of a cyclic sequence, `passes` times over - three passes of a box
/// is close to a Gaussian.
pub(crate) fn smooth_cyclic(values: &[f32], radius: usize, passes: usize) -> Vec<f32> {
    let n = values.len();
    if n == 0 {
        return Vec::new();
    }
    let mut current = values.to_vec();
    let r = radius.min(n.saturating_sub(1) / 2) as isize;
    for _ in 0..passes {
        current = (0..n as isize)
            .map(|i| {
                (-r..=r)
                    .map(|k| current[(i + k).rem_euclid(n as isize) as usize])
                    .sum::<f32>()
                    / (2 * r + 1) as f32
            })
            .collect();
    }
    current
}

/// Catmull-Rom fit through a closed loop of control points, resampled at
/// as close to `step` as divides the loop evenly - so the last sample sits
/// exactly one step before the first and the loop has no short closing gap.
pub(crate) fn fit_closed(points: &[Vec2], step: f32) -> Vec<Vec2> {
    let n = points.len();
    let mut fine: Vec<Vec2> = Vec::with_capacity(n * SPLINE_SUBSTEPS + 1);
    for i in 0..n {
        let p0 = points[(i + n - 1) % n];
        let p1 = points[i];
        let p2 = points[(i + 1) % n];
        let p3 = points[(i + 2) % n];
        for s in 0..SPLINE_SUBSTEPS {
            fine.push(catmull_rom_point(
                p0,
                p1,
                p2,
                p3,
                s as f32 / SPLINE_SUBSTEPS as f32,
            ));
        }
    }
    fine.push(fine[0]);
    resample_closed(&fine, step)
}

/// Even resampling of a closed polyline whose last point repeats its first.
fn resample_closed(fine: &[Vec2], step: f32) -> Vec<Vec2> {
    let mut cumulative = vec![0.0f32];
    for pair in fine.windows(2) {
        let last = *cumulative.last().unwrap();
        cumulative.push(last + pair[0].distance(pair[1]));
    }
    let total = *cumulative.last().unwrap();
    let count = ((total / step).round() as usize).max(3);
    let spacing = total / count as f32;
    let mut out = Vec::with_capacity(count);
    let mut seg = 0;
    for k in 0..count {
        let s = k as f32 * spacing;
        while seg + 2 < cumulative.len() && cumulative[seg + 1] < s {
            seg += 1;
        }
        let span = (cumulative[seg + 1] - cumulative[seg]).max(1e-6);
        let t = ((s - cumulative[seg]) / span).clamp(0.0, 1.0);
        out.push(fine[seg].lerp(fine[seg + 1], t));
    }
    out
}

/// [`relax_curvature`], round a loop, with the bound read at each point -
/// a set piece's [`Zone`] lets its own corners turn tighter than the rest.
fn relax_curvature_closed(points: &mut [Vec2], max_curvature: &dyn Fn(Vec2) -> f32) {
    let n = points.len();
    if n < 4 {
        return;
    }
    for _ in 0..400 {
        let mut changed = false;
        for i in 0..n {
            let (a, b, c) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            let (len_ab, len_bc) = (a.distance(b), b.distance(c));
            if len_ab < 1e-3 || len_bc < 1e-3 {
                continue;
            }
            let curvature = turn_angle(a, b, c).abs() / ((len_ab + len_bc) * 0.5);
            if curvature > max_curvature(b) {
                points[i] = b + ((a + c) * 0.5 - b) * 0.35;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Holds a loop's height profile to `grades` (one bound per station; a step
/// between two takes the mean of theirs) exactly, cutting the hills
/// and filling the valleys in equal measure.
///
/// The lower envelope `lo[i] = min_j(h[j] + g * d(i, j))` is the highest
/// profile under the original that never climbs steeper than `g`; the upper
/// envelope `hi[i] = max_j(h[j] - g * d(i, j))` is the lowest one over it. Both
/// are `g`-Lipschitz along the loop by construction, so their average is too,
/// and it sits between them: half the cut, half the fill. Each envelope is a
/// min-plus sweep - two laps forward and two back cover every path round the
/// loop either way - so this is exact and linear in the station count. (An
/// earlier version clamped stations against their neighbours sweep after
/// sweep; on a long climb it had not converged after 400 sweeps and left
/// 16-18% ramps on a profile meant to stay under 10%.)
fn relax_grade_closed(heights: &mut [f32], positions: &[Vec2], grades: &[f32]) {
    let n = heights.len();
    if n < 3 {
        return;
    }
    let step =
        |i: usize, j: usize| (grades[i] + grades[j]) * 0.5 * positions[i].distance(positions[j]);
    let mut lo = heights.to_vec();
    let mut hi = heights.to_vec();
    for _ in 0..2 {
        for i in 0..n {
            let p = (i + n - 1) % n;
            lo[i] = lo[i].min(lo[p] + step(p, i));
            hi[i] = hi[i].max(hi[p] - step(p, i));
        }
    }
    for _ in 0..2 {
        for i in (0..n).rev() {
            let q = (i + 1) % n;
            lo[i] = lo[i].min(lo[q] + step(q, i));
            hi[i] = hi[i].max(hi[q] - step(q, i));
        }
    }
    for i in 0..n {
        heights[i] = (lo[i] + hi[i]) * 0.5;
    }
}

/// Steepest the race circuit may climb or fall, rise over run. Much gentler
/// than a graded road's limit: every climb is taken flat out, and a crest
/// at this grade still lets the buggy land on the road beyond it.
pub(crate) const CIRCUIT_MAX_GRADE: f32 = 0.10;
/// Radius, in stations, of the blur that takes the terrain's bumps out of
/// the circuit's height profile before the grade limit is applied.
const CIRCUIT_HEIGHT_BLUR: usize = 8;
/// Lowest the circuit may run relative to the water plane: it is carried
/// across water on a causeway rather than through it.
const CIRCUIT_ABOVE_WATER: f32 = 1.2;
/// Lowest the circuit may run over open water itself: high enough for the
/// bridge that carries it there (see [`crate::world::structures`]) to clear
/// the water under its deck.
const CIRCUIT_OVER_WATER: f32 = 3.2;

/// The race circuit's stations, round a closed loop: the planned polyline
/// fitted with a closed spline, held to `profile`'s curvature, and given a
/// smooth height profile - the terrain's own height blurred along the loop
/// and then held to [`CIRCUIT_MAX_GRADE`]. Rotated so the loop starts on its
/// straightest stretch, where the seam between the last section and the
/// first is least visible. The last station does not repeat the first.
pub(crate) fn circuit_stations(
    terrain: &Terrain,
    loop_points: &[Vec2],
    profile: &RoadProfile,
    zones: &[Zone],
) -> Vec<Station> {
    // Under a cave's massif, the ground it was raised on: the road holds
    // its line through it, and the massif is bored.
    let features = terrain.circuit_features();
    let ground = |p: Vec2| {
        terrain.height(p.x, p.y) - crate::world::circuit::features::bore_lift(features, p)
    };
    stations_over(terrain, loop_points, profile, zones, &ground)
}

/// [`circuit_stations`] over the ground `ground` gives, rather than the
/// terrain's own: what the set pieces' planning asks before the landforms
/// it plans are raised.
pub(crate) fn stations_over(
    terrain: &Terrain,
    loop_points: &[Vec2],
    profile: &RoadProfile,
    zones: &[Zone],
    ground: &dyn Fn(Vec2) -> f32,
) -> Vec<Station> {
    let limit = |p: Vec2| {
        zones
            .iter()
            .filter(|z| z.contains(p, 0.0))
            .map(|z| z.max_curvature)
            .fold(profile.max_curvature, f32::max)
    };
    let mut xz = fit_closed(loop_points, RESAMPLE_STEP);
    relax_curvature_closed(&mut xz, &limit);
    // Relaxation drifts spacing; even it out again and re-check.
    let mut ring = xz.clone();
    ring.push(xz[0]);
    xz = resample_closed(&ring, RESAMPLE_STEP);
    relax_curvature_closed(&mut xz, &limit);

    let water = crate::config::WATER_LEVEL;
    let raw: Vec<f32> = xz
        .iter()
        .map(|p| {
            let ground = ground(*p);
            let floor = if ground < water {
                water + CIRCUIT_OVER_WATER
            } else {
                water + CIRCUIT_ABOVE_WATER
            };
            ground.max(floor)
        })
        .collect();
    // How much each station belongs to a set piece: one keeps more of the
    // ground's own shape (a corkscrew's drop, a switchback's climb) and may
    // be steeper than the rest of the lap.
    let belonging: Vec<Option<(f32, &Zone)>> = xz
        .iter()
        .map(|&p| {
            zones
                .iter()
                .map(|z| (z.weight(p, ZONE_FADE), z))
                .filter(|(w, _)| *w > 0.0)
                .max_by(|a, b| a.0.total_cmp(&b.0))
        })
        .collect();
    let mut heights = smooth_cyclic(&raw, CIRCUIT_HEIGHT_BLUR, 3);
    let blurs: std::collections::BTreeSet<usize> = zones.iter().map(|z| z.blur).collect();
    for blur in blurs {
        let sharper = smooth_cyclic(&raw, blur, 3);
        for (i, b) in belonging.iter().enumerate() {
            if let Some((w, z)) = b {
                if z.blur == blur {
                    heights[i] += (sharper[i] - heights[i]) * w;
                }
            }
        }
    }
    let grades: Vec<f32> = belonging
        .iter()
        .map(|b| match b {
            Some((w, z)) => CIRCUIT_MAX_GRADE + (z.max_grade - CIRCUIT_MAX_GRADE).max(0.0) * w,
            None => CIRCUIT_MAX_GRADE,
        })
        .collect();
    relax_grade_closed(&mut heights, &xz, &grades);
    // A light second blur rounds off the kinks the grade limit leaves at the
    // top and bottom of each climb, then the limit again: the blur averages
    // by station, not by distance, and stations bunch up a little on bends.
    // Every height stays at or above the water floor throughout: the raw
    // profile does, and blurs and both envelopes never undershoot it.
    heights = smooth_cyclic(&heights, 2, 2);
    relax_grade_closed(&mut heights, &xz, &grades);
    // Over a river the road keeps its height on a cone of its own, put on
    // last: a crossing is a few stations wide, and the blurs would have
    // taken it down.
    let crossings = river_crossings(terrain, &xz);
    hold_over_rivers(&mut heights, &crossings);

    // Start on the straightest stretch well clear of every set piece and
    // town.
    let n = xz.len();
    let turn_at = |i: usize| turn_angle(xz[(i + n - 1) % n], xz[i], xz[(i + 1) % n]).abs();
    let window = 6;
    let bend = |c: usize| {
        (0..=2 * window)
            .map(|k| turn_at((c + n + k - window) % n))
            .sum::<f32>()
    };
    let straightest = |candidates: &mut dyn Iterator<Item = usize>| {
        candidates.min_by(|&a, &b| bend(a).total_cmp(&bend(b)).then(a.cmp(&b)))
    };
    let clear = |i: usize| {
        zones.iter().all(|z| !z.contains(xz[i], START_CLEAR))
            && crossings
                .iter()
                .all(|c| xz[c.first].distance(xz[i]) > START_CLEAR)
    };
    // Failing that, at least outside them all: a town straddling the start
    // would have its main street split across the seam.
    let start = straightest(&mut (0..n).filter(|&i| clear(i)))
        .or_else(|| {
            straightest(&mut (0..n).filter(|&i| zones.iter().all(|z| !z.contains(xz[i], 30.0))))
        })
        .or_else(|| straightest(&mut (0..n)))
        .unwrap_or(0);
    (0..n)
        .map(|k| {
            let i = (start + k) % n;
            Station {
                pos: xz[i],
                height: heights[i],
            }
        })
        .collect()
}

/// How far past a set piece's zone its sharper height profile and grade
/// allowance fade out, in metres.
const ZONE_FADE: f32 = 40.0;
/// How far the start line keeps from a set piece or a town, in metres.
const START_CLEAR: f32 = 150.0;

/// [`cross_sections`] for a closed loop of stations: the spline wraps, the
/// sections are evenly spaced all the way round, and the last section is an
/// exact copy of the first, so a ribbon built from them closes with no seam.
pub(crate) fn cross_sections_closed(stations: &[Station]) -> Vec<CrossSection> {
    let n = stations.len();
    if n < 4 {
        return Vec::new();
    }
    let mut fine: Vec<(Vec2, f32)> = Vec::with_capacity(n * SPLINE_SUBSTEPS + 1);
    for i in 0..n {
        let (p0, p1, p2, p3) = (
            &stations[(i + n - 1) % n],
            &stations[i],
            &stations[(i + 1) % n],
            &stations[(i + 2) % n],
        );
        for step in 0..SPLINE_SUBSTEPS {
            let t = step as f32 / SPLINE_SUBSTEPS as f32;
            fine.push((
                catmull_rom_point(p0.pos, p1.pos, p2.pos, p3.pos, t),
                catmull_rom(p0.height, p1.height, p2.height, p3.height, t),
            ));
        }
    }
    fine.push(fine[0]);

    let mut cumulative = vec![0.0f32];
    for pair in fine.windows(2) {
        let last = *cumulative.last().unwrap();
        cumulative.push(last + pair[0].0.distance(pair[1].0));
    }
    let total = *cumulative.last().unwrap();
    let count = ((total / CROSS_SECTION_STEP).round() as usize).max(4);
    let spacing = total / count as f32;
    let mut samples: Vec<(Vec2, f32)> = Vec::with_capacity(count);
    let mut seg = 0;
    for k in 0..count {
        let s = k as f32 * spacing;
        while seg + 2 < cumulative.len() && cumulative[seg + 1] < s {
            seg += 1;
        }
        let span = (cumulative[seg + 1] - cumulative[seg]).max(1e-6);
        let t = ((s - cumulative[seg]) / span).clamp(0.0, 1.0);
        let (a, ha) = fine[seg];
        let (b, hb) = fine[seg + 1];
        samples.push((a.lerp(b, t), ha + (hb - ha) * t));
    }

    let mut sections: Vec<CrossSection> = (0..count)
        .map(|i| {
            let ahead = samples[(i + 1) % count].0;
            let behind = samples[(i + count - 1) % count].0;
            CrossSection {
                pos: samples[i].0,
                height: samples[i].1,
                normal: (ahead - behind).normalize_or_zero().perp(),
                extent: 0.0,
            }
        })
        .collect();
    sections.push(sections[0]);
    sections
}

/// Picks the arc-length spans of a circuit, from its unstamped
/// cross-sections, that must stay tarmac - see [`stamp_circuit`].
pub(crate) type KeepPaved<'a> = dyn FnMut(&[CrossSection]) -> Vec<(f32, f32)> + 'a;

/// Stamps the race circuit into `overlay`; see [`circuit_stations`] and
/// [`cross_sections_closed`]. The returned stations and sections both end
/// with a copy of their first entry, closing the loop. The circuit is
/// tarmac but for its seeded dirt sectors, which come back with it, and
/// carried through hills and over valleys and water on the tunnels and
/// bridges [`crate::world::structures::plan`] finds for it, which come back
/// too.
///
/// `keep_paved` sees the circuit's cross-sections before they are stamped and
/// returns the arc-length spans that must stay tarmac whatever the dirt
/// sectors say - the main streets of the towns sited along it. No structure
/// is built in one either.
pub(crate) fn stamp_circuit(
    terrain: &Terrain,
    loop_points: &[Vec2],
    zones: &[Zone],
    profile: &RoadProfile,
    overlay: &mut Overlay,
    keep_paved: &mut KeepPaved,
) -> (EdgeSurface, DirtSectors, Vec<Structure>) {
    let stations = circuit_stations(terrain, loop_points, profile, zones);
    let sections = cross_sections_closed(&stations);
    let mut positions: Vec<Vec2> = stations.iter().map(|s| s.pos).collect();
    if let Some(&first) = positions.first() {
        positions.push(first);
    }
    let along = crate::world::settlements::arc_lengths(&sections);
    let length = along.last().copied().unwrap_or(0.0);
    let mut towns = keep_paved(&sections);
    // The set pieces are paved and carry no tunnel or bridge either - but
    // for a cave, which is one.
    let caves: Vec<Zone> = terrain
        .circuit_features()
        .iter()
        .filter(|f| f.cave.is_some())
        .map(|f| f.zone)
        .collect();
    let plain: Vec<Zone> = zones
        .iter()
        .filter(|z| !caves.contains(z))
        .copied()
        .collect();
    towns.extend(zone_spans(&sections, &along, &plain));
    // The crossings the stations were held over as jumps, not bridges.
    let ring: Vec<Vec2> = stations.iter().map(|s| s.pos).collect();
    let jump_sites: Vec<Vec2> = river_crossings(terrain, &ring)
        .iter()
        .filter(|c| c.jumpable)
        .map(|c| ring[c.first])
        .collect();
    let planned = crate::world::structures::plan(terrain, &sections, &towns, &jump_sites);
    let jumps: Vec<(usize, usize)> = planned
        .iter()
        .filter(|(kind, _, _)| *kind == StructureKind::Jump)
        .map(|&(_, first, last)| (first, last))
        .collect();
    let river_bridges: Vec<(usize, usize)> = planned
        .iter()
        .filter(|(kind, _, _)| matches!(kind, StructureKind::Bridge { .. }))
        .map(|&(_, first, last)| (first, last))
        .collect();
    let mut sections = sections;
    hold_bridges_over_rivers(terrain, &mut sections, &river_bridges);
    build_ramps(&mut sections, &jumps);
    // A structure is paved, with a little approach either side.
    let mut paved = towns;
    let mut held: Vec<Option<u8>> = vec![None; sections.len()];
    for &(kind, first, last) in &planned {
        paved.push((along[first] - 30.0, along[last] + 30.0));
        let earthwork = match kind {
            StructureKind::Tunnel => ROAD_CUT,
            StructureKind::Bridge { .. } => ROAD_BRIDGE,
            StructureKind::Jump => ROAD_GAP,
        };
        for slot in &mut held[first..=last] {
            *slot = Some(earthwork);
        }
    }
    let dirt = DirtSectors::generate(terrain.seed, length).clear_of(&paved);
    let sections = stamp_sections(terrain, sections, profile, overlay, true, &held, &|s| {
        dirt.pavement_at(s)
    });
    let mut structures: Vec<Structure> = planned
        .into_iter()
        .map(|(kind, first, last)| Structure::new(kind, &sections, first, last))
        .collect();
    crate::world::caves::bore_tunnels(terrain, &mut structures, overlay);
    (
        EdgeSurface {
            stations: positions,
            sections,
        },
        dirt,
        structures,
    )
}

/// The arc-length spans of `sections` that run through any of `zones`, a
/// little past either side.
fn zone_spans(sections: &[CrossSection], along: &[f32], zones: &[Zone]) -> Vec<(f32, f32)> {
    let mut spans = Vec::new();
    for zone in zones {
        let mut run: Option<(f32, f32)> = None;
        for (section, &s) in sections.iter().zip(along) {
            if zone.contains(section.pos, 10.0) {
                run = Some(run.map_or((s, s), |(a, _)| (a, s)));
            } else if let Some(r) = run.take() {
                spans.push(r);
            }
        }
        spans.extend(run);
    }
    spans
}
