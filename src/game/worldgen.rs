//! Generating a world for a race, on this thread or one of its own.

use crate::camera::{ChaseCamera, FreeCamera};
use std::sync::Arc;

use super::*;
use crate::chunks::{ChunkCache, ChunkSpec};
use crate::course::Course;
use crate::debugview::FieldView;
use crate::effects::Dust;
use crate::hud::Fonts;
use crate::input::{Bindings, Input};
use crate::loading::Progress;
use crate::props::Props;
use crate::records::Records;
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::vehicle::{Controls, Vehicle};
use crate::world::WorldSpec;
use crate::COUNTDOWN;
use crate::{config, gfx, loading, townscape, trackside};

/// Everything that has to exist before a race can start on a seed: the
/// terrain, the course on it, its furniture, and the ground round the start.
pub(crate) struct World {
    seed: u64,
    terrain: Arc<Terrain>,
    course: Course,
    trackside: trackside::Trackside,
    townscape: townscape::Townscape,
    props: Props,
    near: ChunkCache,
    far: ChunkCache,
}

/// A world being generated on a thread of its own.
pub(crate) struct Loading {
    pub(crate) seed: u64,
    pub(crate) handle: std::thread::JoinHandle<World>,
}

/// The near and far chunk rings for `seed`, empty, at the tuning panel's
/// settings, the near one morphing into the far at its edge.
pub(crate) fn ring_caches(tuning: &Tuning, seed: u64) -> (ChunkCache, ChunkCache) {
    let sun = gfx::daylight(tuning.time_of_day, tuning.sun_heading).light;
    let near_spec = ChunkSpec::lod0_tuned(
        tuning.near_view_radius.round() as i32,
        tuning.scenery_view_radius,
    )
    .with_trees(tuning.tree_radius());
    let far_spec = ChunkSpec::lod1_tuned(
        tuning.far_view_radius.round() as i32,
        tuning.far_height_bias,
        tuning.far_height_bias_steep,
        near_spec.radius as f32 * near_spec.tile_size,
    )
    .with_trees(tuning.tree_radius());
    let mut near = ChunkCache::with_spec(seed, sun, near_spec);
    near.set_morph_target(Some(far_spec));
    (near, ChunkCache::with_spec(seed, sun, far_spec))
}

/// Generates the world for `seed`, reporting its progress to [`loading`]:
/// the terrain, the race on its circuit, the furniture and towns along it,
/// and the chunks round the start line, built across every core.
pub(crate) fn build_world(
    seed: u64,
    spec: WorldSpec,
    near: ChunkCache,
    far: ChunkCache,
    sun: Vec3,
) -> World {
    loading::reset();
    let progress = loading::Screen;
    let terrain = Arc::new(Terrain::sketch_with(seed, spec, &progress).finish_with(&progress));
    finish_world(seed, terrain, near, far, sun)
}

/// The rest of [`build_world`] on terrain already grown - by the title
/// screen's track picker, say: the race, its furniture and towns, and the
/// chunks round the start.
fn finish_world(
    seed: u64,
    terrain: Arc<Terrain>,
    mut near: ChunkCache,
    mut far: ChunkCache,
    sun: Vec3,
) -> World {
    let progress = loading::Screen;
    progress.stage(loading::COURSE);
    let course = Course::generate(&terrain);
    let mut trackside = trackside::Trackside::build(&course, &terrain);
    let mut townscape = townscape::Townscape::build(&terrain);
    let props = Props::new(
        townscape.take_props(),
        trackside.take_props(),
        townscape.lights().to_vec(),
    );
    progress.stage(loading::MESHING);
    near.prime_with(&terrain, course.start, sun, &|f| progress.within(f * 0.8));
    far.prime_with(&terrain, course.start, sun, &|f| {
        progress.within(0.8 + f * 0.2)
    });
    World {
        seed,
        terrain,
        course,
        trackside,
        townscape,
        props,
        near,
        far,
    }
}

/// [`build_world`] on a background thread, so the window keeps drawing -
/// and the loading screen keeps moving - while it runs.
pub(crate) fn spawn_world(
    seed: u64,
    spec: WorldSpec,
    near: ChunkCache,
    far: ChunkCache,
    sun: Vec3,
) -> Loading {
    // From nothing at once, not from whatever the last load left until the
    // thread gets going.
    loading::reset();
    let handle = std::thread::Builder::new()
        .name("world-generation".to_owned())
        .spawn(move || build_world(seed, spec, near, far, sun))
        .expect("could not start the world generation thread");
    Loading { seed, handle }
}

/// [`spawn_world`] for a track the picker already holds: `keep` becomes the
/// terrain on the new thread, and only the rest is built.
pub(crate) fn spawn_world_from(
    seed: u64,
    keep: crate::picker::Keep,
    near: ChunkCache,
    far: ChunkCache,
    sun: Vec3,
) -> Loading {
    loading::reset();
    let handle = std::thread::Builder::new()
        .name("world-generation".to_owned())
        .spawn(move || {
            loading::reset();
            let terrain = keep.into_terrain(&loading::Screen);
            finish_world(seed, terrain, near, far, sun)
        })
        .expect("could not start the world generation thread");
    Loading { seed, handle }
}

impl Game {
    /// Builds a game around a world generated here, on this thread - for the
    /// tools, which have nothing to show while they wait. The game itself
    /// generates on a thread of its own: see [`spawn_world`].
    pub(crate) fn new(seed: u64, fonts: Fonts) -> Self {
        let tuning = Tuning::load();
        let (near, far) = ring_caches(&tuning, seed);
        let sun = gfx::daylight(tuning.time_of_day, tuning.sun_heading).light;
        let spec = tuning.world_spec();
        Self::from_world(build_world(seed, spec, near, far, sun), tuning, fonts)
    }

    pub(crate) fn from_world(world: World, tuning: Tuning, fonts: Fonts) -> Self {
        let World {
            seed,
            terrain,
            course,
            trackside,
            townscape,
            props,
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
            seed,
            terrain,
            course,
            vehicle,
            camera,
            chunks,
            trackside,
            townscape,
            props,
            in_town: None,
            chunks_far,
            dust: Dust::new(),
            records: Records::load(),
            renderer: gfx::Renderer::new(),
            clock: 0.0,
            countdown: COUNTDOWN,
            accumulator: 0.0,
            airtime: 0.0,
            paused: false,
            pause_selected: 0,
            message: None,
            seed_input: seed.to_string(),
            seed_typed: None,
            seed_repeat: Default::default(),
            picker: Default::default(),
            loading_shown: 0.0,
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
            fonts,
            input: Input::new(),
            bindings: Bindings::load(),
            options: options::OptionsMenu::default(),
            generation: generation::GenerationMenu::default(),
            preview: None,
            preview_after_load: false,
            free_cam,
            noclip: false,
            mouse_freed: false,
            want_screenshot: false,
            water_near: None,
            second_screen: Default::default(),
            buggy_models: None,
            minimap_line: Vec::new(),
            minimap_over: Vec::new(),
            loading: None,
            track: Default::default(),
            showroom: Default::default(),
            stage: None,
        }
    }

    /// Starts a race on `seed`. The same world as the one already loaded
    /// starts at once; a new one is generated on a background thread while
    /// the loading screen shows, and the race begins when it is ready (see
    /// [`Self::update_loading`]). With `preview`, the fly-over of the course
    /// shows first, and the race waits for the player to commit to it.
    pub(crate) fn start_race(&mut self, seed: u64, preview: bool) {
        let spec = self.tuning.world_spec();
        if seed == self.seed && self.terrain.spec() == spec {
            if preview {
                self.track.wait(seed);
            }
            self.course = Course::generate(&self.terrain);
            self.trackside = trackside::Trackside::build(&self.course, &self.terrain);
            self.props.replace_trackside(self.trackside.take_props());
            self.prime_start();
            self.begin_race(preview);
            return;
        }
        if preview {
            self.track.wait(seed);
        }
        self.preview_after_load = preview;
        let (near, far) = ring_caches(&self.tuning, seed);
        self.loading = Some(spawn_world(seed, spec, near, far, self.sun()));
        self.screen = Screen::Loading;
    }

    /// Builds both chunk rings round the start line before anything is drawn
    /// from there - after a new course on the same terrain, or after the
    /// preview's fly-over has streamed them away round the rest of the lap.
    pub(crate) fn prime_start(&mut self) {
        let (start, sun) = (self.course.start, self.sun());
        self.chunks.set_spec(self.near_spec());
        self.chunks.set_morph_target(Some(self.far_spec()));
        self.chunks.prime(&self.terrain, start, sun);
        self.chunks_far.set_spec(self.far_spec());
        self.chunks_far.prime(&self.terrain, start, sun);
        // The far ring's cut-out follows the primed rings at once, not a
        // frame later from the next streaming update.
        self.renderer.set_morph(
            start,
            self.chunks.half_extent(),
            self.chunks.covered_half_extent(),
            self.chunks.scenery_fade(),
            self.chunks.tree_fade(config::FAR_TILE_SIZE),
        );
    }

    /// Waits on the world being generated, and starts the race once it is
    /// - or, for the track screen, shows it.
    pub(crate) fn update_loading(&mut self, dt: f32) {
        if self.loading.is_none() {
            self.screen = Screen::Title;
            return;
        }
        if self.preview_after_load {
            // The track screen's header and seed come in while it waits,
            // and it can be left.
            self.track.tick(dt);
            self.loading_progress();
            if self.input.menu(crate::input::MenuAction::Back) {
                self.loading = None;
                self.loading_shown = 0.0;
                self.seed_input = self.seed.to_string();
                self.screen = Screen::Title;
                return;
            }
        }
        match self.finished_world() {
            None => {}
            Some(Ok(world)) => {
                self.install_world(world);
                self.begin_race(self.preview_after_load);
            }
            Some(Err(())) => {
                self.screen = Screen::Title;
                self.banner("WORLD GENERATION FAILED", 4.0);
            }
        }
    }

    /// The world being generated, once it is - taken, so this is `Some`
    /// once only; `Err` if its thread died.
    pub(crate) fn finished_world(&mut self) -> Option<Result<World, ()>> {
        if !self.loading.as_ref()?.handle.is_finished() {
            return None;
        }
        let loading = self.loading.take()?;
        self.loading_shown = 0.0;
        Some(loading.handle.join().map_err(|_| ()))
    }

    /// Puts a world generated on its own thread in place of the one loaded.
    pub(crate) fn install_world(&mut self, world: World) {
        self.seed = world.seed;
        self.terrain = world.terrain;
        self.course = world.course;
        self.trackside = world.trackside;
        self.townscape = world.townscape;
        self.props = world.props;
        self.renderer.forget_lamps();
        self.chunks = world.near;
        self.chunks.enable_gpu();
        self.chunks_far = world.far;
        self.chunks_far.enable_gpu();
        self.water_near = None;
    }

    /// Puts the buggy on the start line of the course already generated -
    /// and, with `preview`, the camera on the course's fly-over instead of
    /// straight into the countdown.
    pub(crate) fn begin_race(&mut self, preview: bool) {
        self.vehicle = Vehicle::new(self.course.start, self.course.start_heading);
        self.camera.snap(&self.vehicle);
        self.dust.clear();
        self.props.reset();
        self.cpu_drivers.clear();
        self.sync_cpu_drivers();
        self.paint_track();
        self.second_screen.reset();
        let route = &self.course.route;
        self.minimap_line = (0..)
            .map(|i| i as f32 * 12.0)
            .take_while(|&s| s <= route.length())
            .map(|s| route.at(s).0)
            .collect();
        self.minimap_over = self.course.over_lines();

        self.preview = preview.then(|| preview::Preview::new(&self.course, &self.terrain));
        if let Some(fly) = &self.preview {
            let facts = self.measure_track(fly.line(), fly.length());
            self.track.arrive(facts);
        }
        self.screen = if preview {
            Screen::Preview
        } else {
            Screen::Racing
        };
        self.clock = 0.0;
        self.countdown = COUNTDOWN;
        self.accumulator = 0.0;
        self.airtime = 0.0;
        self.paused = false;
        self.message = None;
        self.new_record = false;
        self.in_town = None;
    }
}
