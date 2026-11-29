//! Choosing the stretches of the circuit the settlements line.

use super::*;

/// Arc length kept clear of settlements after the circuit's first
/// cross-section - the start grid, the grandstand and the run to the first
/// corner - and before the loop closes, the run to the finish.
const CLEAR_AFTER_START: f32 = 220.0;
const CLEAR_BEFORE_START: f32 = 160.0;
/// Open road kept between two settlements, at least, in metres.
const GAP: f32 = 260.0;
/// Spacing of candidate window centres and of the samples inside one.
const STEP: f32 = 10.0;
/// The most settlements one lap gets.
const MAX_SETTLEMENTS: usize = 3;
/// Scores below which a window is not worth a settlement of that kind.
const MIN_SCORE: [(Kind, f32); 3] = [(Kind::City, 2.5), (Kind::Town, 1.5), (Kind::Village, 0.0)];

/// How good a stretch from `lo` to `hi` (indices into `sections`) is for a
/// settlement reaching `reach` metres either side, higher is better, or
/// `None` if it cannot have one at all.
fn score_window(
    terrain: &Terrain,
    sections: &[CrossSection],
    s: &[f32],
    lo: usize,
    hi: usize,
    reach: f32,
) -> Option<f32> {
    let offsets = [PAVEMENT + 3.0, reach * 0.5 + 8.0, reach];
    let (mut samples, mut wet, mut steep, mut rise) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut sharpest, mut turning): (f32, f32) = (0.0, 0.0);
    let (mut habitable, mut stations) = (0.0, 0.0f32);
    let mut i = lo;
    while i <= hi {
        let section = &sections[i];
        // How fast the road turns here, from the normals either side.
        let back = index_at(s, s[i] - STEP);
        let ahead = index_at(s, s[i] + STEP);
        let turn = sections[back]
            .normal
            .dot(sections[ahead].normal)
            .clamp(-1.0, 1.0)
            .acos()
            / (s[ahead] - s[back]).max(1.0);
        sharpest = sharpest.max(turn);
        turning += turn;
        habitable += habitability(terrain, section.pos);
        stations += 1.0;
        for side in [-1.0f32, 1.0] {
            for offset in offsets {
                let p = section.pos + section.normal * side * offset;
                samples += 1.0;
                if terrain.is_underwater(p.x, p.y) {
                    wet += 1.0;
                    continue;
                }
                steep += terrain.steepness(p.x, p.y);
                rise += (terrain.height(p.x, p.y) - section.height).abs();
            }
        }
        i = index_at(s, s[i] + STEP).max(i + 1);
    }
    let dry = (samples - wet).max(1.0);
    let (wet, steep, rise) = (wet / samples.max(1.0), steep / dry, rise / dry);
    let habitable = habitable / stations.max(1.0);
    let turning = turning / stations.max(1.0);
    if wet > 0.15 || rise > 10.0 {
        return None;
    }
    Some(
        10.0 - steep * 20.0 - rise * 0.6 - turning * 200.0 - sharpest * 60.0 - wet * 30.0
            + habitable * 2.0,
    )
}

/// The index of the cross-section at arc length `target`, clamped to the
/// ends - `s` is increasing.
pub(super) fn index_at(s: &[f32], target: f32) -> usize {
    match s.binary_search_by(|v| v.total_cmp(&target)) {
        Ok(i) => i,
        Err(i) => i.min(s.len().saturating_sub(1)),
    }
}

/// Picks the stretches of the circuit `sections` (a closed loop, before
/// stamping) that get a settlement, in lap order.
pub(crate) fn site(terrain: &Terrain, sections: &[CrossSection]) -> Vec<Site> {
    let s = arc_lengths(sections);
    let Some(&length) = s.last() else {
        return Vec::new();
    };
    let mut rng = Rng::new(terrain.seed ^ 0x70E7_5EED_0000_0035);
    let mut chosen: Vec<Site> = Vec::new();
    let order = [Kind::City, Kind::Town, Kind::Village, Kind::Village];
    for kind in order {
        if chosen.len() >= MAX_SETTLEMENTS {
            break;
        }
        // One city at most, one town at most.
        if kind != Kind::Village && chosen.iter().any(|c| c.kind == kind) {
            continue;
        }
        let half = kind.half_span();
        let min_score = MIN_SCORE
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or(f32::INFINITY, |(_, m)| *m);
        let mut best: Option<(f32, f32)> = None;
        let mut centre = CLEAR_AFTER_START + half;
        while centre + half <= length - CLEAR_BEFORE_START {
            let (from, to) = (centre - half, centre + half);
            let clear = chosen
                .iter()
                .all(|c| to + GAP <= c.span.0 || from >= c.span.1 + GAP);
            if clear {
                let (lo, hi) = (index_at(&s, from), index_at(&s, to));
                if let Some(score) = score_window(terrain, sections, &s, lo, hi, kind.reach()) {
                    if score >= min_score && best.is_none_or(|(b, _)| score > b) {
                        best = Some((score, centre));
                    }
                }
            }
            centre += STEP;
        }
        if let Some((_, centre)) = best {
            let mut name = town_name(&mut rng, kind);
            while chosen.iter().any(|c| c.name == name) {
                name = town_name(&mut rng, kind);
            }
            chosen.push(Site {
                kind,
                name,
                span: (centre - half, centre + half),
            });
        }
    }
    chosen.sort_by(|a, b| a.span.0.total_cmp(&b.span.0));
    chosen
}
