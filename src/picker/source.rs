//! The picker's one seam onto world generation: a track's summary, and what to hold to race it.
//!
//! Everything else in [`crate::picker`] knows a track only through
//! [`TrackSummary`] and [`Keep`]. [`summarise`] grows only a sketch of the
//! world (see [`crate::terrain::Sketch`]), which already knows the final lap
//! and its structures; the rest is grown once the track is picked.

use std::sync::Arc;

use macroquad::prelude::*;

use crate::course::Course;
use crate::loading::Progress;
use crate::terrain::{Sketch, Terrain};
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
    /// Caves the lap runs through, set pieces of their own.
    pub(crate) caves: usize,
    /// Where the lap passes over itself on a deck.
    pub(crate) crossings: usize,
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

/// What has to be held so a picked track can start without being sketched
/// again. Consumed once, on the world-generation thread, by
/// [`Keep::into_terrain`].
pub(crate) struct Keep(Box<Sketch>);

impl Keep {
    /// The finished terrain, grown from the sketch. Slow - call it off the UI
    /// thread; it reports to `progress`.
    pub(crate) fn into_terrain(self, progress: &dyn Progress) -> Arc<Terrain> {
        Arc::new(self.0.finish_with(progress))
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

/// Sketches `seed`'s world at `scale` and sums it up. A few hundred
/// milliseconds on a desktop, so it belongs on a worker thread.
pub(crate) fn summarise(seed: u64, scale: WorldScale) -> (TrackSummary, Keep) {
    let sketch = Terrain::sketch_with(seed, scale, &crate::loading::Silent);
    (summarise_sketch(seed, &sketch), Keep(Box::new(sketch)))
}

fn summarise_sketch(seed: u64, sketch: &Sketch) -> TrackSummary {
    use crate::world::structures::Kind;
    let structures = sketch.structures();
    let count = |test: fn(&Kind) -> bool| structures.iter().filter(|s| test(&s.kind)).count();
    use crate::world::circuit::features::Kind as Piece;
    let pieces = sketch.set_pieces();
    let height = |p: Vec2| sketch.height(p.x, p.y);
    let stats = TrackStats {
        lap_m: sketch.length(),
        towns: sketch.towns().len(),
        tunnels: count(|k| *k == Kind::Tunnel),
        bridges: count(|k| matches!(k, Kind::Bridge { .. })),
        jumps: count(|k| *k == Kind::Jump),
        set_pieces: pieces.iter().filter(|&&k| k != Piece::Cave).count(),
        caves: pieces.iter().filter(|&&k| k == Piece::Cave).count(),
        crossings: count(|k| *k == Kind::Overpass),
    };
    // No buildings yet: the towns are only sited, not built, in a sketch.
    TrackSummary {
        seed,
        thumbnail: thumbnail(sketch.lap(), &sketch.over(), &[], &height),
        stats,
    }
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
    use crate::world::circuit::features::Kind as Piece;
    let pieces = terrain.circuit_features();
    let structures = &terrain.structures().list;
    let count = |test: fn(&crate::world::structures::Structure) -> bool| {
        structures.iter().filter(|s| test(s)).count()
    };
    TrackSummary {
        seed,
        thumbnail: thumbnail(&lap, &course.over_lines(), &buildings, &height),
        stats: TrackStats {
            lap_m: route.length(),
            towns: terrain.towns().len(),
            tunnels: count(|s| s.is_tunnel()),
            bridges: count(|s| s.is_bridge()),
            jumps: count(|s| s.is_jump()),
            set_pieces: pieces.iter().filter(|f| f.kind != Piece::Cave).count(),
            caves: pieces.iter().filter(|f| f.kind == Piece::Cave).count(),
            crossings: count(|s| s.is_overpass()),
        },
    }
}

/// The lap over shaded relief and water, with the towns' buildings, at
/// [`THUMB_SIZE`] - and where it passes over itself, the stretch over drawn
/// on top. The side roads would only clutter a picture this small.
fn thumbnail(
    lap: &[Vec2],
    over: &[Vec<Vec2>],
    buildings: &[Vec2],
    height: &dyn Fn(Vec2) -> f32,
) -> Thumbnail {
    let (width, height_px) = THUMB_SIZE;
    let rgba = crate::second_screen::still_map(width, height_px, lap, over, &[], buildings, height)
        .unwrap_or_else(|| vec![40; (width * height_px * 4) as usize]);
    Thumbnail {
        width,
        height: height_px,
        rgba,
    }
}
