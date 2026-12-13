//! The game state: the player's and CPU buggies, the race and its screens.

use crate::hud::Fonts;
use crate::input::{Bindings, HoldRepeat, Input};
use macroquad::prelude::*;

use crate::camera::{ChaseCamera, FreeCamera};
use std::sync::Arc;

use crate::ai::{cpu_pace, Pace};
use crate::chunks::{ChunkCache, ChunkSpec};
use crate::course::Course;
use crate::debugview::FieldView;
use crate::effects::Dust;
use crate::noise::Rng;
use crate::records::Records;
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::vehicle::{Controls, Vehicle};
use crate::{config, course, gfx, townscape, trackside};

mod draw;
mod font;
mod generation;
mod help;
mod interface;
mod options;
mod pause;
mod picker;
mod preview;
mod reflection;
mod secondscreen;
mod showroom;
mod static_geometry;
mod title;
mod touch;
mod track_screen;
mod update;
mod worldgen;

pub(crate) use font::load_fonts;
pub(crate) use showroom::Press;
pub(crate) use worldgen::{ring_caches, spawn_world, Loading};

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Title,
    /// A new world is being generated - see [`Game::start_race`].
    Loading,
    /// The track screen: a fly-over of the generated course and its facts,
    /// where the seed is chosen before the car and the time - see
    /// [`track_screen`] and [`preview::Preview`].
    Preview,
    Racing,
    Results,
    /// Controls and race settings - see [`options::OptionsMenu`].
    Options,
    /// The custom generation screen - see [`generation::GenerationMenu`].
    Generation,
    /// Choosing the car, then the time of day, between the track and the
    /// race - see [`showroom`].
    Select(showroom::Step),
}

pub(crate) struct Game {
    screen: Screen,
    seed: u64,
    /// Shared with the chunk builder threads.
    pub(crate) terrain: Arc<Terrain>,
    pub(crate) course: Course,
    pub(crate) vehicle: Vehicle,
    camera: ChaseCamera,
    pub(crate) chunks: ChunkCache,
    /// Race furniture along a road race's circuit - see [`trackside`].
    trackside: trackside::Trackside,
    /// Every building and street of the towns the circuit runs through -
    /// see [`townscape`].
    townscape: townscape::Townscape,
    /// The posts, tyre walls, billboards, lamps and cones a car can knock
    /// flying - see [`crate::props`].
    props: crate::props::Props,
    /// The town the player was last in, by index into `Terrain::towns`, for
    /// the banner on the way in.
    in_town: Option<usize>,
    /// The coarse, terrain-only far ring - see `chunks::ChunkSpec::LOD1`.
    /// Streamed and primed right alongside `chunks`, but never carries
    /// scenery and reaches much further out, for long-distance visibility
    /// past LOD0's own streaming edge.
    pub(crate) chunks_far: ChunkCache,
    dust: Dust,
    records: Records,
    renderer: gfx::Renderer,

    /// Race clock, running only once the countdown has finished.
    clock: f32,
    countdown: f32,
    /// Time left on the countdown to physics catch-up.
    accumulator: f32,
    /// How long the buggy has been airborne, for the airtime readout.
    airtime: f32,
    paused: bool,
    /// The pause menu's cursor - see [`pause::PauseItem`].
    pause_selected: usize,

    /// Banner text and its remaining lifetime.
    message: Option<(String, f32)>,
    /// Seed being typed on the title screen; between edits, the picker's
    /// first seed.
    seed_input: String,
    /// Seconds since a digit was last typed, while the picker has yet to
    /// turn to it.
    seed_typed: Option<f32>,
    /// The page buttons held on the title screen, winding through the seeds.
    seed_repeat: (HoldRepeat, HoldRepeat),
    /// The title screen's grid of tracks - see [`crate::picker`].
    picker: crate::picker::Picker,
    /// The furthest the loading bar has shown, for this load.
    loading_shown: f32,

    finish_time: f32,
    /// Where the player placed, on a road race with a field.
    final_position: Option<(usize, usize)>,
    new_record: bool,
    /// Smoothed frame rate, for the readout.
    fps: f32,
    /// Whether the F1 diagnostic overlay is showing.
    show_debug: bool,
    /// Live physics values, and whether the F2 panel that edits them is open.
    tuning: Tuning,
    show_tuning: bool,
    /// The F4 field inspector: an orthographic top-down view of the
    /// `WorldField` layer currently selected, for debugging generation passes
    /// with no gameplay in the way. See [`debugview`].
    field_view: FieldView,
    /// Driver inputs from the most recent update, for that overlay.
    last_controls: Controls,
    /// Hands the controls to the autopilot. A development aid: it makes the
    /// game playable without a keyboard, which is how the handling gets checked
    /// on a machine that cannot drive it.
    pub(crate) demo: bool,
    /// Autopilot buggies that lap the course alongside the player, each a
    /// different random colour. Count is set live from the tuning panel.
    cpu_drivers: Vec<CpuDriver>,
    /// The interface fonts, loaded from whatever the host system has - see
    /// [`Fonts`].
    fonts: Fonts,
    /// Keyboard and gamepad, sampled once a frame.
    input: Input,
    /// Which keys and pad inputs drive each action, edited on the options
    /// screen.
    bindings: Bindings,
    /// The options screen's cursor.
    options: options::OptionsMenu,
    /// The custom generation screen's cursor.
    generation: generation::GenerationMenu,
    /// The fly-over shown on [`Screen::Preview`].
    preview: Option<preview::Preview>,
    /// Whether the world being loaded opens on the preview rather than
    /// straight into the race.
    preview_after_load: bool,

    /// F3 debug aid: a detached flying camera for screenshotting the world
    /// with nothing in the way, independent of the buggy and the chase
    /// camera. See [`FreeCamera`].
    pub(crate) free_cam: FreeCamera,
    pub(crate) noclip: bool,
    /// F12: force the cursor free of the window regardless of pause/noclip
    /// state, so a screenshot tool stays reachable. Overrides both until
    /// pressed again.
    mouse_freed: bool,
    /// F9 was pressed this frame. Read (and cleared) by the outer loop right
    /// after [`Game::draw`], since that is the earliest point a capture of
    /// what was just drawn is possible - capturing from inside `update`,
    /// before `draw` runs, would grab the previous frame instead.
    want_screenshot: bool,
    /// The road race's route, sampled for the HUD's minimap; empty otherwise.
    minimap_line: Vec<Vec2>,
    /// The stretches of it over each crossing's deck, drawn on top.
    minimap_over: Vec<Vec<Vec2>>,
    /// [`Game::water_in_view`]'s cache: camera cell, seed, answer.
    water_near: Option<((i32, i32), u64, bool)>,
    /// The course map for a handheld's second screen - see [`crate::second_screen`].
    second_screen: crate::second_screen::SecondScreen,
    /// The buggy's rigid parts, uploaded on the first frame drawn - see
    /// [`crate::render::BuggyModels`].
    buggy_models: Option<crate::render::BuggyModels>,
    /// The world being generated for the next race, if one is.
    loading: Option<Loading>,
    /// The track screen's animation and the track it shows - see
    /// [`track_screen`].
    track: track_screen::TrackShow,
    /// The car and time screens' choices and animation - see [`showroom`].
    showroom: showroom::Showroom,
    /// Their scene, built the first time it is shown.
    stage: Option<showroom::Stage>,
}

/// One CPU-driven buggy, running the route on its own and tracking its own
/// checkpoint, so a fleet of them can share the race without stepping on each
/// other's progress.
struct CpuDriver {
    vehicle: Vehicle,
    colour: Vec3,
    /// The checkpoint this driver is hunting.
    next: usize,
    /// Race clock when this driver took the last checkpoint.
    finished: Option<f32>,
    /// How hard this driver pushes - each one a little different, so the
    /// field spreads out rather than running nose to tail.
    pace: Pace,
}

impl Game {
    /// Grows or shrinks the CPU fleet to match the tuning panel's slider,
    /// without disturbing the drivers already on track.
    fn sync_cpu_drivers(&mut self) {
        let target = self.tuning.cpu_driver_count.round().max(0.0) as usize;
        self.cpu_drivers.truncate(target);
        while self.cpu_drivers.len() < target {
            let index = self.cpu_drivers.len();
            let driver = self.spawn_cpu_driver(index);
            self.cpu_drivers.push(driver);
        }
    }

    /// How far round the road race a driver hunting checkpoint `next` from
    /// `pos` has got, in metres of route - or, once finished, a value above
    /// any distance, earlier finishers higher. `None` on a course with no
    /// checkpoints.
    fn race_progress(&self, next: usize, pos: Vec3, finished: Option<f32>) -> Option<f32> {
        let route = &self.course.route;
        if self.course.flags.is_empty() {
            return None;
        }
        if next >= self.course.flags.len() {
            return Some(1.0e9 - finished.unwrap_or(self.clock));
        }
        // Only the stretch between the last checkpoint and the next, so a
        // driver is never placed on another part of the lap passing nearby.
        let lo = if next == 0 {
            self.course.start_s - 80.0
        } else {
            self.course.flags[next - 1].route_s
        };
        let hi = self.course.flags[next].route_s;
        Some(route.nearest(Vec2::new(pos.x, pos.z), lo, hi))
    }

    /// The player's place in a road race and the field size, counting from 1.
    fn race_position(&self) -> Option<(usize, usize)> {
        let finished = (self.screen == Screen::Results).then_some(self.finish_time);
        let player = self.race_progress(self.course.next, self.vehicle.pos, finished)?;
        let ahead = self
            .cpu_drivers
            .iter()
            .filter_map(|d| self.race_progress(d.next, d.vehicle.pos, d.finished))
            .filter(|&p| p > player)
            .count();
        Some((ahead + 1, self.cpu_drivers.len() + 1))
    }

    /// Tells the renderer where the start line and grid boxes are.
    fn paint_track(&mut self) {
        let rows = (self.cpu_drivers.len() as f32 / 2.0).ceil().max(1.0);
        self.renderer.set_track(
            self.course.start_s,
            rows,
            course::GRID_ROW,
            course::GRID_LANE,
        );
    }

    /// Places a new CPU buggy on the starting grid (see
    /// [`Course::grid_slot`]), and gives it a colour drawn from the seed so
    /// the same race always looks the same.
    fn spawn_cpu_driver(&self, index: usize) -> CpuDriver {
        let (pos, heading) = self.course.grid_slot(&self.terrain, index);

        CpuDriver {
            vehicle: Vehicle::new(pos, heading),
            colour: random_colour(self.seed, index),
            next: 0,
            finished: None,
            pace: cpu_pace(self.seed, index),
        }
    }

    fn banner(&mut self, text: impl Into<String>, seconds: f32) {
        self.message = Some((text.into(), seconds));
    }

    /// The car the race is run in: `--car` if given, else the saved choice.
    pub(crate) fn car(&self) -> crate::carmodel::Car {
        crate::carmodel::Car::chosen()
            .unwrap_or_else(|| crate::carmodel::Car::from_index(self.tuning.car.round() as usize))
    }

    /// Takes the F9 screenshot request, if one was made this frame - a
    /// one-shot read, so the outer loop that owns the actual capture (see
    /// [`save_screenshot`]) fires at most once per press.
    pub(crate) fn want_screenshot(&mut self) -> bool {
        std::mem::take(&mut self.want_screenshot)
    }

    /// Direction towards the light, the sun or the moon, at the tuning's
    /// time of day.
    pub(crate) fn sun(&self) -> Vec3 {
        self.daylight().light
    }

    /// Sky, ambient and light colours at the tuning's time of day.
    fn sky(&self) -> gfx::SkyPalette {
        self.daylight().palette
    }

    fn daylight(&self) -> gfx::Daylight {
        gfx::daylight(self.tuning.time_of_day, self.tuning.sun_heading)
    }

    /// Distances the fog starts creeping in and finishes hiding the world, in
    /// metres, from the tuning panel - clamped so it can never expose the
    /// streaming edge (see [`config::clamp_fog_range`]).
    fn fog_range(&self) -> Vec2 {
        config::clamp_fog_range(
            self.tuning.fog_near,
            self.tuning.fog_far,
            self.tuning.far_view_radius.round() as i32,
        )
    }

    /// The near ring's spec, built fresh from the tuning panel's
    /// `near_view_radius`/`scenery_view_radius` sliders every time it is
    /// needed - see [`ChunkSpec::lod0_tuned`] and
    /// [`chunks::ChunkCache::set_spec`], which only actually rebuilds the
    /// near ring's *terrain* when the radius changes; a `scenery_view_radius`
    /// change alone is picked up gradually instead - see
    /// [`chunks::ChunkCache::set_spec`]'s own doc comment.
    fn near_spec(&self) -> ChunkSpec {
        ChunkSpec::lod0_tuned(
            self.tuning.near_view_radius.round() as i32,
            self.tuning.scenery_view_radius,
        )
        .with_trees(self.tuning.tree_radius())
    }

    /// The far ring's spec, built fresh from the tuning panel's `far_*`
    /// sliders (and the near ring's own *live* reach, so the two can never
    /// drift into a gap - see [`ChunkSpec::lod1_tuned`]) every time it is
    /// needed - see [`chunks::ChunkCache::set_spec`], which only actually
    /// rebuilds the far ring when this comes out different from what it
    /// already has.
    pub(crate) fn far_spec(&self) -> ChunkSpec {
        let near = self.near_spec();
        ChunkSpec::lod1_tuned(
            self.tuning.far_view_radius.round() as i32,
            self.tuning.far_height_bias,
            self.tuning.far_height_bias_steep,
            near.radius as f32 * near.tile_size,
        )
        .with_trees(self.tuning.tree_radius())
    }

    /// The camera's far clip plane, following the tuning panel's
    /// `far_view_radius` live - see [`config::far_clip`]. A fixed clip plane
    /// would silently throw away whatever the far ring streams past it the
    /// moment that slider is pushed above its default.
    fn far_clip(&self) -> f32 {
        config::far_clip(self.tuning.far_view_radius.round() as i32)
    }

    /// The camera actually driving the just-drawn (or about-to-be-drawn)
    /// frame - the free camera while noclipping, the chase camera
    /// otherwise. Pulled out of [`Self::draw`] so anything wanting to know
    /// where the player is actually looking (F9's screenshot label, for
    /// one) doesn't have to duplicate the noclip branch.
    pub(crate) fn camera3d(&self) -> Camera3D {
        if let (Screen::Preview, Some(preview)) = (self.screen, &self.preview) {
            return preview.camera3d(self.far_clip());
        }
        if self.noclip {
            self.free_cam.camera3d(self.far_clip())
        } else {
            self.camera.camera3d(self.far_clip())
        }
    }
}

/// Picks a body colour for CPU driver `index` on `seed`.
///
/// Hashed from the seed and index rather than truly random, so a given race
/// always fields the same-looking fleet - useful when comparing runs, and it
/// means two CPU cars can never accidentally land on the same hue by chance
/// on a later respawn.
fn random_colour(seed: u64, index: usize) -> Vec3 {
    let mut rng = Rng::new(seed ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xC0FF_EE00);
    let hue = rng.next_f32() * 6.0;
    let saturation = rng.range(0.55, 0.9);
    let value = rng.range(0.55, 0.95);
    hsv_to_rgb(hue, saturation, value)
}

/// Converts hue (0..6), saturation and value (each 0..1) to linear RGB.
fn hsv_to_rgb(hue: f32, saturation: f32, value: f32) -> Vec3 {
    let chroma = value * saturation;
    let x = chroma * (1.0 - (hue.rem_euclid(2.0) - 1.0).abs());
    let m = value - chroma;
    let (r, g, b) = match hue as i32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    Vec3::new(r + m, g + m, b + m)
}
