//! Buggy Madness - a seeded, off-road flag rally.
//!
//! Drive a physically simulated buggy over procedurally generated hills and take
//! the flags in order - or, in road race mode, take checkpoints along the
//! generated road network. The world comes entirely from a 64-bit seed, so a
//! course can be shared, replayed and raced against your own best time.
//!
//! Module map:
//!
//! - [`noise`], [`terrain`] - the seeded heightfield everything else sits on.
//! - [`vehicle`] - the rigid body, suspension and tyre model.
//! - [`chunks`], [`render`], [`effects`], [`camera`] - turning that into a view.
//! - [`course`], [`route`], [`records`], [`hud`] - the race itself.

mod bench;
mod camera;
mod chunks;
mod clip;
mod config;
mod course;
mod debugview;
mod effects;
mod gfx;
mod gpu;
mod hud;
mod loading;
mod map;
mod mesh;
mod noise;
mod perf;
mod pregen;
mod racesim;
mod records;
mod render;
mod ribbon;
mod route;
mod shaders;
mod terrain;
mod texgen;
mod trackside;
mod tuning;
mod vehicle;
mod world;

use macroquad::prelude::*;
use macroquad::text::Font;
use macroquad::window::gl_set_drawcall_buffer_capacity;

use gilrs::{Axis, Button, Gilrs};

use camera::{ChaseCamera, FreeCamera};
use std::sync::Arc;

use chunks::{ChunkCache, ChunkSpec};
use config::{FAR_TILE_SIZE, MAX_PHYSICS_STEPS, PHYSICS_DT};
use course::{Course, Mode, Progress};
use debugview::FieldView;
use effects::Dust;
use hud::HudInfo;
use noise::Rng;
use records::Records;
use terrain::Terrain;
use tuning::Tuning;
use vehicle::{Controls, Vehicle};
use world::{biomes, roads, Grid, WorldField};

/// Seconds of "3, 2, 1, GO" before the clock starts.
pub const COUNTDOWN: f32 = 3.0;
/// Longest frame the simulation will try to catch up with in one go.
const MAX_FRAME_TIME: f32 = 0.1;

/// Size of macroquad's geometry batch. Must exceed the largest single mesh the
/// game draws, which is the water grid: 128 cells square, so 16k vertices and
/// 98k indices.
const MAX_BATCH_VERTICES: usize = 32_768;
const MAX_BATCH_INDICES: usize = 131_072;

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Title,
    /// A new world is being generated - see [`Game::start_race`].
    Loading,
    Racing,
    Results,
}

struct Game {
    screen: Screen,
    /// The kind of race picked on the title screen. The course actually being
    /// driven may differ - a seed with no usable roads falls back to a flag
    /// rally - so anything about the current race reads `course.mode`.
    mode: Mode,
    seed: u64,
    /// Shared with the chunk builder threads.
    terrain: Arc<Terrain>,
    course: Course,
    vehicle: Vehicle,
    camera: ChaseCamera,
    chunks: ChunkCache,
    /// Race furniture along a road race's circuit - see [`trackside`].
    trackside: trackside::Trackside,
    /// The coarse, terrain-only far ring - see `chunks::ChunkSpec::LOD1`.
    /// Streamed and primed right alongside `chunks`, but never carries
    /// scenery and reaches much further out, for long-distance visibility
    /// past LOD0's own streaming edge.
    chunks_far: ChunkCache,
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

    /// Banner text and its remaining lifetime.
    message: Option<(String, f32)>,
    /// Seed being typed on the title screen.
    seed_input: String,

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
    demo: bool,
    /// Autopilot buggies that lap the course alongside the player, each a
    /// different random colour. Count is set live from the tuning panel.
    cpu_drivers: Vec<CpuDriver>,
    /// The display font, loaded from whatever the host system has that looks
    /// less like a placeholder than macroquad's built-in one. `None` falls
    /// back to that built-in font, so a machine with none of the candidates
    /// installed still gets a working HUD.
    font: Option<Font>,
    /// Gamepad input, if a working backend was found on this machine. `None`
    /// just means the game falls back to keyboard-only, not an error.
    gilrs: Option<Gilrs>,

    /// F3 debug aid: a detached flying camera for screenshotting the world
    /// with nothing in the way, independent of the buggy and the chase
    /// camera. See [`FreeCamera`].
    free_cam: FreeCamera,
    noclip: bool,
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
    /// [`Game::water_in_view`]'s cache: camera cell, seed, answer.
    water_near: Option<((i32, i32), u64, bool)>,
    /// The world being generated for the next race, if one is.
    loading: Option<Loading>,
}

/// Everything that has to exist before a race can start on a seed: the
/// terrain, the course on it, its furniture, and the ground round the start.
struct World {
    seed: u64,
    terrain: Arc<Terrain>,
    course: Course,
    trackside: trackside::Trackside,
    near: ChunkCache,
    far: ChunkCache,
}

/// A world being generated on a thread of its own.
struct Loading {
    seed: u64,
    handle: std::thread::JoinHandle<World>,
}

/// The near and far chunk rings for `seed`, empty, at the tuning panel's
/// settings, the near one morphing into the far at its edge.
fn ring_caches(tuning: &Tuning, seed: u64) -> (ChunkCache, ChunkCache) {
    let sun = gfx::sun_direction(tuning.sun_elevation, tuning.sun_azimuth);
    let near_spec = ChunkSpec::lod0_tuned(
        tuning.near_view_radius.round() as i32,
        tuning.scenery_view_radius,
    );
    let far_spec = ChunkSpec::lod1_tuned(
        tuning.far_view_radius.round() as i32,
        tuning.far_height_bias,
        tuning.far_height_bias_steep,
        near_spec.radius as f32 * near_spec.tile_size,
    );
    let mut near = ChunkCache::with_spec(seed, sun, near_spec);
    near.set_morph_target(Some(far_spec));
    (near, ChunkCache::with_spec(seed, sun, far_spec))
}

/// Generates the world for `seed`, reporting its progress to [`loading`]:
/// the terrain, a course on it (`mode`'s, or the default kind), and the
/// chunks round the start line, built across every core.
fn build_world(
    seed: u64,
    mode: Option<Mode>,
    mut near: ChunkCache,
    mut far: ChunkCache,
    sun: Vec3,
) -> World {
    loading::reset();
    let terrain = Arc::new(Terrain::new(seed));
    loading::stage(loading::COURSE);
    let course = match mode {
        Some(mode) => Course::generate_for(mode, seed, &terrain),
        None => Course::generate(seed, &terrain),
    };
    let trackside = trackside::Trackside::build(&course, &terrain);
    loading::stage(loading::MESHING);
    near.prime_with(&terrain, course.start, sun, &|f| loading::within(f * 0.8));
    far.prime_with(&terrain, course.start, sun, &|f| {
        loading::within(0.8 + f * 0.2)
    });
    World {
        seed,
        terrain,
        course,
        trackside,
        near,
        far,
    }
}

/// [`build_world`] on a background thread, so the window keeps drawing -
/// and the loading screen keeps moving - while it runs.
fn spawn_world(
    seed: u64,
    mode: Option<Mode>,
    near: ChunkCache,
    far: ChunkCache,
    sun: Vec3,
) -> Loading {
    let handle = std::thread::Builder::new()
        .name("world-generation".to_owned())
        .spawn(move || build_world(seed, mode, near, far, sun))
        .expect("could not start the world generation thread");
    Loading { seed, handle }
}

/// One CPU-driven buggy. On a flag rally the autopilot aims it at the flag the
/// player is hunting, and it never advances the course itself, so a fleet of
/// them can share the same race without stepping on each other's progress. On a
/// road race each one runs the route on its own, tracking its own checkpoint.
struct CpuDriver {
    vehicle: Vehicle,
    colour: Vec3,
    /// The checkpoint this driver is hunting. Only used on a road race.
    next: usize,
    /// Race clock when this driver took the last checkpoint.
    finished: Option<f32>,
    /// How hard this driver pushes - each one a little different, so the
    /// field spreads out rather than running nose to tail.
    pace: Pace,
}

impl Game {
    /// Builds a game around a world generated here, on this thread - for the
    /// tools, which have nothing to show while they wait. The game itself
    /// generates on a thread of its own: see [`spawn_world`].
    fn new(seed: u64, font: Option<Font>) -> Self {
        let tuning = Tuning::load();
        let (near, far) = ring_caches(&tuning, seed);
        let sun = gfx::sun_direction(tuning.sun_elevation, tuning.sun_azimuth);
        Self::from_world(build_world(seed, None, near, far, sun), tuning, font)
    }

    fn from_world(world: World, tuning: Tuning, font: Option<Font>) -> Self {
        let World {
            seed,
            terrain,
            course,
            trackside,
            near: mut chunks,
            far: mut chunks_far,
        } = world;
        chunks.enable_gpu();
        chunks_far.enable_gpu();
        let vehicle = Vehicle::new(course.start, course.start_heading);
        let camera = ChaseCamera::new(&vehicle);
        let far_clip = config::far_clip(tuning.far_view_radius.round() as i32);
        let free_cam = FreeCamera::from_camera3d(&camera.camera3d(far_clip));

        Self {
            screen: Screen::Title,
            mode: Mode::Road,
            seed,
            terrain,
            course,
            vehicle,
            camera,
            chunks,
            trackside,
            chunks_far,
            dust: Dust::new(),
            records: Records::load(),
            renderer: gfx::Renderer::new(),
            clock: 0.0,
            countdown: COUNTDOWN,
            accumulator: 0.0,
            airtime: 0.0,
            paused: false,
            message: None,
            seed_input: seed.to_string(),
            finish_time: 0.0,
            final_position: None,
            new_record: false,
            fps: 60.0,
            show_debug: false,
            tuning,
            show_tuning: false,
            field_view: FieldView::new(),
            last_controls: Controls::default(),
            demo: false,
            cpu_drivers: Vec::new(),
            font,
            gilrs: Gilrs::new().ok(),
            free_cam,
            noclip: false,
            mouse_freed: false,
            want_screenshot: false,
            water_near: None,
            minimap_line: Vec::new(),
            loading: None,
        }
    }

    /// Starts a race on `seed`. The same world as the one already loaded
    /// starts at once; a new one is generated on a background thread while
    /// the loading screen shows, and the race begins when it is ready (see
    /// [`Self::update_loading`]).
    fn start_race(&mut self, seed: u64) {
        if seed == self.seed {
            self.course = Course::generate_for(self.mode, seed, &self.terrain);
            self.trackside = trackside::Trackside::build(&self.course, &self.terrain);
            let (start, sun) = (self.course.start, self.sun());
            self.chunks.set_spec(self.near_spec());
            self.chunks.set_morph_target(Some(self.far_spec()));
            self.chunks.prime(&self.terrain, start, sun);
            self.chunks_far.set_spec(self.far_spec());
            self.chunks_far.prime(&self.terrain, start, sun);
            self.begin_race();
            return;
        }
        let (near, far) = ring_caches(&self.tuning, seed);
        self.loading = Some(spawn_world(seed, Some(self.mode), near, far, self.sun()));
        self.screen = Screen::Loading;
    }

    /// Waits on the world being generated, and starts the race once it is.
    fn update_loading(&mut self) {
        let Some(loading) = &self.loading else {
            self.screen = Screen::Title;
            return;
        };
        if !loading.handle.is_finished() {
            return;
        }
        let loading = self.loading.take().expect("checked above");
        let world = match loading.handle.join() {
            Ok(world) => world,
            Err(_) => {
                self.screen = Screen::Title;
                self.banner("WORLD GENERATION FAILED", 4.0);
                return;
            }
        };
        self.seed = world.seed;
        self.terrain = world.terrain;
        self.course = world.course;
        self.trackside = world.trackside;
        self.chunks = world.near;
        self.chunks.enable_gpu();
        self.chunks_far = world.far;
        self.chunks_far.enable_gpu();
        self.water_near = None;
        self.begin_race();
    }

    /// Puts the buggy on the start line of the course already generated.
    fn begin_race(&mut self) {
        self.vehicle = Vehicle::new(self.course.start, self.course.start_heading);
        self.camera.snap(&self.vehicle);
        self.dust.clear();
        self.cpu_drivers.clear();
        self.sync_cpu_drivers();
        self.paint_track();
        self.minimap_line = match &self.course.route {
            Some(route) => (0..)
                .map(|i| i as f32 * 12.0)
                .take_while(|&s| s <= route.length())
                .map(|s| route.at(s).0)
                .collect(),
            None => Vec::new(),
        };

        self.screen = Screen::Racing;
        self.clock = 0.0;
        self.countdown = COUNTDOWN;
        self.accumulator = 0.0;
        self.airtime = 0.0;
        self.paused = false;
        self.message = None;
        self.new_record = false;

        if self.mode != self.course.mode {
            self.banner("NO RACEABLE ROAD ON THIS SEED - FLAG RALLY", 4.0);
        }
    }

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
    /// any distance, earlier finishers higher. `None` off a road race.
    fn race_progress(&self, next: usize, pos: Vec3, finished: Option<f32>) -> Option<f32> {
        let route = self.course.route.as_ref()?;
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

    /// Tells the renderer where the start line and grid boxes are, for a
    /// road race; moves them out of the way otherwise.
    fn paint_track(&mut self) {
        if self.course.route.is_some() {
            let rows = (self.cpu_drivers.len() as f32 / 2.0).ceil().max(1.0);
            self.renderer.set_track(
                self.course.start_s,
                rows,
                course::GRID_ROW,
                course::GRID_LANE,
            );
        } else {
            self.renderer.set_track(-1.0e6, 0.0, 1.0, 0.0);
        }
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

    /// Takes the F9 screenshot request, if one was made this frame - a
    /// one-shot read, so the outer loop that owns the actual capture (see
    /// [`save_screenshot`]) fires at most once per press.
    fn want_screenshot(&mut self) -> bool {
        std::mem::take(&mut self.want_screenshot)
    }

    /// Direction towards the sun, from the tuning panel's elevation and
    /// azimuth sliders.
    fn sun(&self) -> Vec3 {
        gfx::sun_direction(self.tuning.sun_elevation, self.tuning.sun_azimuth)
    }

    /// Sky, ambient and sun colours for the current sun position.
    fn sky(&self) -> gfx::SkyPalette {
        gfx::sky_palette(self.tuning.sun_elevation)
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
    }

    /// The far ring's spec, built fresh from the tuning panel's `far_*`
    /// sliders (and the near ring's own *live* reach, so the two can never
    /// drift into a gap - see [`ChunkSpec::lod1_tuned`]) every time it is
    /// needed - see [`chunks::ChunkCache::set_spec`], which only actually
    /// rebuilds the far ring when this comes out different from what it
    /// already has.
    fn far_spec(&self) -> ChunkSpec {
        let near = self.near_spec();
        ChunkSpec::lod1_tuned(
            self.tuning.far_view_radius.round() as i32,
            self.tuning.far_height_bias,
            self.tuning.far_height_bias_steep,
            near.radius as f32 * near.tile_size,
        )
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
    fn camera3d(&self) -> Camera3D {
        if self.noclip {
            self.free_cam.camera3d(self.far_clip())
        } else {
            self.camera.camera3d(self.far_clip())
        }
    }

    // -----------------------------------------------------------------------
    // Update
    // -----------------------------------------------------------------------

    fn update(&mut self, dt: f32) {
        // Smoothed so the readout is legible rather than flickering.
        if dt > 0.0 {
            self.fps += (1.0 / dt - self.fps) * (1.0 - (-3.0 * dt).exp());
        }
        match self.screen {
            Screen::Title => self.update_title(),
            Screen::Loading => self.update_loading(),
            Screen::Racing => self.update_race(dt),
            Screen::Results => self.update_results(),
        }

        // The camera and the dust keep living even when the race does not. Both
        // carry state that decays over time - an impact shake, a puff fading
        // out - and leaving them unadvanced on the menus freezes that decay
        // mid-way, which is why a shake that started during the run was still
        // rattling the results screen.
        self.dust.age(dt);
        self.camera.update(&self.vehicle, &self.terrain, dt);
    }

    fn update_title(&mut self) {
        while let Some(character) = get_char_pressed() {
            // A seed is a plain decimal number; 12 digits is far more variety
            // than anyone will ever need and keeps it readable on screen.
            if character.is_ascii_digit() && self.seed_input.len() < 12 {
                self.seed_input.push(character);
            }
        }
        if is_key_pressed(KeyCode::Backspace) {
            self.seed_input.pop();
        }
        if is_key_pressed(KeyCode::Tab) {
            self.seed_input = (Rng::from_clock().next_u64() % 1_000_000_000).to_string();
        }
        if is_key_pressed(KeyCode::M) {
            self.mode = self.mode.next();
        }
        if is_key_pressed(KeyCode::Enter) {
            let seed = self.seed_input.parse().unwrap_or(0);
            self.seed_input = seed.to_string();
            self.start_race(seed);
        }
    }

    fn update_race(&mut self, dt: f32) {
        // A manual escape hatch for screenshotting: works regardless of pause
        // or noclip state, and overrides both of those until pressed again,
        // since neither one alone covers every case a screenshot tool needs
        // the cursor free in.
        if is_key_pressed(KeyCode::F12) {
            self.mouse_freed = !self.mouse_freed;
            if self.mouse_freed {
                set_cursor_grab(false);
                show_mouse(true);
            } else {
                let grabbed = self.noclip && !self.paused;
                set_cursor_grab(grabbed);
                show_mouse(!grabbed);
            }
        }

        // Drain gilrs's event queue so its per-gamepad state stays current;
        // `ButtonPressed` doubles as the edge-triggered pause toggle below,
        // matching `is_key_pressed`'s just-this-frame semantics.
        let mut start_pressed = false;
        if let Some(gilrs) = &mut self.gilrs {
            while let Some(event) = gilrs.next_event() {
                if let gilrs::EventType::ButtonPressed(Button::Start, _) = event.event {
                    start_pressed = true;
                }
            }
        }

        if is_key_pressed(KeyCode::Escape) || start_pressed {
            self.paused = !self.paused;
            // Pausing while noclip has the cursor grabbed for mouse-look would
            // otherwise trap it in the window - release it so a screenshot
            // tool (or anything else outside the window) is reachable, and
            // re-grab on resume.
            if self.noclip && !self.mouse_freed {
                set_cursor_grab(!self.paused);
                show_mouse(self.paused);
            }
        }
        if self.paused {
            if is_key_pressed(KeyCode::M) {
                self.screen = Screen::Title;
            }
            if is_key_pressed(KeyCode::R) {
                self.start_race(self.seed);
            }
            return;
        }

        if is_key_pressed(KeyCode::C) {
            self.camera.mode = self.camera.mode.next();
        }
        if is_key_pressed(KeyCode::F1) {
            self.show_debug = !self.show_debug;
        }
        if is_key_pressed(KeyCode::F2) {
            self.show_tuning = !self.show_tuning;
        }
        if is_key_pressed(KeyCode::F4) {
            self.field_view.toggle();
        }
        if is_key_pressed(KeyCode::F3) {
            self.noclip = !self.noclip;
            if self.noclip {
                self.free_cam = FreeCamera::from_camera3d(&self.camera.camera3d(self.far_clip()));
            }
            if !self.mouse_freed {
                set_cursor_grab(self.noclip);
                show_mouse(!self.noclip);
            }
            self.banner(
                if self.noclip {
                    "NOCLIP ON"
                } else {
                    "NOCLIP OFF"
                },
                1.0,
            );
        }
        if self.noclip {
            self.free_cam.update(dt);
        }
        if is_key_pressed(KeyCode::F9) {
            self.want_screenshot = true;
        }
        if self.field_view.active && is_key_pressed(KeyCode::Tab) {
            self.field_view.cycle_layer();
        }
        if is_key_pressed(KeyCode::R) {
            self.vehicle.reset(&self.terrain);
            self.camera.snap(&self.vehicle);
            self.banner("RESPAWN", 1.0);
        }

        self.sync_cpu_drivers();

        // On a road race a crash puts a car back on the track, not at the
        // last place it happened to be upright (which can be off the road).
        let player_spot = self.course.track_spot(
            Vec2::new(self.vehicle.pos.x, self.vehicle.pos.z),
            self.course.next,
        );
        self.vehicle.respawn_at = player_spot;
        for driver in &mut self.cpu_drivers {
            let spot = self.course.track_spot(
                Vec2::new(driver.vehicle.pos.x, driver.vehicle.pos.z),
                driver.next,
            );
            driver.vehicle.respawn_at = spot;
        }

        // The countdown holds the controls until the clock starts, so every run
        // on a seed begins from the same standing start.
        let racing = self.countdown <= 0.0;
        let controls = match (racing, self.demo, self.noclip) {
            (_, _, true) => Controls::default(),
            (false, _, false) => Controls::default(),
            (true, true, false) => autopilot(&self.vehicle, &self.course, &self.terrain),
            (true, false, false) => read_controls(self.gilrs.as_ref()),
        };
        if !racing {
            self.countdown -= dt;
            if self.countdown <= 0.0 {
                self.banner("GO!", 1.2);
            }
        } else {
            self.clock += dt;
        }

        self.last_controls = controls;
        perf::time("physics", || self.step_physics(controls, racing, dt));

        self.airtime = if self.vehicle.airborne() {
            self.airtime + dt
        } else {
            0.0
        };
        if self.vehicle.recovered {
            self.camera.snap(&self.vehicle);
        }

        if racing {
            match self.course.update(self.vehicle.pos, self.clock) {
                Progress::FlagTaken => {
                    let taken = self.course.next;
                    let noun = self.course.mode.target().to_uppercase();
                    self.banner(format!("{noun} {taken}"), 1.2);
                }
                Progress::Finished => self.finish(),
                Progress::None => {}
            }
        }

        self.dust.spawn(&self.vehicle, dt);
        // Stream terrain around wherever the view actually is: the chase
        // camera while driving, or the free camera while it is off
        // sightseeing far from the parked buggy.
        let stream_centre = if self.noclip {
            self.free_cam.position
        } else {
            self.camera.position()
        };
        perf::time("stream", || {
            let sun = self.sun();
            self.chunks.set_spec(self.near_spec());
            self.chunks.set_morph_target(Some(self.far_spec()));
            self.chunks
                .update_streaming(&self.terrain, stream_centre, sun);
            self.chunks_far.set_spec(self.far_spec());
            self.chunks_far
                .update_streaming(&self.terrain, stream_centre, sun);
        });
        self.renderer
            .set_morph(stream_centre, self.chunks.half_extent());

        if let Some((_, remaining)) = &mut self.message {
            *remaining -= dt;
            if *remaining <= 0.0 {
                self.message = None;
            }
        }
    }

    /// Runs the simulation on its own fixed timestep, independent of the frame
    /// rate. Leftover time is carried into the next frame rather than dropped.
    ///
    /// The CPU fleet rides the same accumulator: each shares the player's
    /// substeps rather than getting one lump step per frame, so they handle
    /// bumps and landings exactly as well as the player's own buggy does.
    fn step_physics(&mut self, controls: Controls, racing: bool, dt: f32) {
        self.accumulator += dt;
        let mut steps = 0;
        let mut impact: f32 = 0.0;
        while self.accumulator >= PHYSICS_DT && steps < MAX_PHYSICS_STEPS {
            self.vehicle
                .step(&self.terrain, &self.tuning, controls, PHYSICS_DT);
            impact = impact.max(self.vehicle.last_impact);

            // On a road race every CPU runs the route on its own; on a flag
            // rally they all chase whichever flag the player is after.
            let own_progress = self.course.route.is_some();
            // Everyone's position and velocity at the start of the step, for
            // the drivers to see each other by.
            let field: Vec<(Vec3, Vec3)> = std::iter::once(&self.vehicle)
                .chain(self.cpu_drivers.iter().map(|d| &d.vehicle))
                .map(|v| (v.pos, v.vel))
                .collect();
            for (index, driver) in self.cpu_drivers.iter_mut().enumerate() {
                let traffic: Vec<(Vec3, Vec3)> = field
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| i != index + 1)
                    .map(|(_, &f)| f)
                    .collect();
                // Held at the line during the countdown, same as the player.
                let hunting = if own_progress {
                    driver.next
                } else {
                    self.course.next
                };
                // Past the finish of a lap, carry on round at a cruise
                // rather than coasting off the road.
                let (hunting, pace) = cool_down(&self.course, hunting, driver.pace);
                let cpu_controls = if racing {
                    autopilot_towards(
                        &driver.vehicle,
                        &self.course,
                        &self.terrain,
                        hunting,
                        pace,
                        &traffic,
                    )
                } else {
                    Controls::default()
                };
                driver
                    .vehicle
                    .step(&self.terrain, &self.tuning, cpu_controls, PHYSICS_DT);
                if own_progress && self.course.reached(hunting, driver.vehicle.pos) {
                    driver.next += 1;
                    if driver.next == self.course.flags.len() && driver.finished.is_none() {
                        driver.finished = Some(self.clock);
                    }
                }
            }

            impact = impact.max(self.collide_cars());

            self.accumulator -= PHYSICS_DT;
            steps += 1;
        }

        // Only real hits shake the camera; scraping along the ground at walking
        // pace should not.
        if impact > 5.0 {
            self.camera.add_shake(impact);
        }
        // If the frame was so long that the cap kicked in, drop the backlog:
        // catching up over the following frames would only make things worse.
        if steps == MAX_PHYSICS_STEPS {
            self.accumulator = 0.0;
        }
    }

    /// See [`collide_cars`].
    fn collide_cars(&mut self) -> f32 {
        let mut cars: Vec<&mut Vehicle> = std::iter::once(&mut self.vehicle)
            .chain(self.cpu_drivers.iter_mut().map(|d| &mut d.vehicle))
            .collect();
        collide_cars(&mut cars)
    }

    fn finish(&mut self) {
        self.finish_time = self.clock;
        self.final_position = None;
        self.final_position = self.race_position().filter(|&(_, field)| field > 1);
        self.new_record = self.records.submit(self.course.mode, self.seed, self.clock);
        self.screen = Screen::Results;
    }

    fn update_results(&mut self) {
        if is_key_pressed(KeyCode::Enter) {
            self.start_race(self.seed);
        }
        if is_key_pressed(KeyCode::Tab) {
            self.start_race(Rng::from_clock().next_u64() % 1_000_000_000);
            self.seed_input = self.seed.to_string();
        }
        if is_key_pressed(KeyCode::M) || is_key_pressed(KeyCode::Escape) {
            self.seed_input = self.seed.to_string();
            self.screen = Screen::Title;
        }
    }

    // -----------------------------------------------------------------------
    // Draw
    // -----------------------------------------------------------------------

    fn draw(&mut self) {
        if self.screen == Screen::Racing && self.field_view.active {
            self.draw_field_view();
            return;
        }
        if self.screen == Screen::Loading {
            let (stage, fraction) = loading::current();
            let seed = self.loading.as_ref().map_or(self.seed, |l| l.seed);
            hud::draw_loading(seed, stage, fraction, get_time() as f32, self.font.as_ref());
            return;
        }
        perf::time("upload", || {
            self.chunks.upload();
            self.chunks_far.upload();
        });

        let camera3d = self.camera3d();
        let time = get_time() as f32;
        let sun = self.sun();
        let sky = self.sky();

        // Pass one: the world from the sun, into the shadow map. Only the near
        // chunks are drawn - the shadow volume does not reach any further, and
        // the rest would be wasted work.
        perf::time("shadow", || self.shadow_pass(&camera3d, sun));

        // Pass two: the world from the camera mirrored in the lake surface, into
        // the reflection buffer the water shader samples.
        perf::time("reflect", || self.reflection_pass(&camera3d, time, sun, &sky));

        // Pass three: the world from the camera, into the offscreen scene target.
        self.renderer.begin_scene(&camera3d);
        perf::time("world", || self.draw_world(&camera3d, time, sun, &sky));

        // Pass four: resolve the offscreen scene onto the screen through the
        // bloom and tone mapping chain, then the interface on top of that.
        perf::time("present", || {
            self.renderer
                .present(self.vehicle.speed() / self.tuning.top_speed)
        });
        hud::draw_sun_flare(&camera3d, sun, sky.sun_color);
        perf::time("hud", || self.draw_interface(&camera3d));

        // Declared last, but macroquad renders root_ui at the very end of the
        // frame, so the panel lands on top of the world and the HUD alike.
        if self.show_tuning {
            tuning::draw_panel(&mut self.tuning);
        }
    }

    fn shadow_pass(&mut self, camera3d: &Camera3D, sun: Vec3) {
        // Aim the shadow volume slightly ahead of the buggy, where the driver is
        // looking, rather than centring it on the car. Skipped in noclip: there
        // the "ahead" vector is the free camera's mouse-look direction, which
        // can swing hard with a flick of the mouse - dragging the whole shadow
        // volume sideways along with it, changing which chunks `meshes_near`
        // counts as casters, and reading as nearby decorations' shadows
        // jumping or changing shape with every look-around. The free camera's
        // position alone moves smoothly (WASD), so anchoring to that with no
        // look-ahead keeps the volume - and the shadows in it - stable while
        // the view spins.
        let focus = if self.noclip {
            camera3d.position
        } else {
            let ahead = (camera3d.target - camera3d.position).normalize_or(Vec3::Z);
            self.vehicle.pos + Vec3::new(ahead.x, 0.0, ahead.z) * 30.0
        };

        let extent = self.tuning.shadow_distance;
        let buggy = render::buggy_mesh(&self.vehicle);
        let cpu_buggies: Vec<_> = self
            .cpu_drivers
            .iter()
            .map(|driver| render::buggy_mesh_coloured(&driver.vehicle, driver.colour))
            .collect();
        let retained = self.renderer.retained_available();
        let ground = (!retained).then(|| self.chunks.meshes_near(focus, extent));
        let casters = ground
            .into_iter()
            .flatten()
            .chain(self.trackside.meshes_near(focus))
            .chain(std::iter::once(&buggy))
            .chain(cpu_buggies.iter());
        let retained_ground = self.chunks.gpu_near(focus, extent);
        self.renderer
            .shadow_pass(focus, casters, &retained_ground, sun, extent);
    }

    /// Draws the world into the reflection buffer, from underneath the lake.
    ///
    /// This is the same scene as [`Game::draw_world`] minus the things that
    /// would not survive being seen upside down through a rippling surface: the
    /// water itself, the dust, and the procedural ground detail, which is fine
    /// grain the ripples throw away anyway. The renderer clips everything below
    /// the waterline for the duration of the pass, so the lake bed does not fold
    /// up into the sky.
    /// Whether any water lies within reach of `eye` - if not, nothing on
    /// screen samples the reflection, and that whole pass (the world drawn a
    /// second time) can be skipped. Sampled coarsely and cached until the
    /// camera moves into another 64 m cell.
    fn water_in_view(&mut self, eye: Vec3) -> bool {
        const REACH: f32 = 1200.0;
        const SAMPLES: i32 = 24;
        let cell = ((eye.x / 64.0).floor() as i32, (eye.z / 64.0).floor() as i32);
        if let Some((cached, seed, wet)) = self.water_near {
            if cached == cell && seed == self.seed {
                return wet;
            }
        }
        let step = 2.0 * REACH / SAMPLES as f32;
        let wet = (0..=SAMPLES).any(|i| {
            (0..=SAMPLES).any(|j| {
                let x = eye.x - REACH + i as f32 * step;
                let z = eye.z - REACH + j as f32 * step;
                self.terrain.height(x, z) < config::WATER_LEVEL
            })
        });
        self.water_near = Some((cell, self.seed, wet));
        wet
    }

    fn reflection_pass(
        &mut self,
        camera3d: &Camera3D,
        time: f32,
        sun: Vec3,
        sky: &gfx::SkyPalette,
    ) {
        if !self.water_in_view(camera3d.position) {
            return;
        }
        let Some(eye) = self.renderer.begin_reflection(camera3d, sky) else {
            return;
        };
        let look = camera3d.target - camera3d.position;
        let forward = Vec2::new(look.x, look.z);
        let fog_range = self.fog_range();

        self.renderer.draw_sky(eye, sun, sky);

        self.renderer
            .bind_world(eye, 0.15, 0.0, sun, sky, fog_range);
        // Only what is in front of the camera: the mirror flips height, not
        // heading, so the same cone the main pass draws covers it.
        if self.renderer.retained_available() {
            let ground = self.chunks.gpu_visible(eye, forward);
            self.renderer
                .draw_retained(eye, 0.15, 0.0, sun, sky, fog_range, &ground);
        } else {
            for mesh in self.chunks.meshes_visible(eye, forward) {
                draw_mesh(mesh);
            }
        }
        draw_mesh(&render::flags_mesh(&self.course, &self.terrain, time));

        self.renderer
            .bind_world(eye, 0.85, 0.0, sun, sky, fog_range);
        draw_mesh(&render::buggy_mesh(&self.vehicle));
        for driver in &self.cpu_drivers {
            draw_mesh(&render::buggy_mesh_coloured(&driver.vehicle, driver.colour));
        }

        self.renderer.bind_world(eye, 0.0, 0.0, sun, sky, fog_range);
        if let Some(mesh) = render::beacon_mesh(&self.course, &self.terrain, time) {
            draw_mesh(&mesh);
        }

        self.renderer.end_reflection();
    }

    fn draw_world(&mut self, camera3d: &Camera3D, time: f32, sun: Vec3, sky: &gfx::SkyPalette) {
        let eye = camera3d.position;
        let fog_range = self.fog_range();

        self.renderer.draw_sky(eye, sun, sky);

        // Solid geometry, filling the depth buffer. The far ring is drawn
        // first: its tiles never overlap the near ring's (see
        // ChunkSpec::inner_exclude), so draw order between the two does not
        // affect correctness, but drawing the coarser, more distant geometry
        // first is the natural front-to-back order for early depth
        // rejection once anything nearer covers it - not that either ring
        // does today, but it costs nothing to have it already the right way
        // round for when #63's geomorph band starts drawing both rings over
        // the same ground on purpose.
        self.renderer
            .bind_world(eye, 0.15, 1.0, sun, sky, fog_range);
        let forward = camera3d.target - camera3d.position;
        let forward = Vec2::new(forward.x, forward.z);
        if self.renderer.retained_available() {
            let mut ground = self.chunks_far.gpu_visible(eye, forward);
            ground.extend(self.chunks.gpu_visible(eye, forward));
            self.renderer
                .draw_retained(eye, 0.15, 1.0, sun, sky, fog_range, &ground);
        } else {
            for mesh in self.chunks_far.meshes_visible(eye, forward) {
                draw_mesh(mesh);
            }
            for mesh in self.chunks.meshes_visible(eye, forward) {
                draw_mesh(mesh);
            }
        }
        draw_mesh(&render::flags_mesh(&self.course, &self.terrain, time));

        // Trackside furniture: painted, so only a hint of surface detail.
        self.renderer
            .bind_world(eye, 0.3, 0.05, sun, sky, fog_range);
        for mesh in self.trackside.meshes_near(eye) {
            draw_mesh(mesh);
        }
        if let Some(mesh) =
            render::start_lights_mesh(&self.course, &self.terrain, self.countdown, self.clock)
        {
            draw_mesh(&mesh);
        }

        // The buggy gets a stronger highlight than the landscape: it is the one
        // painted, glossy thing in the scene.
        self.renderer
            .bind_world(eye, 0.85, 0.10, sun, sky, fog_range);
        if self.camera.mode != camera::CameraMode::Cockpit {
            draw_mesh(&render::buggy_mesh(&self.vehicle));
        }
        for driver in &self.cpu_drivers {
            draw_mesh(&render::buggy_mesh_coloured(&driver.vehicle, driver.colour));
        }

        // Then everything see-through, drawn last so it blends over the world.
        self.renderer
            .draw_water(&self.terrain, camera3d, time, sun, sky, fog_range);

        self.renderer.bind_world(eye, 0.0, 0.0, sun, sky, fog_range);
        if let Some(mesh) = render::beacon_mesh(&self.course, &self.terrain, time) {
            draw_mesh(&mesh);
        }
        // Dust billboards face the camera, so they need its basis vectors.
        let forward = (camera3d.target - eye).normalize_or(Vec3::Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        if let Some(mesh) = self.dust.mesh(right, right.cross(forward)) {
            draw_mesh(&mesh);
        }

        self.renderer.unbind();
    }

    fn draw_interface(&self, camera3d: &Camera3D) {
        let font = self.font.as_ref();
        match self.screen {
            Screen::Title => {
                // Blink the caret twice a second while the seed is being typed.
                let blink = (get_time() * 2.0) as i64 % 2 == 0;
                hud::draw_title(
                    self.mode,
                    &self.seed_input,
                    self.records.best(self.mode, self.parsed_seed()),
                    blink,
                    font,
                );
            }
            Screen::Loading => {}
            Screen::Racing => self.draw_race_hud(camera3d),
            Screen::Results => {
                let splits: Vec<f32> = self.course.flags.iter().filter_map(|f| f.split).collect();
                hud::draw_results(
                    self.final_position,
                    self.finish_time,
                    self.records.best(self.course.mode, self.seed),
                    self.new_record,
                    &splits,
                    font,
                );
            }
        }
    }

    fn draw_race_hud(&self, camera3d: &Camera3D) {
        let minimap = (!self.minimap_line.is_empty()).then(|| hud::Minimap {
            line: &self.minimap_line,
            player: Vec2::new(self.vehicle.pos.x, self.vehicle.pos.z),
            rivals: self
                .cpu_drivers
                .iter()
                .map(|d| {
                    (
                        Vec2::new(d.vehicle.pos.x, d.vehicle.pos.z),
                        Color::new(d.colour.x, d.colour.y, d.colour.z, 1.0),
                    )
                })
                .collect(),
            target: self.course.target().map(|f| Vec2::new(f.pos.x, f.pos.z)),
        });
        let info = HudInfo {
            minimap,
            position: self.race_position().filter(|&(_, field)| field > 1),
            clock: self.clock,
            speed_kmh: self.vehicle.speed() * 3.6,
            flags_taken: self.course.next,
            flags_total: self.course.flags.len(),
            target_noun: self.course.mode.target(),
            seed: self.seed,
            best: self.records.best(self.course.mode, self.seed),
            target: self.course.target().map(|flag| flag.pos),
            buggy: self.vehicle.pos,
            camera: camera3d,
            camera_label: if self.noclip {
                "NOCLIP"
            } else {
                self.camera.mode.label()
            },
            fps: self.fps,
            debug: self.show_debug.then(|| hud::DebugInfo {
                throttle: self.last_controls.throttle,
                steer: self.last_controls.steer,
                boost: self.last_controls.boost,
                handbrake: self.last_controls.handbrake,
                grounded: self.vehicle.grounded_wheels(),
                boost_charge: self.vehicle.boost,
                position: self.vehicle.pos,
            }),
            message: self.countdown_message().or_else(|| self.message.clone()),
            airtime: self.airtime,
            boost: self.vehicle.boost,
            boosting: self.vehicle.boosting,
            paused: self.paused,
            font: self.font.as_ref(),
        };
        hud::draw_race_hud(&info);
    }

    /// Draws the F4 field inspector instead of the usual scene: a straight-down
    /// orthographic view of the whole generated arena, coloured by whichever
    /// `WorldField` layer is selected.
    ///
    /// Bypasses `gfx::Renderer` entirely - the shadow pass, reflection pass and
    /// bloom chain all exist to light a scene, and there is nothing to light
    /// here, just raw field data drawn with macroquad's default vertex-coloured
    /// material. That keeps this a self-contained detour from the normal draw
    /// path rather than another mode threaded through the whole pipeline.
    fn draw_field_view(&mut self) {
        clear_background(BLACK);

        let field = self.terrain.field();
        let half_extent = debugview::layer_half_extent(field, self.field_view.layer);
        let mesh = debugview::build_mesh(field, self.field_view.layer);

        set_camera(&debugview::top_down_camera(half_extent));
        draw_mesh(&mesh);
        set_default_camera();

        hud::draw_field_view_hud(self.field_view.layer.label(), self.font.as_ref());
    }

    /// The "3 / 2 / 1" banner, which takes priority over any other message.
    fn countdown_message(&self) -> Option<(String, f32)> {
        (self.countdown > 0.0).then(|| (format!("{}", self.countdown.ceil() as i32), 1.0))
    }

    fn parsed_seed(&self) -> u64 {
        self.seed_input.parse().unwrap_or(0)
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

/// Magnitudes fanned out from a base heading, checked in order of increasing
/// deviation so the first clear one is also the straightest. Wide enough
/// (past 90 degrees) to turn back along a shoreline that runs across the
/// whole line to the flag rather than just dodging its near edge. Radians.
const AVOIDANCE_MAGNITUDES: [f32; 5] = [0.3, 0.6, 0.9, 1.3, 1.8];

/// Spacing between samples taken along a candidate heading, in metres. Finer
/// than a car-length so a probe can't jump clean over a narrow spit of water.
const AVOIDANCE_STEP: f32 = 5.0;

/// How far ahead to look for water when picking a heading, in metres.
///
/// Scales with speed: a crawling buggy only needs to see a few car-lengths
/// ahead, but at anything near top speed it needs several seconds of warning
/// to actually turn before it reaches the shore instead of steering into the
/// lake it just spotted.
fn avoidance_lookahead(speed: f32) -> f32 {
    (speed * 2.0 + 15.0).min(90.0)
}

/// Whether every sample along the ray from `pos` towards `dir` out to
/// `lookahead` stays clear of water.
fn path_is_dry(terrain: &Terrain, pos: Vec2, dir: Vec2, lookahead: f32) -> bool {
    clear_distance(terrain, pos, dir, lookahead) >= lookahead
}

/// How far the ray from `pos` towards `dir` gets before hitting water, capped
/// at `lookahead`. Equal to `lookahead` itself when the whole ray is dry.
fn clear_distance(terrain: &Terrain, pos: Vec2, dir: Vec2, lookahead: f32) -> f32 {
    let steps = (lookahead / AVOIDANCE_STEP).ceil() as u32;
    for step in 1..=steps {
        let distance = (step as f32 * AVOIDANCE_STEP).min(lookahead);
        let probe = pos + dir * distance;
        if terrain.is_underwater(probe.x, probe.y) {
            return distance - AVOIDANCE_STEP;
        }
    }
    lookahead
}

/// How far along the road a route-following driver aims, in metres. Grows with
/// speed so a fast car looks far enough ahead to set up for a bend instead of
/// weaving about the centreline.
fn route_lookahead(speed: f32) -> f32 {
    (10.0 + speed * 0.7).min(45.0)
}

/// How hard a route-following driver pushes: the sideways acceleration, in
/// m/s^2, it plans its corners for, and the deceleration it counts on when
/// braking for one. Road grip is well above open ground's, but a car right at
/// the limit runs wide at the first bump, so even the quickest driver leaves a
/// margin.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    pub corner: f32,
    pub braking: f32,
    /// Preferred distance from the centreline, in metres (positive to the
    /// right), so the field spreads across the road.
    pub lane: f32,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            corner: 10.0,
            braking: 8.0,
            lane: 0.0,
        }
    }
}

/// For a driver that has taken every checkpoint of a lap: the checkpoint to
/// carry on round towards and an easy pace. Anything else is unchanged.
pub fn cool_down(course: &Course, next: usize, pace: Pace) -> (usize, Pace) {
    let len = course.flags.len();
    let lap = course.route.as_ref().is_some_and(|r| r.is_closed());
    if lap && len > 0 && next >= len {
        (
            next % len,
            Pace {
                corner: 5.0,
                braking: 4.0,
                ..pace
            },
        )
    } else {
        (next, pace)
    }
}

/// CPU driver `index`'s pace on `seed`: spread between a cautious and a
/// committed driver, the same every time the seed is raced.
pub fn cpu_pace(seed: u64, index: usize) -> Pace {
    let roll = noise::hash01(index as i32, 17, seed ^ 0xD21E_5EED);
    // Measured with `--race-sim`: up to about 13 m/s^2 the autopilot never
    // leaves the carriageway on any circuit tried; at 16 it starts to.
    let side = if index.is_multiple_of(2) { 1.0 } else { -1.0 };
    Pace {
        corner: 9.0 + roll * 4.0,
        braking: 7.0 + roll * 2.0,
        lane: side * (0.8 + noise::hash01(index as i32, 29, seed) * 2.0),
    }
}

/// The fastest a route-following driver should be going right now, in m/s,
/// given how the road ahead turns (see [`course::RouteGuide::turns`]).
///
/// Each stretch of road has a corner speed - `sqrt(accel * radius)`, from how
/// sharply it turns - and the car has to be able to brake down to it by the time
/// it gets there, so a corner further off allows more speed now than one right
/// ahead. Steering alone cannot save a car that carries straight-line speed
/// into a tight bend: it runs wide, leaves the road and ends up bouncing about
/// on the verge, so the speed has to be right before the turn-in.
fn safe_speed(turns: &[f32], pace: Pace) -> f32 {
    turns
        .iter()
        .enumerate()
        .map(|(index, &turn)| {
            let distance = (index + 1) as f32 * course::TURN_STEP;
            let curvature = (turn / course::TURN_STEP).max(1e-4);
            let corner_squared = pace.corner / curvature;
            (corner_squared + 2.0 * pace.braking * distance).sqrt()
        })
        .fold(f32::INFINITY, f32::min)
}

/// Drives the buggy towards the active flag.
pub fn autopilot(vehicle: &Vehicle, course: &Course, terrain: &Terrain) -> Controls {
    autopilot_towards(vehicle, course, terrain, course.next, Pace::default(), &[])
}

/// Keeps the cars from driving through each other: any two closer than a
/// car's width are pushed apart, and their closing speed along the line
/// between them is traded off (a soft, mostly inelastic knock). Returns the
/// hardest knock the first car took, in m/s.
pub fn collide_cars(cars: &mut [&mut Vehicle]) -> f32 {
    /// Centre-to-centre distance at which two cars touch, in metres: a
    /// circle a little wider than the chassis is broad.
    const CONTACT: f32 = 2.3;
    const RESTITUTION: f32 = 0.25;
    let mut first_impact: f32 = 0.0;
    for i in 0..cars.len() {
        let (head, tail) = cars.split_at_mut(i + 1);
        let a = &mut head[i];
        for b in tail.iter_mut() {
            let delta = Vec2::new(b.pos.x - a.pos.x, b.pos.z - a.pos.z);
            let distance = delta.length();
            if distance >= CONTACT || distance < 1e-4 || (b.pos.y - a.pos.y).abs() > 1.6 {
                continue;
            }
            let n = delta / distance;
            let push = (CONTACT - distance) * 0.5;
            a.pos.x -= n.x * push;
            a.pos.z -= n.y * push;
            b.pos.x += n.x * push;
            b.pos.z += n.y * push;
            let closing = Vec2::new(a.vel.x - b.vel.x, a.vel.z - b.vel.z).dot(n);
            if closing > 0.0 {
                let j = closing * (1.0 + RESTITUTION) * 0.5;
                a.vel.x -= n.x * j;
                a.vel.z -= n.y * j;
                b.vel.x += n.x * j;
                b.vel.z += n.y * j;
                if i == 0 {
                    first_impact = first_impact.max(closing);
                }
            }
        }
    }
    first_impact
}

/// Widest a route-following driver lets its line stray from the centreline,
/// in metres: the carriageway is 9 m each side, less the car and a margin.
const MAX_LINE_OFFSET: f32 = 5.5;
/// How far ahead, in metres, a driver watches for a car in its way.
const TRAFFIC_LOOKAHEAD: f32 = 28.0;
/// Side-by-side spacing a driver keeps when passing, centre to centre.
const PASSING_GAP: f32 = 3.6;

/// The line a route-following driver takes past the traffic ahead: its own
/// preferred `lane` if that is clear, otherwise beside whichever car is in
/// the way, on the side with more road. Also how much throttle to allow:
/// `1.0` for a clear road, less when closing on a car with no room to pass.
fn line_through_traffic(
    vehicle: &Vehicle,
    guide: &course::RouteGuide,
    lane: f32,
    traffic: &[(Vec3, Vec3)],
) -> (f32, f32) {
    let right = Vec2::new(-guide.dir.y, guide.dir.x);
    let me = Vec2::new(vehicle.pos.x, vehicle.pos.z);
    let my_speed = Vec2::new(vehicle.vel.x, vehicle.vel.z).dot(guide.dir);
    let mut offset = lane;
    let mut lift: f32 = 1.0;
    // Every car near enough to matter: alongside, or ahead within reach.
    let mut near: Vec<(f32, f32, f32)> = traffic
        .iter()
        .filter_map(|&(pos, vel)| {
            let rel = Vec2::new(pos.x, pos.z) - me;
            let along = rel.dot(guide.dir);
            let side = guide.lateral + rel.dot(right);
            let closing = my_speed - Vec2::new(vel.x, vel.z).dot(guide.dir);
            (along > -4.0 && along < TRAFFIC_LOOKAHEAD && (pos.y - vehicle.pos.y).abs() < 3.0)
                .then_some((along, side, closing))
        })
        .collect();
    near.sort_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
    for &(along, side, closing) in &near {
        if (offset - side).abs() >= PASSING_GAP {
            continue;
        }
        if along < 4.0 {
            // Alongside: hold the gap on whichever side this car already is.
            let mine = if guide.lateral >= side { 1.0 } else { -1.0 };
            offset = side + mine * PASSING_GAP;
            continue;
        }
        // Ahead: pass on whichever side leaves more road, unless a car
        // alongside already holds that side.
        let left = side - PASSING_GAP;
        let right = side + PASSING_GAP;
        let blocked = |line: f32| {
            near.iter()
                .any(|&(a, s, _)| a.abs() < 4.0 && (line - s).abs() < PASSING_GAP * 0.9)
        };
        let mut options = [left, right];
        options.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
        match options
            .iter()
            .find(|&&line| line.abs() <= MAX_LINE_OFFSET && !blocked(line))
        {
            Some(&line) => offset = line,
            None => {
                // No room either side: tuck in behind and wait.
                if closing > 0.0 {
                    lift = lift.min(((along - 6.0) / 10.0).clamp(0.0, 1.0));
                }
            }
        }
    }
    (offset.clamp(-MAX_LINE_OFFSET, MAX_LINE_OFFSET), lift)
}

/// Drives the buggy towards flag `next`.
///
/// Deliberately simple: aim at the flag, steering around any water in the
/// way, and lift off when badly out of shape. It exists to exercise the
/// simulation, not to set records. On a road race it aims at a point a little
/// way along the road instead, and trusts the road to keep it dry.
pub fn autopilot_towards(
    vehicle: &Vehicle,
    course: &Course,
    terrain: &Terrain,
    next: usize,
    pace: Pace,
    traffic: &[(Vec3, Vec3)],
) -> Controls {
    let Some(flag) = course.flags.get(next) else {
        return Controls::default();
    };

    let pos = Vec2::new(vehicle.pos.x, vehicle.pos.z);
    let to_flag = Vec2::new(flag.pos.x - vehicle.pos.x, flag.pos.z - vehicle.pos.z);
    let flag_dir = to_flag.normalize_or(Vec2::new(0.0, 1.0));
    let heading = vehicle.forward();
    let facing = Vec2::new(heading.x, heading.z).normalize_or(flag_dir);

    let lookahead = route_lookahead(vehicle.speed());
    let mut lift = 1.0;
    let guide = course
        .route_guide(pos, next, lookahead, 0.0)
        .and_then(|centre| {
            // A preferred lane is for the straights: through a bend every
            // driver comes back towards the middle of the road.
            let bend: f32 = centre.turns[..3].iter().sum();
            let lane = pace.lane * (1.0 - (bend * 2.5).min(1.0));
            let (offset, allowed) = line_through_traffic(vehicle, &centre, lane, traffic);
            lift = allowed;
            course.route_guide(pos, next, lookahead, offset)
        });
    let desired = if let Some(guide) = &guide {
        (guide.aim - pos).normalize_or(flag_dir)
    } else if terrain.is_underwater(pos.x, pos.y) {
        // Already in the water: the logic below only prevents driving in, it
        // does nothing once that has already happened. Head straight for the
        // nearest shore instead of continuing towards a flag that is likely
        // still across the lake. This only actually steers anything while the
        // wheels still touch bottom - once genuinely afloat, the vehicle
        // treats itself as airborne and stops taking steering input at all,
        // so getting fished out at that point is down to the drowning
        // recovery rather than the autopilot.
        let shore = terrain.nearest_dry_land(pos.x, pos.y);
        (shore - pos).normalize_or(flag_dir)
    } else {
        let lookahead = avoidance_lookahead(vehicle.speed());
        if path_is_dry(terrain, pos, flag_dir, lookahead) {
            flag_dir
        } else {
            // Water blocks the direct line to the flag. Fan out from the way
            // the car is *already pointing* - not from the bearing to the
            // flag - and commit to the smallest deviation that stays dry.
            //
            // Fanning from the flag bearing instead seems more direct, but
            // that bearing swings around fast as the car closes in, so the
            // smallest clear deviation it finds can flip from a gentle nudge
            // to a near U-turn one physics step apart. A car doing 15 m/s
            // cannot act on that in the distance left before the water - it
            // just carries on mostly forward under its own momentum and ends
            // up in the lake anyway. Current heading barely moves step to
            // step, so anchoring here keeps every correction a small,
            // physically achievable nudge from whatever the car is already
            // doing, and the chosen heading rotates smoothly as the car
            // actually turns into it, which is what skirts the shore instead
            // of beaching on it.
            //
            // Ties are broken towards whichever side the flag is on, so the
            // detour still drifts back towards the flag rather than away.
            //
            // A lake wide enough that nothing in the fan gets fully clear
            // (a shoreline running the whole width of the search, rather than
            // a headland poking into the direct line) used to fall back to
            // aiming straight at the flag - which is exactly the direction
            // already known to be wet. Tracking the *distance* each candidate
            // stays dry, not just whether it fully clears, means that even
            // then the car turns to nose along whichever heading buys it the
            // most room, instead of driving flat out into the water it
            // cannot get around.
            let facing_angle = facing.y.atan2(facing.x);
            let side = (facing.x * flag_dir.y - facing.y * flag_dir.x).signum();
            let side = if side == 0.0 { 1.0 } else { side };

            let mut chosen = facing;
            let mut best = clear_distance(terrain, pos, facing, lookahead);
            'search: for &magnitude in &AVOIDANCE_MAGNITUDES {
                for offset in [side * magnitude, -side * magnitude] {
                    let angle = facing_angle + offset;
                    let candidate = Vec2::new(angle.cos(), angle.sin());
                    let clear = clear_distance(terrain, pos, candidate, lookahead);
                    if clear > best {
                        best = clear;
                        chosen = candidate;
                    }
                    if clear >= lookahead {
                        break 'search;
                    }
                }
            }
            chosen
        }
    };

    // Signed angle from where we are pointing to where we want to go, positive
    // when the target direction is off to the right.
    let error = (facing.x * desired.y - facing.y * desired.x)
        .atan2(facing.x * desired.x + facing.y * desired.y);
    let steer = (error * 2.0).clamp(-1.0, 1.0);

    // On the road, brake for a bend ahead until the car is at a speed it can
    // take it at.
    let too_fast = guide
        .as_ref()
        .is_some_and(|guide| vehicle.speed() > safe_speed(&guide.turns, pace));

    // Back off the power when pointing well away from the flag, so the car can
    // actually turn instead of understeering past it.
    let throttle = if too_fast {
        -0.6
    } else if error.abs() > 1.2 && vehicle.speed() > 14.0 {
        -0.4
    } else if lift < 0.35 {
        -0.3
    } else {
        lift
    };

    // Airborne, the steering axis becomes roll - so let go of it, or the
    // autopilot barrel-rolls itself on every jump.
    let airborne = vehicle.airborne();

    // Boost on the straights: only when pointing more or less at the flag.
    Controls {
        throttle,
        steer: if airborne { 0.0 } else { steer },
        handbrake: false,
        air_pitch: 0.0,
        boost: !airborne && !too_fast && error.abs() < 0.4 && lift >= 1.0,
    }
}

/// Maps the keyboard to normalised driver inputs.
///
/// Steering and pitch share the same keys: on the ground they steer and drive,
/// in the air they roll and pitch the chassis.
///
/// Several keys are accepted per action because the backend reports layout
/// keycodes, not physical positions. On AZERTY the key where QWERTY has `W` is
/// labelled `Z`, and the one where QWERTY has `A` is `Q`, so a QWERTY-only
/// mapping leaves a French keyboard unable to accelerate or turn left. Arrow
/// keys work on every layout and are the reliable fallback.
fn read_controls(gilrs: Option<&Gilrs>) -> Controls {
    /// WASD, ZQSD (AZERTY), and the arrow keys.
    const FORWARD: &[KeyCode] = &[KeyCode::W, KeyCode::Z, KeyCode::Up];
    const BACKWARD: &[KeyCode] = &[KeyCode::S, KeyCode::Down];
    const LEFT: &[KeyCode] = &[KeyCode::A, KeyCode::Q, KeyCode::Left];
    const RIGHT: &[KeyCode] = &[KeyCode::D, KeyCode::Right];

    let axis = |positive: &[KeyCode], negative: &[KeyCode]| {
        let mut value = 0.0;
        if positive.iter().any(|&key| is_key_down(key)) {
            value += 1.0;
        }
        if negative.iter().any(|&key| is_key_down(key)) {
            value -= 1.0;
        }
        value
    };

    let throttle = axis(FORWARD, BACKWARD);
    let keyboard = Controls {
        throttle,
        steer: axis(RIGHT, LEFT),
        handbrake: is_key_down(KeyCode::Space),
        boost: is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift),
        // Nose up on throttle, nose down on brake - the natural mapping when you
        // are already holding the accelerator off a jump.
        air_pitch: throttle,
    };

    let Some(gamepad) = read_gamepad_controls(gilrs) else {
        return keyboard;
    };

    // Keyboard and gamepad simply add: either one alone drives normally, and
    // pressing both at once just saturates at full deflection instead of one
    // silently overriding the other.
    let throttle = (keyboard.throttle + gamepad.throttle).clamp(-1.0, 1.0);
    Controls {
        throttle,
        steer: (keyboard.steer + gamepad.steer).clamp(-1.0, 1.0),
        handbrake: keyboard.handbrake || gamepad.handbrake,
        boost: keyboard.boost || gamepad.boost,
        air_pitch: throttle,
    }
}

/// Maps the first connected gamepad to normalised driver inputs, or `None` if
/// no backend is available or no pad is connected.
///
/// Steering comes from the left stick's analog deflection. Throttle and brake
/// are the analog triggers rather than digital buttons, so easing off the gas
/// into a corner works the way it does with a real pedal. The shoulder
/// buttons are left free for handbrake and boost, matching the arcade-racer
/// convention of "triggers accelerate, bumpers do everything else".
fn read_gamepad_controls(gilrs: Option<&Gilrs>) -> Option<Controls> {
    /// Small stick deflections are noise, not intent - every physical stick
    /// rests slightly off-centre.
    const DEADZONE: f32 = 0.15;

    let gilrs = gilrs?;
    let (_, gamepad) = gilrs.gamepads().find(|(_, pad)| pad.is_connected())?;

    let deadzone = |value: f32| if value.abs() < DEADZONE { 0.0 } else { value };
    let trigger = |button| {
        gamepad
            .button_data(button)
            .map(|data| data.value())
            .unwrap_or(0.0)
    };

    let steer = deadzone(gamepad.value(Axis::LeftStickX));
    let throttle = trigger(Button::RightTrigger2) - trigger(Button::LeftTrigger2);

    Some(Controls {
        throttle,
        steer,
        handbrake: gamepad.is_pressed(Button::LeftTrigger),
        boost: gamepad.is_pressed(Button::RightTrigger),
        air_pitch: throttle,
    })
}

/// Command line options.
struct Options {
    seed: Option<u64>,
    /// Print a summary of the seed's world and exit without opening a window.
    inspect: bool,
    /// Skip the title screen and let the autopilot drive the course.
    demo: bool,
    /// Lay the course out along the road network instead of over open
    /// country. Applies to `--inspect` and to the game itself.
    road_race: bool,
    /// Run the headless handling benchmark instead of opening a window.
    bench: Option<usize>,
    /// Seconds each benchmark buggy drives for.
    bench_seconds: f32,
    /// Time pregeneration phases and print them, instead of opening a window.
    pregen_bench: bool,
    /// Print chunk mesh geometry stats (vertices, indices, largest mesh) for
    /// the primed radius and exit, instead of opening a window.
    geom_stats: bool,
    /// Fly a scripted camera path over the course, timing steady-state frame
    /// times at each stop and saving a screenshot, then exit.
    render_bench: bool,
    /// Fly to each biome archetype's most representative point and save a
    /// screenshot of each, then exit.
    biome_tour: bool,
    /// Fly to a handful of representative road spots (a tight curve, the
    /// steepest grade, the road nearest the origin) and save an oblique and
    /// a driver-height screenshot of each, then exit.
    road_tour: bool,
    /// Fly a camera along the longest road at driving speed, streaming
    /// chunks as it goes, and report frame-time percentiles - the
    /// hitching a standing benchmark cannot see.
    road_flight: bool,
    /// Draw roads with the old grid-based corridor tessellation instead of
    /// the dedicated ribbon mesh (`ribbon`), for A/B comparison.
    no_ribbon: bool,
    /// Print the routed road network's site and edge stats for both cost
    /// profiles and exit, instead of opening a window.
    road_stats: bool,
    /// Print every settlement grown from the road network - site count,
    /// block/parcel counts - and exit, instead of opening a window.
    settlement_stats: bool,
    /// Skip the title screen and start straight in noclip at this eye
    /// position and look orientation - `x,y,z,yaw,pitch`, the exact fields
    /// a screenshot filename already carries (see `save_screenshot`), so
    /// one can be pasted straight back in without re-deriving anything.
    spawn_at: Option<[f32; 5]>,
    /// With `--spawn-at`: prime the chunks, save one screenshot from there
    /// and exit, so a reported spot can be re-shot without a keypress.
    shot: bool,
    /// Save a top-down PNG map of the world and course, then exit.
    map: bool,
    /// Drive the road race headless with the autopilot on this many seeds.
    race_sim: Option<u64>,
    /// Screenshot the road race from a driver's eye all round the lap.
    race_tour: bool,
    /// Save the baked detail textures as PNGs and exit.
    textures: bool,
}

fn parse_args() -> Options {
    let mut options = Options {
        seed: None,
        inspect: false,
        demo: false,
        road_race: false,
        bench: None,
        bench_seconds: 60.0,
        pregen_bench: false,
        geom_stats: false,
        render_bench: false,
        biome_tour: false,
        road_tour: false,
        road_flight: false,
        no_ribbon: false,
        road_stats: false,
        settlement_stats: false,
        spawn_at: None,
        shot: false,
        map: false,
        race_sim: None,
        race_tour: false,
        textures: false,
    };
    let mut args = std::env::args().skip(1);
    // Holds an argument consumed while probing for an optional value.
    let mut leftover: Option<String> = None;

    while let Some(arg) = leftover.take().or_else(|| args.next()) {
        match arg.as_str() {
            "--seed" => options.seed = args.next().and_then(|value| value.parse().ok()),
            "--inspect" => options.inspect = true,
            "--demo" => options.demo = true,
            "--road-race" => options.road_race = true,
            "--pregen-bench" => options.pregen_bench = true,
            "--geom-stats" => options.geom_stats = true,
            "--render-bench" => options.render_bench = true,
            "--biome-tour" => options.biome_tour = true,
            "--road-tour" => options.road_tour = true,
            "--road-flight" => options.road_flight = true,
            "--no-ribbon" => options.no_ribbon = true,
            "--shot" => options.shot = true,
            "--map" => options.map = true,
            "--race-tour" => options.race_tour = true,
            "--textures" => options.textures = true,
            "--race-sim" => {
                options.race_sim = Some(args.next().and_then(|v| v.parse().ok()).unwrap_or(10));
            }
            "--road-stats" => options.road_stats = true,
            "--settlement-stats" => options.settlement_stats = true,
            "--spawn-at" => {
                options.spawn_at = args.next().and_then(|value| parse_spawn_at(&value));
            }
            // Fleet size is optional; 16 matches a typical core count.
            "--bench" => {
                options.bench = Some(16);
                if let Some(count) = args.next() {
                    match count.parse() {
                        Ok(count) => options.bench = Some(count),
                        // Not a number: it belongs to the next flag, not to us.
                        Err(_) => leftover = Some(count),
                    }
                }
            }
            "--seconds" => {
                options.bench_seconds = args.next().and_then(|v| v.parse().ok()).unwrap_or(60.0);
            }
            other => {
                if let Some(value) = other.strip_prefix("--seed=") {
                    options.seed = value.parse().ok();
                }
            }
        }
    }
    options
}

/// Parses `--spawn-at`'s `x,y,z,yaw,pitch` argument, `None` on anything that
/// isn't exactly 5 comma-separated numbers - silently falling back to the
/// title screen on a malformed value is friendlier than panicking over a
/// typo in a value that's almost always pasted from a screenshot filename.
fn parse_spawn_at(value: &str) -> Option<[f32; 5]> {
    let parts: Vec<f32> = value
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    parts.try_into().ok()
}

#[cfg(test)]
mod spawn_at_tests {
    use super::parse_spawn_at;

    #[test]
    fn parses_five_comma_separated_numbers() {
        assert_eq!(
            parse_spawn_at("232,44,-81,-135,-29"),
            Some([232.0, 44.0, -81.0, -135.0, -29.0])
        );
    }

    #[test]
    fn rejects_the_wrong_field_count() {
        assert_eq!(parse_spawn_at("1,2,3,4"), None);
        assert_eq!(parse_spawn_at("1,2,3,4,5,6"), None);
        assert_eq!(parse_spawn_at(""), None);
    }

    #[test]
    fn rejects_a_non_numeric_field() {
        assert_eq!(parse_spawn_at("1,2,three,4,5"), None);
    }

    #[test]
    fn tolerates_stray_whitespace_around_fields() {
        // A value copied out of a terminal or a screenshot filename by hand
        // can easily pick up a stray space after a comma.
        assert_eq!(
            parse_spawn_at(" 1, 2, 3, 4, 5 "),
            Some([1.0, 2.0, 3.0, 4.0, 5.0])
        );
    }
}

/// Prints the layout of a seed's course, for checking a map without driving it.
fn inspect(seed: u64, mode: Mode) {
    let pregen_start = std::time::Instant::now();
    let terrain = Terrain::new(seed);
    let pregen_elapsed = pregen_start.elapsed();
    let course = Course::generate_for(mode, seed, &terrain);

    println!("seed {seed}");
    match &course.route {
        Some(route) => println!(
            "{}: {} of {:.0} m",
            course.mode.label(),
            if route.is_closed() {
                "lap"
            } else {
                "there and back"
            },
            route.length()
        ),
        None if mode != course.mode => println!(
            "{}: no raceable road, fell back to {}",
            mode.label(),
            course.mode.label()
        ),
        None => println!("{}", course.mode.label()),
    }
    println!(
        "start ({:.1}, {:.1}) ground {:.1} m  slope {:.2}, water at {:.1} m",
        course.start.x,
        course.start.z,
        terrain.height(course.start.x, course.start.z),
        terrain.steepness(course.start.x, course.start.z),
        config::WATER_LEVEL
    );
    for (index, flag) in course.flags.iter().enumerate() {
        let previous = if index == 0 {
            course.start
        } else {
            course.flags[index - 1].pos
        };
        let leg = Vec2::new(flag.pos.x - previous.x, flag.pos.z - previous.z).length();
        println!(
            "flag {:>2}  ({:>7.1}, {:>7.1})  height {:>6.1} m  slope {:.2}  leg {:>6.1} m",
            index + 1,
            flag.pos.x,
            flag.pos.z,
            flag.pos.y,
            terrain.steepness(flag.pos.x, flag.pos.z),
            leg
        );
    }

    println!();
    println!("pregen: {:.3} ms", pregen_elapsed.as_secs_f64() * 1000.0);
    println!(
        "field content hash: {:016x}",
        terrain.field().content_hash()
    );
    print_field_stats(terrain.field());
}

/// Prints resolution and extent for every `WorldField` layer that exists
/// today, plus the sparse overlay's cell count.
///
/// Extend this - not `inspect` itself - when a later generation pass adds a
/// layer or a summary statistic worth reporting on: network length and
/// settlement count once roads exist (#31/#32), a tree count once scenery is
/// baked into the field rather than scattered per chunk. A per-archetype
/// biome split is a natural next addition now that biome provinces (#30) are
/// live, just not one this pass added. Each is one more `println!` here.
fn print_field_stats(field: &WorldField) {
    println!("world field layers:");
    print_grid_stats("height residual", field.height_residual());
    print_grid_stats("flow accumulation", field.flow());
    print_grid_stats("surface class", field.surface());
    print_grid_stats("biome weights", field.biome());
    println!(
        "  {:<18} {} cells stamped",
        "overlay (sparse)",
        field.overlay().len()
    );

    // Future stats, once the passes that produce them land:
    // println!("  road network length   ... m");     // #31/#32
    // println!("  settlement count      ...");        // later
    // println!("  biome split   alpine .. / mesa .. / ..."); // decode field.biome() per archetype
    // println!("  tree count            ...");         // later
}

fn print_grid_stats<T: Copy>(name: &str, grid: &Grid<T>) {
    println!(
        "  {name:<18} {res}x{res} cells  {spacing:.1} m spacing  {extent:.0} m extent",
        name = name,
        res = grid.resolution(),
        spacing = grid.spacing(),
        extent = grid.half_extent() * 2.0
    );
}

/// Looks for a display font on the host system, preferring Impact - the game
/// shipped no bundled font, so its HUD ran on macroquad's built-in bitmap
/// font, which reads as programmer-art placeholder text rather than a title
/// screen. Rather than embed a font file (and its licence) in the binary,
/// this reaches for whatever the OS already has installed and falls back
/// through a couple of plain, widely available sans-serifs before giving up
/// and leaving the built-in font in place.
async fn load_display_font() -> Option<Font> {
    #[cfg(target_os = "windows")]
    const CANDIDATES: &[&str] = &[
        "C:/Windows/Fonts/impact.ttf",
        "C:/Windows/Fonts/arialbd.ttf",
        "C:/Windows/Fonts/segoeuib.ttf",
    ];
    #[cfg(target_os = "macos")]
    const CANDIDATES: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Impact.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/System/Library/Fonts/Supplemental/Helvetica Neue Bold.ttf",
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    ];

    for path in CANDIDATES {
        if let Ok(font) = load_ttf_font(path).await {
            return Some(font);
        }
    }
    None
}

/// Prints chunk mesh geometry stats over the primed streaming radius, for
/// weighing scenery changes (trees, in particular) against the batch buffer
/// (`MAX_BATCH_VERTICES`/`MAX_BATCH_INDICES` above) and the per-mesh `u16`
/// index ceiling `mesh.rs` documents - both quiet failure modes a triangle
/// count alone would not surface, since a mesh past either just renders
/// wrong or drops geometry rather than panicking.
fn geom_stats(seed: u64) {
    let terrain = Terrain::new(seed);
    let sun = gfx::sun_direction(34.0, 63.0);
    let tuning = Tuning::load();

    let near_spec = ChunkSpec::lod0_tuned(
        tuning.near_view_radius.round() as i32,
        tuning.scenery_view_radius,
    );
    let mut near = ChunkCache::with_spec(terrain.seed, sun, near_spec);
    near.prime(&terrain, Vec3::ZERO, sun);

    let far_spec = ChunkSpec::lod1_tuned(
        tuning.far_view_radius.round() as i32,
        tuning.far_height_bias,
        tuning.far_height_bias_steep,
        near_spec.radius as f32 * near_spec.tile_size,
    );
    let mut far = ChunkCache::with_spec(terrain.seed, sun, far_spec);
    far.prime(&terrain, Vec3::ZERO, sun);

    println!("geometry stats for seed {seed}");
    // Per-LOD level, not just a combined total: the near and far rings carry
    // very different per-tile costs (full tessellation + scenery vs. coarse
    // terrain-only), so a regression confined to one ring would wash out
    // against the other's much larger tile count in a single blended number.
    print_mesh_stats("LOD0 (near ring)", near.meshes());
    print_mesh_stats("LOD1 (far ring)", far.meshes());
    print_mesh_stats("combined", near.meshes().chain(far.meshes()));
}

/// Prints the same total/average/largest breakdown [`geom_stats`] has always
/// reported, against whatever mesh set the caller hands it - one LOD level,
/// or several chained together for a combined total.
fn print_mesh_stats<'a>(label: &str, meshes: impl Iterator<Item = &'a Mesh>) {
    let mut chunk_count = 0usize;
    let mut total_vertices = 0usize;
    let mut total_indices = 0usize;
    let mut max_vertices = 0usize;
    let mut max_indices = 0usize;

    for mesh in meshes {
        chunk_count += 1;
        total_vertices += mesh.vertices.len();
        total_indices += mesh.indices.len();
        max_vertices = max_vertices.max(mesh.vertices.len());
        max_indices = max_indices.max(mesh.indices.len());
    }

    println!("  {label}: {chunk_count} chunks");
    println!(
        "    total   {total_vertices:>8} vertices  {total_indices:>8} indices  {:>10} triangles",
        total_indices / 3
    );
    println!(
        "    average {:>8} vertices  {:>8} indices per chunk",
        total_vertices / chunk_count.max(1),
        total_indices / chunk_count.max(1)
    );
    println!(
        "    largest {max_vertices:>8} vertices  {max_indices:>8} indices  \
         ({:.0}% of the {MAX_BATCH_VERTICES}-vertex batch buffer, \
         {:.0}% of the 65536-vertex u16 index ceiling)",
        max_vertices as f32 / MAX_BATCH_VERTICES as f32 * 100.0,
        max_vertices as f32 / 65536.0 * 100.0
    );
}

/// Prints [`world::roads`]'s routed network for `seed` under both cost
/// profiles and exits - the routing-only counterpart to `--geom-stats`, for
/// a pass with no mesh of its own yet to measure (#32 is what gives it
/// one). Reports what [`world::roads::generate`] actually produced: how
/// many sites of each kind, how many edges the minimum-spanning-tree-plus-
/// loops topology kept, and the network's total simplified length and
/// average edge cost - enough to sanity-check a change to the site
/// scoring, the cost weights, or the topology step without needing #32's
/// tessellation to exist first.
fn road_stats(seed: u64) {
    let terrain = Terrain::new(seed);
    println!("road network stats for seed {seed}");

    for profile in [&roads::GRADED, &roads::TRACK] {
        let network = roads::generate(&terrain, profile);

        let mut passes = 0usize;
        let mut fords = 0usize;
        let mut valley_floors = 0usize;
        for site in &network.sites {
            match site.kind {
                roads::SiteKind::Pass => passes += 1,
                roads::SiteKind::Ford => fords += 1,
                roads::SiteKind::ValleyFloor => valley_floors += 1,
            }
        }

        let total_length: f32 = network
            .edges
            .iter()
            .map(|e| {
                e.polyline
                    .windows(2)
                    .map(|w| w[0].distance(w[1]))
                    .sum::<f32>()
            })
            .sum();
        let total_cost: f32 = network.edges.iter().map(|e| e.cost).sum();
        let average_cost = if network.edges.is_empty() {
            0.0
        } else {
            total_cost / network.edges.len() as f32
        };

        let stamp_start = std::time::Instant::now();
        let overlay = world::road_geometry::stamp_network(&terrain, &network, profile);
        let stamp_seconds = stamp_start.elapsed().as_secs_f64();

        let nearest_site = network
            .sites
            .iter()
            .min_by(|a, b| a.pos.length().partial_cmp(&b.pos.length()).unwrap());

        println!(
            "  {}: {} sites (pass {passes}, ford {fords}, valley floor {valley_floors}), \
             {} edges, {total_length:.0} m total length, avg cost/edge {average_cost:.1}, \
             {} overlay cells stamped in {:.3} ms",
            profile.name,
            network.sites.len(),
            network.edges.len(),
            overlay.len(),
            stamp_seconds * 1000.0,
        );
        if let Some(site) = nearest_site {
            println!(
                "    nearest site to origin: {:?} at ({:.0}, {:.0}), {:.0} m away - see it now: \
                 --seed {seed} {}",
                site.kind,
                site.pos.x,
                site.pos.y,
                site.pos.length(),
                spawn_at_command(&terrain, site.pos),
            );
        }
    }
}

/// An oblique-approach `--spawn-at` argument (`x,y,z,yaw,pitch`) looking
/// down at `target` from up and behind it - the same framing
/// `biome_tour_waypoints` uses, so whatever is at `target` actually reads
/// as something in frame rather than a single point directly underfoot.
/// Shared by `--road-stats` and `--settlement-stats`, both of which point
/// at a spot the arena's ~4 km extent makes otherwise easy to never
/// stumble across on foot.
fn spawn_at_command(terrain: &Terrain, target: Vec2) -> String {
    const BACK_OFFSET: f32 = 55.0;
    const EYE_HEIGHT: f32 = 40.0;
    let eye_xz = target + Vec2::new(BACK_OFFSET, BACK_OFFSET);
    let eye_y = terrain.height(eye_xz.x, eye_xz.y) + EYE_HEIGHT;
    let to_target = Vec3::new(
        target.x - eye_xz.x,
        terrain.height(target.x, target.y) - eye_y,
        target.y - eye_xz.y,
    );
    let yaw = to_target.z.atan2(to_target.x).to_degrees();
    let pitch = (to_target.y / to_target.length())
        .clamp(-1.0, 1.0)
        .asin()
        .to_degrees();
    format!(
        "--spawn-at {:.0},{eye_y:.0},{:.0},{yaw:.0},{pitch:.0}",
        eye_xz.x, eye_xz.y
    )
}

/// Prints every settlement grown from the road network - the routing-only
/// counterpart to `--road-stats` for a pass with no mesh or terrain
/// footprint of its own yet: how many settlements, and each one's block
/// and parcel counts - along with a `--spawn-at` command for the one
/// nearest the origin, since settlements inherit the same "could be
/// anywhere in ~4 km" problem `--road-stats` already has.
fn settlement_stats(seed: u64) {
    let terrain = Terrain::new(seed);
    let network = roads::generate(&terrain, &roads::GRADED);
    let settlements = world::settlements::generate(&terrain, &network, &roads::GRADED);

    println!(
        "settlement stats for seed {seed}: {} settlements",
        settlements.len()
    );
    for (i, settlement) in settlements.iter().enumerate() {
        let parcels: usize = settlement.blocks.iter().map(|b| b.parcels.len()).sum();
        let block_area: f32 = settlement
            .blocks
            .iter()
            .map(|b| b.polygon[0].distance(b.polygon[1]) * b.polygon[1].distance(b.polygon[2]))
            .sum();
        // Longest street segment, as a cheap sanity check that the grid
        // wasn't built with some wildly stretched-out spacing - every
        // segment should be close to BLOCK_PITCH or its diagonal.
        let longest_street = settlement
            .street_edges
            .iter()
            .map(|e| {
                settlement.streets[e.a]
                    .pos
                    .distance(settlement.streets[e.b].pos)
            })
            .fold(0.0f32, f32::max);
        let smallest_footprint = settlement
            .blocks
            .iter()
            .flat_map(|b| &b.parcels)
            .map(|p| {
                p.footprint[0].distance(p.footprint[1]) * p.footprint[1].distance(p.footprint[2])
            })
            .fold(f32::INFINITY, f32::min);
        // How much of each parcel's own lot the setback actually eats,
        // averaged - a sanity check that SETBACK isn't so large relative to
        // TARGET_FRONTAGE that most lots lose the majority of their area.
        let (lot_area, footprint_area): (f32, f32) = settlement
            .blocks
            .iter()
            .flat_map(|b| &b.parcels)
            .map(|p| {
                let lot = p.polygon[0].distance(p.polygon[1]) * p.polygon[1].distance(p.polygon[2]);
                let footprint = p.footprint[0].distance(p.footprint[1])
                    * p.footprint[1].distance(p.footprint[2]);
                (lot, footprint)
            })
            .fold((0.0, 0.0), |(la, fa), (l, f)| (la + l, fa + f));
        let setback_coverage_pct = if lot_area > 0.0 {
            footprint_area / lot_area * 100.0
        } else {
            0.0
        };
        let anchor_x = settlement.anchor.x;
        let anchor_y = settlement.anchor.y;
        let street_nodes = settlement.streets.len();
        let street_segments = settlement.street_edges.len();
        let block_count = settlement.blocks.len();
        let distance_from_origin = settlement.anchor.length();
        println!(
            "  {i}: anchor ({anchor_x:.0}, {anchor_y:.0}), {street_nodes} street nodes, \
             {street_segments} street segments (longest {longest_street:.0} m), \
             {block_count} blocks ({block_area:.0} m^2 total), {parcels} parcels \
             (smallest footprint {smallest_footprint:.0} m^2, setback leaves \
             {setback_coverage_pct:.0}% of lot area), {distance_from_origin:.0} m from origin",
        );
    }

    let adapt_start = std::time::Instant::now();
    let pad_overlay = world::terrain_adapt::adapt(&terrain, &settlements);
    let adapt_seconds = adapt_start.elapsed().as_secs_f64();
    println!(
        "  {} pad overlay cells stamped in {:.3} ms across every settlement's parcels",
        pad_overlay.len(),
        adapt_seconds * 1000.0
    );

    if let Some(nearest) = settlements
        .iter()
        .min_by(|a, b| a.anchor.length().partial_cmp(&b.anchor.length()).unwrap())
    {
        println!(
            "  nearest to origin: see it now: --seed {seed} {}",
            spawn_at_command(&terrain, nearest.anchor)
        );
    }
}

/// Saves the just-drawn frame to
/// `screenshots/<label>_p<x>,<y>,<z>_y<yaw>_p<pitch>_<millis-since-epoch>.png`,
/// creating the directory if needed, and returns the path written.
///
/// The eye position and look orientation are folded into the filename (and
/// echoed to stdout) specifically so a screenshot from a graphics-iteration
/// session is reproducible later - noclipping back to roughly the same
/// framing by eye is tedious and imprecise, while `x,y,z`/`yaw,pitch` can be
/// pasted straight into `--spawn-at` to stand in exactly the same spot.
///
/// Must be called after [`Game::draw`] but before `next_frame().await` -
/// `get_screen_data` reads back whatever is currently in the frame buffer,
/// so any earlier call would still be holding the previous frame, and any
/// later one (after the swap) risks the buffer macroquad has already started
/// clearing for the next frame.
fn save_screenshot(label: &str, eye: Vec3, forward: Vec3) -> String {
    const DIR: &str = "screenshots";
    let _ = std::fs::create_dir_all(DIR);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    // Same convention `FreeCamera` itself builds `forward` from, inverted:
    // `atan2`/`asin` of the look direction rather than storing yaw/pitch
    // separately, so this works for any caller's forward vector, not just
    // an actual `FreeCamera`'s.
    let yaw = forward.z.atan2(forward.x).to_degrees();
    let pitch = forward.y.clamp(-1.0, 1.0).asin().to_degrees();
    let path = format!(
        "{DIR}/{label}_p{:.1},{:.1},{:.1}_y{yaw:.0}_p{pitch:.0}_{millis}.png",
        eye.x, eye.y, eye.z
    );
    get_screen_data().export_png(&path);
    println!("screenshot saved: {path}");
    path
}

/// One stop on a scripted flythrough - [`render_bench`]'s course tour or
/// [`biome_tour`]'s archetype tour.
struct Waypoint {
    label: String,
    eye: Vec3,
    look_at: Vec3,
}

/// Builds a flythrough over the seed's own course - start line, then each
/// flag in order - so a render benchmark measures the ground the player
/// actually drives over rather than an arbitrary empty stretch of grass.
fn render_bench_waypoints(course: &Course, terrain: &Terrain) -> Vec<Waypoint> {
    const EYE_HEIGHT: f32 = 2.2;

    let mut points: Vec<(&'static str, Vec2)> =
        vec![("start", Vec2::new(course.start.x, course.start.z))];
    // A short label per flag is more useful in the printed report than a
    // bare index once there are more than a couple.
    for (index, flag) in course.flags.iter().enumerate() {
        let label = match index {
            0 => "flag 1",
            1 => "flag 2",
            2 => "flag 3",
            3 => "flag 4",
            4 => "flag 5",
            _ => "flag",
        };
        points.push((label, Vec2::new(flag.pos.x, flag.pos.z)));
        if index >= 4 {
            break;
        }
    }

    let mut waypoints = Vec::with_capacity(points.len());
    for (i, (label, xz)) in points.iter().enumerate() {
        let eye = Vec3::new(xz.x, terrain.height(xz.x, xz.y) + EYE_HEIGHT, xz.y);
        // Look towards the next stop, or hold the previous heading at the
        // last one rather than defaulting to something arbitrary.
        let look_at = if let Some((_, next_xz)) = points.get(i + 1) {
            Vec3::new(next_xz.x, eye.y, next_xz.y)
        } else if i > 0 {
            let (_, prev_xz) = points[i - 1];
            eye + (eye - Vec3::new(prev_xz.x, eye.y, prev_xz.y)).normalize_or(Vec3::X)
        } else {
            eye + Vec3::X
        };
        waypoints.push(Waypoint {
            label: label.to_string(),
            eye,
            look_at,
        });
    }
    waypoints
}

/// A point well beyond the far ring's own live reach at `start_race` time,
/// so arriving there forces genuinely fresh coarse-tile streaming rather
/// than landing on ground the initial full-radius prime around the start
/// line already built - which is all the five course waypoints above can
/// ever exercise, since they sit inside that same starting prime. This is
/// what #64's "zero hitches" acceptance criterion actually needs driven
/// through: the far ring's per-frame build budget (`BUILDS_PER_FRAME` in
/// `chunks.rs`) working through a patch of world it has never touched.
fn far_territory_waypoint(course: &Course, terrain: &Terrain, far_reach: f32) -> Waypoint {
    const EYE_HEIGHT: f32 = 40.0;
    let start = Vec2::new(course.start.x, course.start.z);
    // Any heading works - streaming cost doesn't depend on direction - so a
    // fixed compass bearing is as good as one derived from the seed.
    let direction = Vec2::new(1.0, 0.3).normalize();
    let xz = start + direction * (far_reach + 4.0 * FAR_TILE_SIZE);
    let eye = Vec3::new(xz.x, terrain.height(xz.x, xz.y) + EYE_HEIGHT, xz.y);
    let look_at = eye + Vec3::new(direction.x, 0.0, direction.y);
    Waypoint {
        label: "far territory".to_string(),
        eye,
        look_at,
    }
}

/// The world position, within one archetype's province, where that
/// archetype's dominance weight peaks - the most representative spot to
/// stand and look at it, and never a border blend with some other
/// archetype's colour bleeding in. Underwater candidates are skipped
/// outright rather than accepted and nudged ashore afterwards: a lake can
/// sit anywhere regardless of archetype, and the peak-weight cell often
/// lands right at one, but a point merely *nudged* to the nearest shore is
/// still typically standing at the water's edge - accepting only a dry
/// candidate to begin with means the whole neighbourhood around it, not just
/// the exact point, is actually representative of the archetype. `None` if
/// the archetype never won a single dry biome-grid cell in this seed's world
/// at all.
fn find_archetype_point(terrain: &Terrain, archetype: usize) -> Option<Vec2> {
    let biome = terrain.field().biome();
    let mut best: Option<(Vec2, u8)> = None;
    for iz in 0..biome.resolution() {
        for ix in 0..biome.resolution() {
            let cell = biome.get_at(ix, iz);
            if cell[0] as usize != archetype {
                continue;
            }
            if best.is_none_or(|(_, weight)| cell[1] > weight) {
                let (x, z) = biome.world_pos(ix, iz);
                if terrain.is_underwater(x, z) {
                    continue;
                }
                best = Some((Vec2::new(x, z), cell[1]));
            }
        }
    }
    best.map(|(p, _)| p)
}

/// Builds a tour of every archetype that actually appears in this seed's
/// world, hovering above each one's most representative point (see
/// [`find_archetype_point`]) and looking mostly straight down at it.
///
/// High and steep rather than at eye level looking at the horizon: the
/// peak-weight point can land right next to a lake or another province
/// (biome provinces are a few hundred metres across, and water pools
/// wherever the heightfield dips regardless of archetype), and an eye-level
/// shot in the wrong direction ends up looking across the water at some
/// *other* biome's hills instead of the one it was meant to show off. An
/// oblique aerial view keeps the actual point of interest filling the frame
/// no matter what happens to sit past it.
fn biome_tour_waypoints(terrain: &Terrain) -> Vec<Waypoint> {
    const EYE_HEIGHT: f32 = 45.0;
    const FORWARD_REACH: f32 = 25.0;

    let mut waypoints = Vec::new();
    for (index, archetype) in biomes::ARCHETYPES.iter().enumerate() {
        let Some(xz) = find_archetype_point(terrain, index) else {
            continue;
        };
        // Nudge off any patch of water the peak-weight cell happened to
        // land on - a lake can sit anywhere, biome archetype notwithstanding.
        let xz = terrain.nearest_dry_land(xz.x, xz.y);
        let eye = Vec3::new(xz.x, terrain.height(xz.x, xz.y) + EYE_HEIGHT, xz.y);
        // A fixed compass heading rather than looking at the map centre:
        // the point itself might *be* the map centre, which would leave
        // `look_at` undefined.
        let look_at = eye + Vec3::new(FORWARD_REACH, -EYE_HEIGHT * 0.85, FORWARD_REACH);
        waypoints.push(Waypoint {
            label: archetype.name.to_string(),
            eye,
            look_at,
        });
    }
    waypoints
}

/// Flies to each archetype's most representative point in turn and saves a
/// screenshot, for eyeballing whether the biomes actually read as distinct
/// country rather than a uniform wash with different trees on top - see
/// `Terrain::biome_tint`.
async fn biome_tour(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let font = load_display_font().await;
    let mut game = Game::new(seed, font);
    game.start_race(seed);
    game.noclip = true;

    let waypoints = biome_tour_waypoints(&game.terrain);
    println!(
        "biome-tour: seed {seed}, {} of {} archetypes present",
        waypoints.len(),
        biomes::ARCHETYPES.len()
    );

    const SETTLE_FRAMES: usize = 30;

    for waypoint in &waypoints {
        game.free_cam.position = waypoint.eye;
        game.free_cam.look_towards(waypoint.look_at);
        game.chunks.prime(&game.terrain, waypoint.eye, game.sun());

        for frame in 0..SETTLE_FRAMES {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            game.update(dt);
            game.draw();
            if frame == SETTLE_FRAMES - 1 {
                save_screenshot(
                    &format!("biome_{}", waypoint.label),
                    waypoint.eye,
                    game.free_cam.forward(),
                );
            }
            next_frame().await;
        }
    }
}

/// Road spots worth looking at, each as an oblique "from above" view and a
/// low "from the driver's seat" view along the road: the tightest bend, the
/// steepest grade, and the stretch nearest the origin. Picked from
/// `Terrain::road_centrelines`, so they follow whatever the stamper produced.
fn road_tour_waypoints(terrain: &Terrain) -> Vec<Waypoint> {
    let mut tightest: Option<(f32, Vec2, Vec2)> = None;
    let mut steepest: Option<(f32, Vec2, Vec2)> = None;
    let mut nearest: Option<(f32, Vec2, Vec2)> = None;
    for line in terrain.road_centrelines() {
        for window in line.windows(3) {
            let (a, b, c) = (window[0], window[1], window[2]);
            let (d0, d1) = ((b - a).normalize_or_zero(), (c - b).normalize_or_zero());
            if d0 == Vec2::ZERO || d1 == Vec2::ZERO {
                continue;
            }
            let turn = d0.dot(d1).clamp(-1.0, 1.0).acos();
            if tightest.is_none_or(|(best, _, _)| turn > best) {
                tightest = Some((turn, b, d0));
            }
            let grade = (terrain.height(c.x, c.y) - terrain.height(a.x, a.y)).abs()
                / (c - a).length().max(1e-3);
            if steepest.is_none_or(|(best, _, _)| grade > best) {
                steepest = Some((grade, b, d0));
            }
            let dist = b.length();
            if nearest.is_none_or(|(best, _, _)| dist < best) {
                nearest = Some((dist, b, d0));
            }
        }
    }

    let mut waypoints = Vec::new();
    for (name, spot) in [("bend", tightest), ("grade", steepest), ("near", nearest)] {
        let Some((_, pos, dir)) = spot else { continue };
        let ground = |p: Vec2| terrain.height(p.x, p.y);
        // High and oblique: behind and above, looking down the road.
        let high = pos - dir * 55.0;
        waypoints.push(Waypoint {
            label: format!("road_{name}_high"),
            eye: Vec3::new(
                high.x,
                (ground(pos) + 45.0).max(ground(high) + 25.0),
                high.y,
            ),
            look_at: Vec3::new(pos.x, ground(pos), pos.y),
        });
        // Low: a driver's-eye view along the road.
        let low = pos - dir * 12.0;
        let ahead = pos + dir * 30.0;
        waypoints.push(Waypoint {
            label: format!("road_{name}_low"),
            eye: Vec3::new(low.x, ground(low) + 2.5, low.y),
            look_at: Vec3::new(ahead.x, ground(ahead) + 0.5, ahead.y),
        });
    }
    waypoints
}

/// Flies a free camera along the longest road at 30 m/s and prints
/// frame-time percentiles. Chunks stream in as it goes, so a slow chunk
/// build shows up as a spike here even though a standing benchmark
/// (`--road-tour`) never sees one.
async fn road_flight(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let font = load_display_font().await;
    let mut game = Game::new(seed, font);
    game.start_race(seed);
    game.noclip = true;

    let Some(line) = game
        .terrain
        .road_centrelines()
        .iter()
        .max_by(|a, b| a.len().cmp(&b.len()))
        .cloned()
    else {
        println!("road-flight: no roads on seed {seed}");
        return;
    };
    let path: Vec<Vec3> = line
        .iter()
        .map(|p| Vec3::new(p.x, game.terrain.height(p.x, p.y) + 6.0, p.y))
        .collect();
    let start = path[0];
    game.free_cam.position = start;
    game.chunks.prime(&game.terrain, start, game.sun());

    const SPEED: f32 = 30.0;
    const FRAMES: usize = 900;
    let mut distance = 0.0f32;
    let mut times = Vec::with_capacity(FRAMES);
    let mut updates: Vec<f32> = Vec::with_capacity(FRAMES);
    for frame in 0..FRAMES {
        distance += SPEED / 60.0;
        // Position `distance` metres along the path.
        let mut remaining = distance;
        let mut eye = *path.last().unwrap();
        let mut look = eye;
        for pair in path.windows(2) {
            let len = pair[0].distance(pair[1]);
            if remaining <= len {
                eye = pair[0].lerp(pair[1], remaining / len.max(1e-3));
                look = pair[1] + (pair[1] - pair[0]);
                break;
            }
            remaining -= len;
        }
        game.free_cam.position = eye;
        game.free_cam.look_towards(look);
        let dt = get_frame_time().min(MAX_FRAME_TIME);
        let update_start = std::time::Instant::now();
        game.update(dt);
        let update_ms = update_start.elapsed().as_secs_f32() * 1000.0;
        game.draw();
        next_frame().await;
        if frame >= 30 {
            times.push(get_frame_time() * 1000.0);
            updates.push(update_ms);
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = times.len();
    let mean = times.iter().sum::<f32>() / n as f32;
    println!(
        "road-flight: {} frames, {:.0} m flown  mean {mean:.2} ms  median {:.2}  p95 {:.2}  p99 {:.2}  worst {:.2}  (frames over 25 ms: {})",
        n,
        distance,
        times[n / 2],
        times[n * 95 / 100],
        times[n * 99 / 100],
        times[n - 1],
        times.iter().filter(|&&t| t > 25.0).count()
    );
    updates.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let m = updates.len();
    println!(
        "  game.update (CPU: physics + chunk streaming): mean {:.2} ms  p95 {:.2}  p99 {:.2}  worst {:.2}  (over 8 ms: {})",
        updates.iter().sum::<f32>() / m as f32,
        updates[m * 95 / 100],
        updates[m * 99 / 100],
        updates[m - 1],
        updates.iter().filter(|&&t| t > 8.0).count()
    );
}

/// Saves the [`road_tour_waypoints`] screenshots, then exits - the road
/// counterpart to [`biome_tour`], for looking at corridor geometry by eye.
/// Driver's-eye and overhead views spaced evenly round the road race's lap.
fn race_tour_waypoints(course: &Course, terrain: &Terrain, count: usize) -> Vec<Waypoint> {
    let Some(route) = &course.route else {
        return Vec::new();
    };
    let ground = |p: Vec2| terrain.height(p.x, p.y);
    let mut waypoints = Vec::new();
    for k in 0..count {
        let s = course.start_s + route.length() * k as f32 / count as f32;
        let (eye, _) = route.at(s - 9.0);
        let (ahead, _) = route.at(s + 22.0);
        waypoints.push(Waypoint {
            label: format!("race_{k:02}_low"),
            eye: Vec3::new(eye.x, ground(eye) + 3.2, eye.y),
            look_at: Vec3::new(ahead.x, ground(ahead) + 0.8, ahead.y),
        });
        if k % 3 == 0 {
            let (here, dir) = route.at(s);
            let side = Vec2::new(-dir.y, dir.x);
            let high = here - dir * 40.0 + side * 35.0;
            waypoints.push(Waypoint {
                label: format!("race_{k:02}_high"),
                eye: Vec3::new(high.x, ground(here).max(ground(high)) + 32.0, high.y),
                look_at: Vec3::new(here.x, ground(here), here.y),
            });
        }
    }
    waypoints
}

async fn race_tour(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let font = load_display_font().await;
    let mut game = Game::new(seed, font);
    game.mode = Mode::Road;
    game.start_race(seed);
    game.noclip = true;
    let count = std::env::var("RACE_TOUR_SHOTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    let waypoints = race_tour_waypoints(&game.course, &game.terrain, count);
    println!("race-tour: seed {seed}, {} waypoints", waypoints.len());
    for waypoint in &waypoints {
        game.free_cam.position = waypoint.eye;
        game.free_cam.look_towards(waypoint.look_at);
        game.chunks.prime(&game.terrain, waypoint.eye, game.sun());
        game.chunks_far
            .prime(&game.terrain, waypoint.eye, game.sun());
        for frame in 0..40 {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            game.update(dt);
            // Re-aim after the update: noclip mouse-look can take a large
            // first-frame delta and tip the camera at the sky.
            game.free_cam.position = waypoint.eye;
            game.free_cam.look_towards(waypoint.look_at);
            game.draw();
            if frame == 39 {
                save_screenshot(&waypoint.label, waypoint.eye, game.free_cam.forward());
            }
            next_frame().await;
        }
    }
}

async fn road_tour(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let font = load_display_font().await;
    let mut game = Game::new(seed, font);
    game.start_race(seed);
    game.noclip = true;

    let waypoints = road_tour_waypoints(&game.terrain);
    println!("road-tour: seed {seed}, {} waypoints", waypoints.len());

    const SETTLE_FRAMES: usize = 30;
    const TIMED_FRAMES: usize = 60;
    for waypoint in &waypoints {
        game.free_cam.position = waypoint.eye;
        game.free_cam.look_towards(waypoint.look_at);
        game.chunks.prime(&game.terrain, waypoint.eye, game.sun());
        let mut frame_times = Vec::with_capacity(TIMED_FRAMES);
        for frame in 0..SETTLE_FRAMES + TIMED_FRAMES {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            game.update(dt);
            game.draw();
            if frame == SETTLE_FRAMES - 1 {
                save_screenshot(&waypoint.label, waypoint.eye, game.free_cam.forward());
            }
            next_frame().await;
            if frame >= SETTLE_FRAMES {
                frame_times.push(get_frame_time());
            }
        }
        let avg = frame_times.iter().sum::<f32>() / frame_times.len() as f32;
        let worst = frame_times.iter().cloned().fold(0.0f32, f32::max);
        println!(
            "  {:<22} avg {:>6.2} ms ({:>5.1} fps)  worst {:>6.2} ms",
            waypoint.label,
            avg * 1000.0,
            1.0 / avg,
            worst * 1000.0
        );
    }
}

/// Flies a scripted camera path over the course at a fixed seed, timing
/// steady-state frame time at each stop and saving a screenshot, then exits.
///
/// This is the render-side counterpart to [`bench::run`]: that one drives
/// the physics headlessly and never opens a window, which is exactly wrong
/// for a rendering regression - the tree-geometry blowup `--geom-stats`
/// catches on the CPU side still has to be seen actually drawing to show up
/// as dropped frames. A fixed seed and a fixed camera path are what make two
/// runs of this comparable at all; see `TREE_CHANCE`'s doc comment in
/// `chunks.rs` for the change this tool was built to weigh.
async fn render_bench(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let font = load_display_font().await;
    let mut game = Game::new(seed, font);
    game.start_race(seed);
    game.noclip = true;

    let mut waypoints = render_bench_waypoints(&game.course, &game.terrain);
    let far_reach = {
        let far_spec = game.far_spec();
        far_spec.radius as f32 * far_spec.tile_size
    };
    waypoints.push(far_territory_waypoint(
        &game.course,
        &game.terrain,
        far_reach,
    ));
    println!("render-bench: seed {seed}, {} waypoints", waypoints.len());

    /// Frames flown through and discarded before timing starts, so chunk
    /// streaming and shadow-map warmup at a freshly-primed waypoint do not
    /// read as part of its steady-state cost.
    const SETTLE_FRAMES: usize = 20;
    /// Frames actually timed and averaged, once settled.
    const SAMPLE_FRAMES: usize = 60;
    /// Frames run (and, unlike the settled waypoints above, all timed - see
    /// below) at the far-territory waypoint, long enough to see the far
    /// ring's per-frame build budget working through freshly-streamed tiles
    /// without waiting for the whole radius to finish populating.
    const FAR_TERRITORY_FRAMES: usize = 180;

    let mut overall_frame_times: Vec<f32> = Vec::new();

    for waypoint in &waypoints {
        game.free_cam.position = waypoint.eye;
        game.free_cam.look_towards(waypoint.look_at);

        // Every other waypoint force-primes instantly so streaming pop-in
        // doesn't pollute its *steady-state* measurement - see the module
        // doc comment. That is exactly wrong for this one: the whole point
        // of the far-territory waypoint is to measure the streaming-in
        // itself, so it is left to the same per-frame budget a real drive
        // would hit, and none of its frames are discarded as "settling."
        let fresh_territory = waypoint.label == "far territory";
        if !fresh_territory {
            game.chunks.prime(&game.terrain, waypoint.eye, game.sun());
        }

        let (settle_frames, sample_frames) = if fresh_territory {
            (0, FAR_TERRITORY_FRAMES)
        } else {
            (SETTLE_FRAMES, SAMPLE_FRAMES)
        };

        let mut frame_times = Vec::with_capacity(sample_frames);
        let (mut update_ms, mut draw_ms, mut present_ms) = (0.0f64, 0.0f64, 0.0f64);
        for frame in 0..(settle_frames + sample_frames) {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            let t0 = std::time::Instant::now();
            game.update(dt);
            let t1 = std::time::Instant::now();
            game.draw();
            let t2 = std::time::Instant::now();
            if frame >= settle_frames {
                update_ms += (t1 - t0).as_secs_f64() * 1000.0;
                draw_ms += (t2 - t1).as_secs_f64() * 1000.0;
            }
            if frame == settle_frames + sample_frames - 1 {
                save_screenshot(
                    &format!("bench_{}", waypoint.label.replace(' ', "_")),
                    waypoint.eye,
                    game.free_cam.forward(),
                );
            }
            let t3 = std::time::Instant::now();
            next_frame().await;
            if frame >= settle_frames {
                present_ms += t3.elapsed().as_secs_f64() * 1000.0;
                frame_times.push(get_frame_time());
            }
        }
        let n = sample_frames as f64;
        println!(
            "    cpu: update {:.2} ms, draw {:.2} ms, present {:.2} ms",
            update_ms / n,
            draw_ms / n,
            present_ms / n
        );

        let avg = frame_times.iter().sum::<f32>() / frame_times.len() as f32;
        let max = frame_times.iter().cloned().fold(0.0f32, f32::max);
        let note = if fresh_territory {
            " (unprimed - measures live streaming, not steady state)"
        } else {
            ""
        };
        println!(
            "  {:<14} avg {:>6.2} ms ({:>5.1} fps)  worst {:>6.2} ms ({:>5.1} fps){note}",
            waypoint.label,
            avg * 1000.0,
            1.0 / avg,
            max * 1000.0,
            1.0 / max
        );
        // The far-territory waypoint measures something deliberately
        // different (streaming cost, not steady-state frame cost at a
        // primed viewpoint) - folding it into "overall" would conflate the
        // two, so it's reported on its own line above and left out here.
        if !fresh_territory {
            overall_frame_times.extend(frame_times);
        }
    }

    let avg = overall_frame_times.iter().sum::<f32>() / overall_frame_times.len().max(1) as f32;
    let worst = overall_frame_times.iter().cloned().fold(0.0f32, f32::max);
    println!(
        "overall  avg {:.2} ms ({:.1} fps)  worst {:.2} ms ({:.1} fps)",
        avg * 1000.0,
        1.0 / avg,
        worst * 1000.0,
        1.0 / worst
    );
}

fn window_conf() -> Conf {
    // `WINDOW=WIDTHxHEIGHT` opens the window at another size - for measuring
    // what a big screen costs.
    let (width, height) = std::env::var("WINDOW")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((1280, 720));
    Conf {
        window_title: "Buggy Madness".to_owned(),
        window_width: width,
        window_height: height,
        window_resizable: true,
        // `VSYNC=0` lets frames run as fast as they can, so a benchmark
        // measures the work rather than the display's refresh.
        platform: miniquad::conf::Platform {
            swap_interval: std::env::var("VSYNC")
                .ok()
                .and_then(|v| v.parse().ok()),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    let options = parse_args();
    let seed = options
        .seed
        .unwrap_or_else(|| Rng::from_clock().next_u64() % 1_000_000_000);

    if options.inspect {
        inspect(
            seed,
            if options.road_race {
                Mode::Road
            } else {
                Mode::Flags
            },
        );
        return;
    }

    if options.textures {
        texgen::export();
        return;
    }

    if let Some(count) = options.race_sim {
        if let Some(cpus) = std::env::var("FIELD").ok().and_then(|v| v.parse().ok()) {
            let first = options.seed.unwrap_or(1);
            for seed in first..first + count {
                racesim::field(seed, cpus);
            }
        } else {
            racesim::run(options.seed.unwrap_or(1), count);
        }
        return;
    }

    if options.map {
        map::run(
            seed,
            if options.road_race {
                Mode::Road
            } else {
                Mode::Flags
            },
        );
        return;
    }

    if options.pregen_bench {
        pregen::run(seed);
        return;
    }

    ribbon::set_enabled(!options.no_ribbon);
    if options.shot && options.spawn_at.is_none() {
        eprintln!("--shot needs --spawn-at x,y,z,yaw,pitch");
        return;
    }

    if options.geom_stats {
        geom_stats(seed);
        return;
    }

    if options.render_bench {
        render_bench(seed).await;
        return;
    }

    if options.biome_tour {
        biome_tour(seed).await;
        return;
    }

    if options.race_tour {
        race_tour(seed).await;
        return;
    }

    if options.road_tour {
        road_tour(seed).await;
        return;
    }

    if options.road_flight {
        road_flight(seed).await;
        return;
    }

    if options.road_stats {
        road_stats(seed);
        return;
    }

    if options.settlement_stats {
        settlement_stats(seed);
        return;
    }

    if let Some(count) = options.bench {
        // A benchmark whose seeds move is not a benchmark, so this ignores the
        // random default and starts from a fixed point unless a seed was asked
        // for explicitly.
        bench::run(options.seed.unwrap_or(1000), count, options.bench_seconds);
        return;
    }

    // macroquad batches geometry through a fixed buffer that defaults to 5000
    // indices - well under the ~6000 a single terrain chunk needs, which
    // silently truncates every chunk. Size it for the largest mesh we submit.
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);

    let font = load_display_font().await;
    // The first world is generated on a thread of its own like any other,
    // so the window opens straight away onto the loading screen.
    let tuning = Tuning::load();
    let (near, far) = ring_caches(&tuning, seed);
    let sun = gfx::sun_direction(tuning.sun_elevation, tuning.sun_azimuth);
    let loading = spawn_world(seed, None, near, far, sun);
    hud::warm_font(font.as_ref());
    while !loading.handle.is_finished() {
        let (stage, fraction) = loading::current();
        hud::draw_loading(seed, stage, fraction, get_time() as f32, font.as_ref());
        next_frame().await;
    }
    let world = loading
        .handle
        .join()
        .expect("world generation panicked");
    let mut game = Game::from_world(world, tuning, font);
    if options.road_race {
        game.mode = Mode::Road;
    }
    if options.demo {
        game.demo = true;
        game.start_race(seed);
    }
    if let Some([x, y, z, yaw_deg, pitch_deg]) = options.spawn_at {
        game.start_race(seed);
        game.noclip = true;
        game.free_cam.position = Vec3::new(x, y, z);
        // Same yaw/pitch -> direction convention `FreeCamera::forward` and
        // `save_screenshot` both use, inverted: `look_towards` takes a
        // target point, not an angle, so the parsed degrees are turned into
        // one before handing it off.
        let (yaw, pitch) = (yaw_deg.to_radians(), pitch_deg.to_radians());
        let forward = Vec3::new(
            yaw.cos() * pitch.cos(),
            pitch.sin(),
            yaw.sin() * pitch.cos(),
        );
        game.free_cam.look_towards(game.free_cam.position + forward);
        if options.shot {
            game.chunks
                .prime(&game.terrain, game.free_cam.position, game.sun());
            for frame in 0..30 {
                let dt = get_frame_time().min(MAX_FRAME_TIME);
                game.update(dt);
                game.draw();
                if frame == 29 {
                    save_screenshot("shot", game.free_cam.position, game.free_cam.forward());
                }
                next_frame().await;
            }
            return;
        }
        set_cursor_grab(true);
        show_mouse(false);
    }

    // A development aid for watching an unattended `--demo` run: with
    // `DEMO_SHOTS=<seconds>` set, save a screenshot that often and exit after
    // `DEMO_SECONDS` (default 120).
    let shot_every: Option<f32> = std::env::var("DEMO_SHOTS")
        .ok()
        .and_then(|v| v.parse().ok());
    let demo_seconds: f32 = std::env::var("DEMO_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(120.0);
    let (mut elapsed, mut next_shot) = (0.0f32, 0.0f32);
    loop {
        let dt = get_frame_time().min(MAX_FRAME_TIME);
        perf::time("update", || game.update(dt));
        perf::time("draw", || game.draw());
        if let Some(every) = shot_every {
            elapsed += dt;
            if elapsed >= next_shot {
                next_shot += every;
                let camera3d = game.camera3d();
                let forward = (camera3d.target - camera3d.position).normalize_or(Vec3::Z);
                save_screenshot("demo", camera3d.position, forward);
            }
            if elapsed > demo_seconds {
                return;
            }
        }
        if game.want_screenshot() {
            let camera3d = game.camera3d();
            let forward = (camera3d.target - camera3d.position).normalize_or(Vec3::Z);
            save_screenshot("manual", camera3d.position, forward);
        }
        next_frame().await;
        perf::frame();
    }
}

#[cfg(test)]
mod road_race_tests {
    use super::*;

    /// Drives a road course with the autopilot alone and reports how far it
    /// got, in checkpoints, and how many times it needed rescuing.
    fn drive_lap(seed: u64, seconds: f32) -> (usize, usize, usize, f32) {
        let terrain = Terrain::new(seed);
        let tuning = Tuning::default();
        let mut course = Course::generate_for(Mode::Road, seed, &terrain);
        assert_eq!(course.mode, Mode::Road);
        let mut vehicle = Vehicle::new(course.start, course.start_heading);

        let mut recoveries = 0;
        let mut clock = 0.0;
        while clock < seconds && !course.finished() {
            let controls = autopilot(&vehicle, &course, &terrain);
            vehicle.step(&terrain, &tuning, controls, PHYSICS_DT);
            if vehicle.recovered {
                recoveries += 1;
            }
            clock += PHYSICS_DT;
            course.update(vehicle.pos, clock);
        }
        (course.next, course.flags.len(), recoveries, clock)
    }

    /// The autopilot has to complete a road race lap. Every seed now races on
    /// a purpose-built circuit (see `world::circuit`), so these are just three
    /// different ones; a lap of 3-4 km takes the autopilot about three
    /// minutes.
    #[test]
    fn the_autopilot_can_lap_the_road() {
        for seed in [42, 4, 8] {
            let (taken, total, recoveries, clock) = drive_lap(seed, 300.0);
            assert_eq!(
                taken, total,
                "seed {seed}: only {taken}/{total} checkpoints in {clock:.0}s"
            );
            // A stray tumble is tolerated; being rescued again and again is
            // the car stuck, which is what this is here to catch.
            assert!(
                recoveries <= 2,
                "seed {seed}: needed rescuing {recoveries} times"
            );
        }
    }
}
