//! Terrain mesh streaming.
//!
//! The heightfield is infinite, so the visible part of it is tessellated into
//! fixed-size chunks that are built on demand and cached. Chunks are only ever
//! rebuilt when the seed changes; as the buggy drives, chunks that fall outside
//! the view radius are dropped and new ones are built at the leading edge.
//!
//! Two lighting terms are baked into each chunk at build time and carried in the
//! otherwise unused texture coordinate: how much sky the point can see, and
//! whether a ridge stands between it and the sun. Both are marched against the
//! analytic heightfield, so terrain shadows are smooth at any distance and cost
//! nothing per frame - the shadow map is left to handle moving objects, which is
//! what it is actually good at.
//!
//! Of those two, only the sun term actually depends on the sun - sky openness is
//! a property of the terrain's shape alone. So when the sun moves (it is a
//! tuning-panel value now), [`ChunkCache`] does not clear itself and pay for a
//! full rebuild of a world that has not otherwise changed: it walks the already-
//! built vertex buffers and rewrites just that one baked term, a few chunks per
//! call, nearest to the buggy first. Geometry, albedo and sky openness are
//! untouched, and the ground under the buggy is never missing while it happens.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use macroquad::color::Color;
use macroquad::math::{Quat, Vec2, Vec3};
use macroquad::models::{Mesh, Vertex};

use crate::config::{
    CHUNK_CELLS, CHUNK_RADIUS, CHUNK_SIZE, FAR_RADIUS, FAR_TILE_CELLS, FAR_TILE_SIZE, WATER_LEVEL,
};
use crate::gpu::{GpuMesh, MorphVertex};
use crate::mesh::MeshBuilder;
use crate::noise::Rng;
use crate::ribbon::{self, Kind};
use crate::terrain::Terrain;
use crate::world::{biomes, road_geometry};

mod build;
mod cache;
mod corridor;
mod ground;
mod impostors;
mod lighting;
mod morph;
mod query;
mod scenery;
mod seams;
mod spec;
mod trees;
mod update;
mod workers;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod watertight;

use build::*;
use corridor::*;
use ground::*;
use impostors::*;
use lighting::*;
use morph::*;
use scenery::*;
use seams::*;
use trees::*;
use workers::*;

pub(crate) use query::View;
pub(crate) use seams::{geomorph_band, scenery_fade, tree_fade};
pub(crate) use spec::ChunkSpec;
pub(crate) use workers::worker_count;

/// Half-angle of the cone [`ChunkCache::meshes_visible`] treats as
/// "in front of the camera," before a tile's own angular width is added on
/// top. Comfortably past the camera's actual horizontal half-FOV (~40-45
/// degrees at the game's vertical FOV and a widescreen aspect, plus a
/// little more under boost) so panning, camera lag, and anything else that
/// makes the view direction wobble relative to the streaming centre never
/// costs a visible pop at the screen edge - the margin is there to be
/// wasteful in the camera's favour, not to be tight.
const FAR_RING_CULL_HALF_ANGLE: f32 = 65.0 * std::f32::consts::PI / 180.0;

/// Integer chunk coordinate on a [`ChunkSpec`]'s own grid - two caches at
/// different tile sizes both use `(0, 0)` for the tile straddling the world
/// origin, but disagree on how many metres that tile spans, so an id is only
/// ever meaningful alongside the spec it came from.
type ChunkId = (i32, i32);

pub struct ChunkCache {
    spec: ChunkSpec,
    chunks: HashMap<ChunkId, Mesh>,
    /// Chunks are keyed by position alone, so a seed change invalidates all.
    seed: u64,
    /// Sun direction the cached chunks' baked sun term was last built against.
    sun: Vec3,
    /// Chunks whose baked sun term still reflects an earlier `sun`, nearest to
    /// the last known centre first. Drained a few at a time per
    /// [`ChunkCache::update`] so a moved sun relights the world gradually
    /// rather than pausing it - see [`relight_chunk`].
    relight_queue: Vec<ChunkId>,
    /// Which currently resident chunks were built with scenery included -
    /// see [`ChunkSpec::scenery_radius`]. Needed because that decision is
    /// baked into the mesh at build time (scenery shares one draw call with
    /// its tile's terrain, so it cannot be toggled at draw time the way
    /// [`ChunkCache::meshes_visible`] culls whole far-ring tiles), so
    /// [`ChunkCache::update`] has to know which tiles' baked answer might no
    /// longer match a live `scenery_radius` before it can decide which ones
    /// are worth rebuilding.
    scenery_included: HashMap<ChunkId, Scatter>,
    /// Rotates through resident chunks a few at a time per
    /// [`ChunkCache::update`], rechecking whether each one's baked scenery
    /// inclusion still matches `scenery_radius` at the current centre -
    /// the same reasoning `relight_queue` follows, but continuous rather
    /// than draining: a tile can drift into or back out of `scenery_radius`
    /// as the centre moves, not just once when it is first built.
    scenery_scan_cursor: usize,
    /// The coarser ring this one hands over to at its outer edge, if any:
    /// each chunk is then built with what its vertices turn into towards
    /// that ring - see [`morph_targets`].
    morph_to: Option<ChunkSpec>,
    morphs: HashMap<ChunkId, Vec<MorphVertex>>,
    /// The chunks' GPU copies, once [`Self::enable_gpu`] has been called -
    /// uploaded lazily by [`Self::upload`] on the main thread, and dropped
    /// when the chunk leaves.
    gpu: Option<HashMap<ChunkId, Option<GpuMesh>>>,
    /// Chunks whose CPU mesh has been rebuilt or relit since their GPU copy
    /// was made. The old copy keeps drawing until [`Self::upload`] replaces
    /// it, so a rebuild never opens a hole in the ground.
    gpu_stale: HashSet<ChunkId>,
    /// The centre of the last update, for uploading nearest first.
    centre: Vec3,
    /// Background building, once [`Self::update_streaming`] has been used.
    streaming: Option<Streaming>,
    /// Bumped whenever the cache is cleared, so a chunk a worker finishes
    /// for the world (or spec) that was just thrown away is not installed.
    generation: u64,
    /// `generation`, shared with queued jobs so one for a cleared
    /// generation skips its build instead of holding up the pool.
    live_generation: Arc<std::sync::atomic::AtomicU64>,
}

/// A chunk built on a worker thread, on its way back to the cache.
struct Built {
    generation: u64,
    id: ChunkId,
    mesh: Mesh,
    morph: Option<Vec<MorphVertex>>,
    scenery: Scatter,
    sun: Vec3,
}

struct Streaming {
    sender: Sender<Built>,
    receiver: Receiver<Built>,
    in_flight: HashSet<ChunkId>,
}

fn world_to_chunk(tile_size: f32, p: Vec3) -> ChunkId {
    (
        (p.x / tile_size).floor() as i32,
        (p.z / tile_size).floor() as i32,
    )
}
