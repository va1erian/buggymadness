//! Scoring and choosing settlement anchor sites along the roads.

use super::*;

/// A candidate settlement site: a point along a road edge, the road's own
/// tangent direction there (which fixes the settlement's grid
/// orientation), and how good a site it looks like.
pub(super) struct Candidate {
    pub(super) pos: Vec2,
    pub(super) tangent: Vec2,
    score: f32,
}

/// Walks `points` at a fixed arc-length `step`, returning each station's
/// position and the unit tangent of the segment it fell on - the same
/// fixed-step marching [`crate::world::road_geometry`]'s corridor stamp
/// uses, carrying leftover distance across segment boundaries so the
/// spacing stays uniform along the whole polyline, not just within one
/// segment.
fn march_polyline(points: &[Vec2], step: f32) -> Vec<(Vec2, Vec2)> {
    let mut out = Vec::new();
    let mut carry = 0.0f32;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let seg_len = a.distance(b);
        if seg_len < 1e-4 {
            continue;
        }
        let dir = (b - a) / seg_len;
        let mut t = step - carry;
        while t < seg_len {
            out.push((a + dir * t, dir));
            t += step;
        }
        carry = seg_len - (t - step);
    }
    out
}

/// How close `pos` is to open water, from `0.0` (nothing within
/// [`WATER_SEARCH_RADII`]'s outermost ring) to `1.0` (water within the
/// innermost one).
fn water_proximity(terrain: &Terrain, pos: Vec2) -> f32 {
    for (ring, &radius) in WATER_SEARCH_RADII.iter().enumerate() {
        for direction in WATER_SEARCH_DIRECTIONS {
            let probe = pos + direction * radius;
            if terrain.is_underwater(probe.x, probe.y) {
                return 1.0 - ring as f32 / WATER_SEARCH_RADII.len() as f32;
            }
        }
    }
    0.0
}

/// How habitable the biome under `pos` is, from `0.0` (fully alpine or
/// dune) to `1.0` (neither) - a real settlement avoids bare mountain rock
/// and true desert alike, and everything else on the archetype table is
/// fair game.
fn habitability(terrain: &Terrain, pos: Vec2) -> f32 {
    let biome = terrain.field().biome();
    let harsh = biome
        .sample_archetype_weight(biomes::ALPINE as u8, pos.x, pos.y)
        .unwrap_or(0.0)
        + biome
            .sample_archetype_weight(biomes::DUNE as u8, pos.x, pos.y)
            .unwrap_or(0.0);
    (1.0 - harsh).clamp(0.0, 1.0)
}

/// Scores one candidate anchor point, or `None` if it's disqualified
/// outright (underwater, or hopelessly steep).
fn score_site(terrain: &Terrain, pos: Vec2) -> Option<f32> {
    if terrain.is_underwater(pos.x, pos.y) {
        return None;
    }
    let steepness = terrain.steepness(pos.x, pos.y);
    if steepness > FLAT_STEEPNESS_CAP * 2.0 {
        return None;
    }
    let flatness = (1.0 - steepness / FLAT_STEEPNESS_CAP).clamp(0.0, 1.0);
    let water = water_proximity(terrain, pos);
    let habitable = habitability(terrain, pos);
    Some(flatness * 2.0 + water + habitable * 1.5)
}

/// Every scoreable station along `network`'s own edges, in their fixed
/// order.
pub(super) fn gather_candidates(terrain: &Terrain, network: &RoadNetwork) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for edge in &network.edges {
        for (pos, tangent) in march_polyline(&edge.polyline, CANDIDATE_STEP) {
            if let Some(score) = score_site(terrain, pos) {
                candidates.push(Candidate {
                    pos,
                    tangent,
                    score,
                });
            }
        }
    }
    candidates
}

/// Greedily keeps the highest-scoring, well-spaced subset of `candidates` -
/// see the module doc's "Site selection" section for why this (rather than
/// a true Poisson-disc sampler) is the right amount of machinery here.
pub(super) fn select_anchors(mut candidates: Vec<Candidate>) -> Vec<Candidate> {
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut chosen: Vec<Candidate> = Vec::new();
    for candidate in candidates {
        if chosen.len() >= MAX_SETTLEMENTS {
            break;
        }
        if chosen
            .iter()
            .all(|kept| kept.pos.distance(candidate.pos) >= MIN_SETTLEMENT_SPACING)
        {
            chosen.push(candidate);
        }
    }
    chosen
}
