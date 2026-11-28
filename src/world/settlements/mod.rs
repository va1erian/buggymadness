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

mod layout;
mod siting;
#[cfg(test)]
mod tests;

use layout::*;
use siting::*;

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
