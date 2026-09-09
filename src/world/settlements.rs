//! Settlement layout: siting, street graph, blocks and parcels.
//!
//! A settlement grows outward from a point on an existing road
//! ([`crate::world::roads::RoadNetwork`]) the way a real town grows from the
//! highway that reaches it, rather than being dropped somewhere independent
//! of the network and connected up afterward. This module answers "where
//! does a settlement go, and what does its street grid, its blocks and its
//! building lots look like" - purely as data. It never touches
//! [`crate::world::WorldField::overlay`] or builds a mesh: turning a
//! [`Block`]'s footprint into levelled pads and retaining walls is #36's
//! job, and turning a [`Parcel`]'s footprint into an actual building is
//! #35's - the same "this pass only answers where, not what" split
//! [`crate::world::roads`] and [`crate::world::road_geometry`] already
//! settled between them.
//!
//! # Site selection
//!
//! [`gather_candidates`] marches every road edge's polyline at a fixed
//! step, scoring each point on flatness, closeness to water and how
//! habitable the biome underneath it is (`crate::world::biomes::ALPINE`
//! and `DUNE` penalised - bare rock and true desert, the two archetypes a
//! real settlement avoids). [`select_anchors`] then keeps the
//! highest-scoring, well-spaced subset - a greedy Poisson-disc pick, the
//! same pattern [`crate::world::roads::select_sites`] already uses for its
//! own candidates, rather than a proper Poisson-disc sampler: greedy
//! selection from a pre-scored, pre-sorted candidate list is deterministic,
//! simple, and good enough when "well spaced" only needs a soft minimum
//! distance, not a provably-optimal packing.
//!
//! # Street graph and blocks
//!
//! Rather than growing an organic branching graph node by node (the full
//! Parish & Müller (2001) L-system this issue's own reference names), a
//! settlement here is a small, regular grid of blocks aligned to the
//! road's own tangent at the anchor - "snapped branch angles" taken
//! literally, at exactly 90 degrees, and "short cycles closed" for free
//! since every block is already a closed rectangle by construction rather
//! than something a cycle-detection pass has to find in a freeform graph.
//! The full organic algorithm is genuinely overkill at this scale (a
//! handful of blocks around one road anchor) the way the issue's own
//! parenthetical says - a regular grid gives the same "extend the road
//! into a settlement, close short cycles into blocks" result with no
//! iterative relaxation and no risk of the kind of slow-converging edge
//! case [`crate::world::road_geometry`] hit chasing a similar problem with
//! actual curves.
//!
//! [`grow_settlement`] places each block independently on that grid,
//! testing (and dropping, on failure) each one against a slope limit and
//! against overlapping the road it grew from or open water - "extension
//! only onto ground under a slope limit" and the issue's own "no parcel
//! overlaps a road corridor or a river bed" acceptance test, checked here
//! at both the block and (again, for real rigor rather than an inferred
//! guarantee) the parcel level.
//!
//! # Blocks to parcels
//!
//! Each kept block is inset by a verge, then [`subdivide`] recursively
//! halves it along its longer axis until every piece's own longer side is
//! within reach of [`TARGET_FRONTAGE`] - closed-form, terminating in
//! `O(log(block size / target))` splits, no convergence to chase. Each
//! resulting parcel is inset again by a setback to produce the footprint a
//! later issue would actually place a building inside.
//!
//! # Determinism
//!
//! Candidates are gathered in [`crate::world::roads::RoadNetwork::edges`]'s
//! own fixed order, marched along each polyline in a fixed direction;
//! [`select_anchors`] sorts by score with ties broken by that same fixed
//! candidate order (a stable sort); grid blocks and their parcels are
//! built in a fixed row-major order. Nothing here uses a `HashMap` or any
//! other source of incidental ordering.

use macroquad::math::Vec2;

use super::biomes;
use super::roads::{RoadNetwork, RoadProfile};
use crate::terrain::Terrain;

/// Distance along a road edge's polyline between candidate settlement
/// sites - coarser than [`crate::world::road_geometry::RESAMPLE_STEP`]
/// since a settlement anchor doesn't need anywhere near that precision,
/// just enough coverage that a real flat spot along a long edge isn't
/// missed.
const CANDIDATE_STEP: f32 = 40.0;
/// Minimum distance kept between two chosen settlement anchors, in metres -
/// the same "well spaced, not just individually good" role
/// `crate::world::roads::MIN_SITE_SPACING` plays for road sites.
const MIN_SETTLEMENT_SPACING: f32 = 500.0;
/// Hard cap on how many settlements one seed's network ever grows, for the
/// same reason `crate::world::roads::MAX_SITES` caps road sites: bounds
/// the work below regardless of how many good-looking candidates a rugged
/// seed's road network happens to pass near.
const MAX_SETTLEMENTS: usize = 6;

/// Steepness ([`Terrain::steepness`]) above which a candidate anchor's own
/// flatness score is zero - see [`score_site`].
const FLAT_STEEPNESS_CAP: f32 = 0.12;
/// Steepness a block itself must stay under to be kept at all - "extension
/// only onto ground under a slope limit," checked at the block's centre
/// and (at a looser multiple, since a corner grazing a slightly steeper
/// patch is a much smaller problem than the block's own middle being
/// steep) each corner.
const BLOCK_SLOPE_CAP: f32 = 0.10;

/// Radii searched outward (in 8 compass directions at each) for open water
/// when scoring how close a candidate site is to it - see
/// [`water_proximity`]. Capped at three rings rather than a true nearest-
/// water search: a settlement wants to be *near* water, not exactly
/// adjacent to it, so anything past the outermost ring scores the same
/// (zero) as truly landlocked ground.
const WATER_SEARCH_RADII: [f32; 3] = [80.0, 180.0, 320.0];
const WATER_SEARCH_DIRECTIONS: [Vec2; 8] = {
    const DIAG: f32 = std::f32::consts::FRAC_1_SQRT_2;
    [
        Vec2::new(1.0, 0.0),
        Vec2::new(-1.0, 0.0),
        Vec2::new(0.0, 1.0),
        Vec2::new(0.0, -1.0),
        Vec2::new(DIAG, DIAG),
        Vec2::new(-DIAG, DIAG),
        Vec2::new(DIAG, -DIAG),
        Vec2::new(-DIAG, -DIAG),
    ]
};

/// Centre-to-centre spacing of the settlement's block grid, in metres -
/// [`STREET_WIDTH`] of that is the street itself, the rest is the block.
const BLOCK_PITCH: f32 = 48.0;
/// Width of a settlement street, in metres - wide enough to read as a
/// street once #35/#36 give it a surface, narrow enough that
/// [`BLOCK_PITCH`] mostly goes to the blocks either side of it.
const STREET_WIDTH: f32 = 8.0;
/// How many blocks wide the grid is, along the road's own tangent -
/// centred on the anchor, so this must stay odd.
const BLOCKS_U: i32 = 5;
/// How many blocks deep the grid reaches, away from the road.
const BLOCKS_V: i32 = 3;
/// Extra clearance beyond the road profile's own half-width kept between
/// the road corridor and the first row of blocks - a block sitting flush
/// against the corridor's own edge would still graze it once
/// [`overlaps_road_or_water`]'s per-corner check runs against a curved
/// stretch of road, so this is a margin, not just the bare minimum.
const ROAD_CLEARANCE_MARGIN: f32 = 4.0;

/// Distance a kept block's own polygon is inset by for the verge before
/// [`subdivide`] ever runs - the "inset the block polygon for the verge"
/// step, ahead of parcel subdivision rather than after it, so every
/// parcel already sits inside the verge rather than needing its own
/// separate check against it.
const VERGE_WIDTH: f32 = 2.0;
/// Target frontage [`subdivide`] stops splitting a parcel below - see that
/// function's own doc comment for the exact stopping rule.
const TARGET_FRONTAGE: f32 = 14.0;
/// Floor on a parcel's own half-extent below which [`subdivide`] refuses to
/// split further, regardless of [`TARGET_FRONTAGE`] - stops recursion from
/// slicing a slightly-too-large block into slivers no real lot would ever
/// be.
const MIN_PARCEL_HALF: f32 = 5.0;
/// Hard recursion depth cap on [`subdivide`], independent of the size-based
/// stopping rules - a safety net against float weirdness leaving a rect
/// that never quite satisfies either stopping condition, not something
/// meant to actually bind in practice.
const MAX_SUBDIVIDE_DEPTH: u32 = 6;
/// Distance a parcel is inset by, beyond the verge, to produce the
/// building footprint - "footprint = parcel inset by a setback."
const SETBACK: f32 = 2.0;

/// A local coordinate frame for one settlement: `u` runs along the road's
/// own tangent at the anchor, `v` perpendicular to it, into the
/// settlement. Every block and parcel is built in this frame's `(u, v)`
/// coordinates and only converted to world positions - [`Frame::point`] -
/// once its final shape is settled, so the whole settlement's geometry is
/// exactly axis-aligned relative to the road it grew from regardless of
/// which way that road happens to be facing in the world.
#[derive(Clone, Copy)]
struct Frame {
    origin: Vec2,
    u: Vec2,
    v: Vec2,
}

impl Frame {
    fn point(&self, u: f32, v: f32) -> Vec2 {
        self.origin + self.u * u + self.v * v
    }
}

/// An axis-aligned (in a [`Frame`]'s local coordinates) rectangle - every
/// block and parcel this module produces, before conversion to world-space
/// corners.
#[derive(Clone, Copy)]
struct Rect {
    centre_u: f32,
    centre_v: f32,
    half_u: f32,
    half_v: f32,
}

impl Rect {
    fn corners(&self, frame: &Frame) -> [Vec2; 4] {
        [
            frame.point(self.centre_u - self.half_u, self.centre_v - self.half_v),
            frame.point(self.centre_u + self.half_u, self.centre_v - self.half_v),
            frame.point(self.centre_u + self.half_u, self.centre_v + self.half_v),
            frame.point(self.centre_u - self.half_u, self.centre_v + self.half_v),
        ]
    }

    /// This rectangle inset by `amount` on every side, or `None` if that
    /// would turn it inside out.
    fn inset(&self, amount: f32) -> Option<Rect> {
        let half_u = self.half_u - amount;
        let half_v = self.half_v - amount;
        if half_u <= 0.0 || half_v <= 0.0 {
            None
        } else {
            Some(Rect {
                half_u,
                half_v,
                ..*self
            })
        }
    }
}

/// One node of a settlement's street grid, in world space.
pub(crate) struct StreetNode {
    pub pos: Vec2,
}

/// One street segment, by index into [`Settlement::streets`].
pub(crate) struct StreetEdge {
    pub a: usize,
    pub b: usize,
}

/// One subdivided building lot within a [`Block`].
pub(crate) struct Parcel {
    /// The lot itself, inset from the block by the verge and by
    /// [`subdivide`]'s own splits - what a street graph considers "this
    /// parcel's boundary."
    pub polygon: [Vec2; 4],
    /// [`Self::polygon`] inset again by [`SETBACK`] - what a later issue
    /// (#35) would actually place a building's mass model inside.
    pub footprint: [Vec2; 4],
}

/// One block of a settlement's grid: a closed cycle of streets around its
/// own edge, inset by the verge, subdivided into parcels.
pub(crate) struct Block {
    pub polygon: [Vec2; 4],
    pub parcels: Vec<Parcel>,
}

/// One settlement, grown from a single point on the road network.
pub(crate) struct Settlement {
    /// The point on the road this settlement grew from - always exactly
    /// one of [`RoadNetwork::edges`]' own polyline stations, so "every
    /// settlement connects to the network it grew from" holds by
    /// construction rather than needing a separate check.
    pub anchor: Vec2,
    pub streets: Vec<StreetNode>,
    pub street_edges: Vec<StreetEdge>,
    pub blocks: Vec<Block>,
}

/// A candidate settlement site: a point along a road edge, the road's own
/// tangent direction there (which fixes the settlement's grid
/// orientation), and how good a site it looks like.
struct Candidate {
    pos: Vec2,
    tangent: Vec2,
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
fn gather_candidates(terrain: &Terrain, network: &RoadNetwork) -> Vec<Candidate> {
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
fn select_anchors(mut candidates: Vec<Candidate>) -> Vec<Candidate> {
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

fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-9 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// True if any of `corners` is underwater, or within `clearance` of any
/// segment of any edge in `network` - the acceptance test's "no parcel
/// overlaps a road corridor or a river bed," checked directly against
/// real geometry rather than inferred from how the grid was laid out.
fn overlaps_road_or_water(
    terrain: &Terrain,
    network: &RoadNetwork,
    clearance: f32,
    corners: &[Vec2; 4],
) -> bool {
    for corner in corners {
        if terrain.is_underwater(corner.x, corner.y) {
            return true;
        }
    }
    for edge in &network.edges {
        for pair in edge.polyline.windows(2) {
            for corner in corners {
                if point_segment_distance(*corner, pair[0], pair[1]) < clearance {
                    return true;
                }
            }
        }
    }
    false
}

/// Recursively halves `rect` along its own longer axis until neither side
/// exceeds `target * 1.5` (close enough to the target frontage that one
/// more split would only produce two pieces further from it than the
/// current one already is) or [`MIN_PARCEL_HALF`]/[`MAX_SUBDIVIDE_DEPTH`]
/// says to stop regardless. Closed-form and always terminating in
/// `O(log(size / target))` splits - no iterative relaxation, unlike
/// `crate::world::road_geometry`'s curvature/grade passes, because a
/// rectangle has no analogous "does this satisfy its neighbours too"
/// coupling to chase.
fn subdivide(rect: Rect, target: f32, depth: u32) -> Vec<Rect> {
    let longer = (rect.half_u * 2.0).max(rect.half_v * 2.0);
    if depth == 0 || longer <= target * 1.5 {
        return vec![rect];
    }
    if rect.half_u >= rect.half_v {
        let new_half = rect.half_u / 2.0;
        if new_half < MIN_PARCEL_HALF {
            return vec![rect];
        }
        let left = Rect {
            centre_u: rect.centre_u - new_half,
            half_u: new_half,
            ..rect
        };
        let right = Rect {
            centre_u: rect.centre_u + new_half,
            half_u: new_half,
            ..rect
        };
        let mut out = subdivide(left, target, depth - 1);
        out.extend(subdivide(right, target, depth - 1));
        out
    } else {
        let new_half = rect.half_v / 2.0;
        if new_half < MIN_PARCEL_HALF {
            return vec![rect];
        }
        let near = Rect {
            centre_v: rect.centre_v - new_half,
            half_v: new_half,
            ..rect
        };
        let far = Rect {
            centre_v: rect.centre_v + new_half,
            half_v: new_half,
            ..rect
        };
        let mut out = subdivide(near, target, depth - 1);
        out.extend(subdivide(far, target, depth - 1));
        out
    }
}

/// Builds the regular street grid a settlement's blocks sit inside, in a
/// fixed row-major node order.
fn build_streets(frame: &Frame, clearance: f32) -> (Vec<StreetNode>, Vec<StreetEdge>) {
    let corners_u = (BLOCKS_U + 1) as usize;
    let corners_v = (BLOCKS_V + 1) as usize;

    let mut nodes = Vec::with_capacity(corners_u * corners_v);
    for cv in 0..corners_v {
        let v = clearance + cv as f32 * BLOCK_PITCH;
        for cu in 0..corners_u {
            let u = (cu as f32 - BLOCKS_U as f32 / 2.0) * BLOCK_PITCH;
            nodes.push(StreetNode {
                pos: frame.point(u, v),
            });
        }
    }

    let index = |cu: usize, cv: usize| cv * corners_u + cu;
    let mut edges = Vec::new();
    for cv in 0..corners_v {
        for cu in 0..corners_u - 1 {
            edges.push(StreetEdge {
                a: index(cu, cv),
                b: index(cu + 1, cv),
            });
        }
    }
    for cu in 0..corners_u {
        for cv in 0..corners_v - 1 {
            edges.push(StreetEdge {
                a: index(cu, cv),
                b: index(cu, cv + 1),
            });
        }
    }

    (nodes, edges)
}

/// Grows one settlement from `anchor`, or `None` if every block on its grid
/// failed the slope/overlap test (a real possibility right at the edge of
/// the arena, or on a road that clung to a narrow shelf to get where it's
/// going).
fn grow_settlement(
    terrain: &Terrain,
    network: &RoadNetwork,
    profile: &RoadProfile,
    anchor: &Candidate,
) -> Option<Settlement> {
    let perp = Vec2::new(-anchor.tangent.y, anchor.tangent.x);
    let frame = Frame {
        origin: anchor.pos,
        u: anchor.tangent,
        v: perp,
    };
    let clearance = profile.half_width + ROAD_CLEARANCE_MARGIN;
    let (streets, street_edges) = build_streets(&frame, clearance);

    let half_block = (BLOCK_PITCH - STREET_WIDTH) / 2.0;
    let mut blocks = Vec::new();
    for bv in 0..BLOCKS_V {
        for bu in 0..BLOCKS_U {
            let centre_u = (bu as f32 - (BLOCKS_U as f32 - 1.0) / 2.0) * BLOCK_PITCH;
            let centre_v = clearance + bv as f32 * BLOCK_PITCH + BLOCK_PITCH / 2.0;
            let block_rect = Rect {
                centre_u,
                centre_v,
                half_u: half_block,
                half_v: half_block,
            };

            let centre = frame.point(centre_u, centre_v);
            if terrain.steepness(centre.x, centre.y) > BLOCK_SLOPE_CAP {
                continue;
            }
            let raw_corners = block_rect.corners(&frame);
            if raw_corners
                .iter()
                .any(|c| terrain.steepness(c.x, c.y) > BLOCK_SLOPE_CAP * 1.5)
            {
                continue;
            }
            if overlaps_road_or_water(terrain, network, clearance, &raw_corners) {
                continue;
            }

            let Some(verge_rect) = block_rect.inset(VERGE_WIDTH) else {
                continue;
            };
            let verge_corners = verge_rect.corners(&frame);

            let parcels: Vec<Parcel> = subdivide(verge_rect, TARGET_FRONTAGE, MAX_SUBDIVIDE_DEPTH)
                .into_iter()
                .filter_map(|parcel_rect| {
                    let polygon = parcel_rect.corners(&frame);
                    let footprint = parcel_rect.inset(SETBACK)?.corners(&frame);
                    if overlaps_road_or_water(terrain, network, clearance, &footprint) {
                        return None;
                    }
                    Some(Parcel { polygon, footprint })
                })
                .collect();

            blocks.push(Block {
                polygon: verge_corners,
                parcels,
            });
        }
    }

    if blocks.is_empty() {
        return None;
    }

    Some(Settlement {
        anchor: anchor.pos,
        streets,
        street_edges,
        blocks,
    })
}

/// Sites, grows and returns every settlement `network` supports under
/// `profile` - the entry point a future rendering/terrain-adaptation pass
/// (#35/#36) will call once it exists to consume this; a standalone tool
/// (`--settlement-stats`) calls it today to inspect the result without
/// either of those existing yet.
pub(crate) fn generate(
    terrain: &Terrain,
    network: &RoadNetwork,
    profile: &RoadProfile,
) -> Vec<Settlement> {
    let anchors = select_anchors(gather_candidates(terrain, network));
    anchors
        .iter()
        .filter_map(|anchor| grow_settlement(terrain, network, profile, anchor))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::roads::{self, GRADED};

    fn network_for(seed: u64) -> (Terrain, RoadNetwork) {
        let terrain = Terrain::new(seed);
        let network = roads::generate(&terrain, &GRADED);
        (terrain, network)
    }

    #[test]
    fn generation_is_bit_for_bit_deterministic() {
        let (terrain, network) = network_for(2024);
        let a = generate(&terrain, &network, &GRADED);
        let b = generate(&terrain, &network, &GRADED);
        assert_eq!(
            a.len(),
            b.len(),
            "two runs picked a different number of settlements"
        );
        for (sa, sb) in a.iter().zip(b.iter()) {
            assert_eq!(sa.anchor, sb.anchor, "two runs picked different anchors");
            assert_eq!(
                sa.blocks.len(),
                sb.blocks.len(),
                "two runs kept a different number of blocks for the same anchor"
            );
        }
    }

    /// Every settlement's anchor must be a point actually on the network it
    /// grew from - "every settlement connects to the network it grew from,"
    /// checked directly rather than trusted from construction.
    #[test]
    fn every_settlement_anchor_lies_on_the_network_it_grew_from() {
        let mut checked_any = false;
        for seed in 0..8u64 {
            let (terrain, network) = network_for(seed * 401 + 13);
            for settlement in generate(&terrain, &network, &GRADED) {
                checked_any = true;
                let on_network = network.edges.iter().any(|edge| {
                    edge.polyline.windows(2).any(|pair| {
                        point_segment_distance(settlement.anchor, pair[0], pair[1]) < 1.0
                    })
                });
                assert!(
                    on_network,
                    "settlement anchor {:?} is not within 1 m of any road edge",
                    settlement.anchor
                );
            }
        }
        assert!(
            checked_any,
            "no settlement was generated across any tried seed"
        );
    }

    /// #34's own acceptance criterion: no parcel footprint overlaps the
    /// road corridor it grew from or open water.
    #[test]
    fn no_parcel_footprint_overlaps_a_road_or_water() {
        let mut footprints_checked = 0usize;
        for seed in 0..8u64 {
            let (terrain, network) = network_for(seed * 401 + 13);
            let profile = &GRADED;
            let clearance = profile.half_width;
            for settlement in generate(&terrain, &network, profile) {
                for block in &settlement.blocks {
                    for parcel in &block.parcels {
                        footprints_checked += 1;
                        for corner in &parcel.footprint {
                            assert!(
                                !terrain.is_underwater(corner.x, corner.y),
                                "a parcel footprint corner is underwater at {corner:?}"
                            );
                        }
                        assert!(
                            !overlaps_road_or_water(
                                &terrain,
                                &network,
                                clearance,
                                &parcel.footprint
                            ),
                            "a parcel footprint overlaps the road corridor it grew from"
                        );
                    }
                }
            }
        }
        assert!(
            footprints_checked > 20,
            "too few parcel footprints checked ({footprints_checked}) to judge this on"
        );
    }

    #[test]
    fn subdivide_terminates_and_never_exceeds_the_depth_cap() {
        let huge = Rect {
            centre_u: 0.0,
            centre_v: 0.0,
            half_u: 500.0,
            half_v: 500.0,
        };
        let parts = subdivide(huge, TARGET_FRONTAGE, MAX_SUBDIVIDE_DEPTH);
        assert!(!parts.is_empty());
        // 2^depth is the most pieces a full binary split could produce;
        // this is a sanity ceiling, not a tight bound.
        assert!(parts.len() <= (1 << MAX_SUBDIVIDE_DEPTH));
    }

    #[test]
    fn subdivide_leaves_a_small_rect_untouched() {
        let small = Rect {
            centre_u: 0.0,
            centre_v: 0.0,
            half_u: 6.0,
            half_v: 6.0,
        };
        let parts = subdivide(small, TARGET_FRONTAGE, MAX_SUBDIVIDE_DEPTH);
        assert_eq!(
            parts.len(),
            1,
            "a rect already under target frontage should not split"
        );
    }

    #[test]
    fn inset_past_the_rectangles_own_half_extent_returns_none() {
        let rect = Rect {
            centre_u: 0.0,
            centre_v: 0.0,
            half_u: 3.0,
            half_v: 3.0,
        };
        assert!(rect.inset(5.0).is_none());
        assert!(rect.inset(1.0).is_some());
    }
}
