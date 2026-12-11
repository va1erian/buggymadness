//! The picker's one seam onto world generation: a track's summary, and what to hold to race it.
//!
//! Everything else in [`crate::picker`] knows a track only through
//! [`TrackSummary`] and [`Keep`]. Today [`summarise`] grows the whole world
//! (slow, but exactly the world the race will run on); the plan is to swap
//! in a quick sketch that already knows the final lap, without the rest of
//! the picker noticing.

use std::sync::Arc;

use macroquad::prelude::*;

use crate::course::Course;
use crate::terrain::Terrain;
use crate::world::WorldScale;

/// Thumbnail size, in pixels. The map's line widths and margin are tuned
/// for an image about this big (see `second_screen::basemap`), and it has
/// the second screen's 4:3 shape, so the same picture can go there.
pub(crate) const THUMB_SIZE: (u32, u32) = (256, 192);

/// What a tile says about its track.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TrackStats {
    /// One lap, in metres.
    pub(crate) lap_m: f32,
    pub(crate) towns: usize,
    pub(crate) tunnels: usize,
    pub(crate) bridges: usize,
    pub(crate) jumps: usize,
    /// Hairpins, corkscrews and switchbacks spliced into the lap.
    pub(crate) set_pieces: usize,
}

/// A small RGBA picture, top row first.
pub(crate) struct Thumbnail {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

/// Everything a picker tile shows about one seed's track.
pub(crate) struct TrackSummary {
    pub(crate) seed: u64,
    /// The lap over shaded relief and water.
    pub(crate) thumbnail: Thumbnail,
    pub(crate) stats: TrackStats,
}

/// What has to be held so a picked track can start without being grown
/// again. Consumed once, on the world-generation thread, by
/// [`Keep::into_terrain`].
pub(crate) struct Keep(Arc<Terrain>);

impl Keep {
    /// The finished terrain. Call it off the UI thread: once the keep is a
    /// sketch rather than a whole world, this is where the rest is grown.
    pub(crate) fn into_terrain(self) -> Arc<Terrain> {
        self.0
    }
}

/// A world the game already has loaded, to be summed up without growing it
/// again.
#[derive(Clone)]
pub(crate) struct Loaded(Arc<Terrain>);

impl Loaded {
    pub(crate) fn new(terrain: Arc<Terrain>) -> Self {
        Self(terrain)
    }
}

/// Grows `seed`'s world at `scale` and sums it up. Slow - seconds, across
/// every core - so it belongs on a worker thread.
pub(crate) fn summarise(seed: u64, scale: WorldScale) -> (TrackSummary, Keep) {
    let terrain = Arc::new(Terrain::with_scale(seed, scale));
    (summarise_terrain(seed, &terrain), Keep(terrain))
}

/// The summary of the world the game has loaded.
pub(crate) fn summarise_loaded(seed: u64, loaded: &Loaded) -> TrackSummary {
    summarise_terrain(seed, &loaded.0)
}

fn summarise_terrain(seed: u64, terrain: &Terrain) -> TrackSummary {
    let course = Course::generate(terrain);
    let route = &course.route;
    let lap: Vec<Vec2> = (0..)
        .map(|i| i as f32 * 12.0)
        .take_while(|&s| s <= route.length())
        .map(|s| route.at(s).0)
        .collect();
    let buildings: Vec<Vec2> = terrain
        .towns()
        .iter()
        .flat_map(|t| t.buildings.iter().map(|b| b.centre))
        .collect();
    let height = |p: Vec2| terrain.height(p.x, p.y);
    let (width, height_px) = THUMB_SIZE;
    // The side roads would only clutter a picture this small.
    let rgba = crate::second_screen::still_map(width, height_px, &lap, &[], &buildings, &height)
        .unwrap_or_else(|| vec![40; (width * height_px * 4) as usize]);
    let structures = &terrain.structures().list;
    let count = |test: fn(&crate::world::structures::Structure) -> bool| {
        structures.iter().filter(|s| test(s)).count()
    };
    TrackSummary {
        seed,
        thumbnail: Thumbnail {
            width,
            height: height_px,
            rgba,
        },
        stats: TrackStats {
            lap_m: route.length(),
            towns: terrain.towns().len(),
            tunnels: count(|s| s.is_tunnel()),
            bridges: count(|s| s.is_bridge()),
            jumps: count(|s| s.is_jump()),
            set_pieces: terrain.circuit_features().len(),
        },
    }
}
