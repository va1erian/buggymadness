//! Drawing the game: shadow and reflection passes, the world and the HUD.

use super::*;
use crate::chunks;
use crate::gpu::GpuMesh;
use crate::hud::HudInfo;
use crate::{camera, debugview, gfx, hud, loading, perf, render, tuning};

/// This frame's cars - see [`Game::buggies`].
pub(super) struct Buggies {
    player: render::Buggy,
    fleet: Vec<render::Buggy>,
    /// The cars' own meshes - the parts that flex, rebuilt every frame - on
    /// the GPU for this frame when they are drawn from there (`uploaded`):
    /// the player's, then the fleet's joined.
    flexing: [Vec<GpuMesh>; 2],
    uploaded: bool,
}

/// How far towards the sun from the shadow volume, in metres, ground and
/// scenery can still cast a shadow into it. Tall things in a low sun cast
/// long shadows; this is a few trees' worth and the shade of a bank, and the
/// big hills' shadows are baked.
const SHADOW_SUN_REACH: f32 = 120.0;

impl Buggies {
    pub(super) fn cars(&self, with_player: bool) -> impl Iterator<Item = &render::Buggy> {
        with_player
            .then_some(&self.player)
            .into_iter()
            .chain(&self.fleet)
    }

    /// Whether the cars' own meshes are drawn from the GPU, by
    /// [`Self::flexing`], rather than each through macroquad.
    pub(super) fn uploaded(&self) -> bool {
        self.uploaded
    }

    /// The cars' own meshes on the GPU: the player's if `with_player`, the
    /// fleet's if `with_fleet`.
    pub(super) fn flexing(&self, with_player: bool, with_fleet: bool) -> Vec<&GpuMesh> {
        let [player, fleet] = &self.flexing;
        let player = with_player.then_some(player).into_iter().flatten();
        player
            .chain(with_fleet.then_some(fleet).into_iter().flatten())
            .collect()
    }

    /// Every car's rigid parts on the GPU, at their model matrices.
    pub(super) fn placed<'a>(
        &'a self,
        models: Option<&'a render::BuggyModels>,
        with_player: bool,
    ) -> Vec<(&'a crate::gpu::GpuMesh, Mat4)> {
        self.placed_first(models, with_player, usize::MAX)
    }

    /// [`Self::placed`] for the first `cars` cars only - the player's, first.
    pub(super) fn placed_first<'a>(
        &'a self,
        models: Option<&'a render::BuggyModels>,
        with_player: bool,
        cars: usize,
    ) -> Vec<(&'a crate::gpu::GpuMesh, Mat4)> {
        let Some(models) = models else {
            return Vec::new();
        };
        self.cars(with_player)
            .take(cars)
            .flat_map(|car| car.placed(models))
            .collect()
    }
}

impl Game {
    // -----------------------------------------------------------------------
    // Draw
    // -----------------------------------------------------------------------

    pub(crate) fn draw(&mut self) {
        if self.screen == Screen::Racing && self.field_view.active {
            self.draw_field_view();
            return;
        }
        if self.screen == Screen::Loading {
            let (stage, fraction) = loading::current();
            let seed = self.loading.as_ref().map_or(self.seed, |l| l.seed);
            hud::draw_loading(seed, stage, fraction, get_time() as f32, &self.fonts);
            return;
        }
        perf::time("upload", || {
            self.chunks.upload();
            self.chunks_far.upload();
            self.upload_static();
        });

        let camera3d = self.camera3d();
        let time = get_time() as f32;
        let sun = self.sun();
        let sky = self.sky();
        // Every car is built once a frame and shared by all three passes.
        if self.buggy_models.is_none() && self.renderer.retained_available() {
            self.buggy_models = render::BuggyModels::upload();
        }
        let buggies = perf::time("buggies", || self.buggies(camera3d.position));

        // Pass one: the world from the sun, into the shadow map. Only the near
        // chunks are drawn - the shadow volume does not reach any further, and
        // the rest would be wasted work.
        perf::time("shadow", || self.shadow_pass(&camera3d, sun, &buggies));

        // Pass two: the world from the camera mirrored in the lake surface, into
        // the reflection buffer the water shader samples.
        perf::time("reflect", || {
            self.reflection_pass(&camera3d, time, sun, &sky, &buggies)
        });

        // Pass three: the world from the camera, into the offscreen scene target.
        self.renderer.begin_scene(&camera3d);
        perf::time("world", || {
            self.draw_world(&camera3d, time, sun, &sky, &buggies)
        });

        // Pass four: resolve the offscreen scene onto the screen through the
        // bloom and tone mapping chain, then the interface on top of that.
        perf::time("present", || {
            self.renderer
                .present(self.vehicle.speed() / self.tuning.top_speed)
        });
        hud::draw_sun_flare(&camera3d, sun, sky.sun_color);
        perf::time("hud", || self.draw_interface(&camera3d));
        perf::time("second screen", || self.draw_second_screen());

        // Declared last, but macroquad renders root_ui at the very end of the
        // frame, so the panel lands on top of the world and the HUD alike.
        if self.show_tuning {
            tuning::draw_panel(&mut self.tuning);
        }
    }

    /// The player's car and the CPU fleet in their current poses, detailed
    /// for being seen from `eye`.
    pub(super) fn buggies(&self, eye: Vec3) -> Buggies {
        let retained = self.buggy_models.is_some();
        let car = self.car();
        let player = render::buggy(&self.vehicle, car, None, eye, retained);
        let fleet: Vec<render::Buggy> = self
            .cpu_drivers
            .iter()
            .map(|driver| render::buggy(&driver.vehicle, car, Some(driver.colour), eye, retained))
            .collect();
        let flexing = if retained {
            [
                GpuMesh::upload_joined([&player.mesh].into_iter()),
                GpuMesh::upload_joined(fleet.iter().map(|car| &car.mesh)),
            ]
        } else {
            [Vec::new(), Vec::new()]
        };
        Buggies {
            player,
            fleet,
            flexing,
            uploaded: retained,
        }
    }

    fn shadow_pass(&mut self, camera3d: &Camera3D, sun: Vec3, buggies: &Buggies) {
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
        let focus = if self.noclip || self.screen == Screen::Preview {
            camera3d.position
        } else {
            let ahead = (camera3d.target - camera3d.position).normalize_or(Vec3::Z);
            self.vehicle.pos + Vec3::new(ahead.x, 0.0, ahead.z) * 30.0
        };

        let extent = self.tuning.shadow_distance;
        let retained = self.renderer.retained_available();
        let ground = (!retained).then(|| self.chunks.meshes_near(focus, extent));
        // The static meshes are drawn from the GPU when they can be.
        let statics = (!retained).then(|| {
            self.trackside
                .meshes_near(focus)
                .chain(self.townscape.meshes_within(focus, extent))
        });
        let casters = ground
            .into_iter()
            .flatten()
            .chain(statics.into_iter().flatten())
            .chain(
                buggies
                    .cars(true)
                    .filter(|_| !buggies.uploaded())
                    .map(|car| &car.mesh),
            );
        let mut retained_ground =
            self.chunks
                .gpu_shadow(focus, extent, Vec2::new(sun.x, sun.z), SHADOW_SUN_REACH);
        retained_ground.extend(self.trackside.gpu_within(focus, extent * 2.0));
        retained_ground.extend(self.townscape.gpu_within(focus, extent));
        retained_ground.extend(buggies.flexing(true, true));
        perf::add("k.shadow", || {
            GpuMesh::thousand_triangles(retained_ground.iter())
        });
        let placed = buggies.placed(self.buggy_models.as_ref(), true);
        self.renderer
            .shadow_pass(focus, casters, &retained_ground, &placed, sun, extent);
    }

    /// Whether the world is drawn from GPU-resident buffers, leaving
    /// macroquad's batch only the sky, the flare and the interface.
    pub(crate) fn draws_retained(&self) -> bool {
        self.renderer.retained_available() && self.renderer.water_retained()
    }

    /// What `camera` sees of the tile rings: see [`chunks::View`].
    pub(super) fn view(&self, camera: &Camera3D) -> chunks::View {
        let aspect = camera.aspect.unwrap_or(screen_width() / screen_height());
        chunks::View::of(camera, aspect, self.fog_range().y)
    }

    fn draw_world(
        &mut self,
        camera3d: &Camera3D,
        time: f32,
        sun: Vec3,
        sky: &gfx::SkyPalette,
        buggies: &Buggies,
    ) {
        let eye = camera3d.position;
        let fog_range = self.fog_range();

        self.renderer.clear_sky(sky);

        // Solid geometry, filling the depth buffer. The far ring is drawn
        // first, cut away per pixel wherever the near ring has ground (see
        // `Renderer::draw_retained_ground`), so its coarse surface never
        // stands through the real one the buggy drives on.
        self.renderer
            .bind_world(eye, 0.15, 1.0, sun, sky, fog_range);
        let view = self.view(camera3d);
        if self.renderer.retained_available() {
            let far = self.chunks_far.gpu_visible(eye, view);
            let (near, near_edge) =
                self.chunks
                    .gpu_visible_split(eye, view, self.renderer.near_cut());
            perf::add("k.far", || GpuMesh::thousand_triangles(far.iter()));
            perf::add("k.near", || {
                GpuMesh::thousand_triangles(near.iter().chain(&near_edge))
            });
            perf::add("n.far", || far.len() as f64);
            perf::add("n.near", || (near.len() + near_edge.len()) as f64);
            perf::time("w.ground", || {
                self.renderer
                    .draw_retained_ground(eye, 0.15, 1.0, sun, sky, fog_range, far, near, near_edge)
            });
        } else {
            for mesh in self.chunks_far.meshes_visible(eye, view) {
                draw_mesh(mesh);
            }
            for mesh in self.chunks.meshes_visible(eye, view) {
                draw_mesh(mesh);
            }
        }
        // The sky, behind the ground and before anything that may blend
        // over it - a lamp's glow, a boost flame.
        self.renderer.draw_sky(eye, sun, sky);
        self.renderer
            .bind_world(eye, 0.15, 1.0, sun, sky, fog_range);
        perf::time("w.gates", || {
            let gates = render::gates_mesh(&self.course, &self.terrain, time);
            self.renderer
                .draw_lit_mesh(&gates, eye, 0.15, 1.0, sun, sky, fog_range, false);
        });

        // Trackside furniture and the towns.
        self.draw_static(eye, sun, sky, fog_range);
        if let Some(mesh) =
            render::start_lights_mesh(&self.course, &self.terrain, self.countdown, self.clock)
        {
            // With the towns' material, as bound by `draw_static`.
            self.renderer
                .draw_lit_mesh(&mesh, eye, 0.35, 0.12, sun, sky, fog_range, true);
        }

        // The buggy gets a stronger highlight than the landscape: it is the one
        // painted, glossy thing in the scene.
        self.renderer
            .bind_world(eye, 0.85, 0.10, sun, sky, fog_range);
        let with_player =
            self.camera.mode != camera::CameraMode::Cockpit || self.screen == Screen::Preview;
        perf::time("w.cars", || {
            if buggies.uploaded() {
                let flexing = buggies.flexing(with_player, true);
                self.renderer
                    .draw_retained_static(eye, 0.85, 0.10, sun, sky, fog_range, flexing, false);
            } else {
                for car in buggies.cars(with_player) {
                    draw_mesh(&car.mesh);
                }
            }
            let placed = buggies.placed(self.buggy_models.as_ref(), with_player);
            self.renderer
                .draw_retained_placed(eye, 0.85, 0.10, sun, sky, fog_range, &placed);
        });

        // Then everything see-through, drawn last so it blends over the world.
        perf::time("w.water", || {
            self.renderer
                .draw_water(&self.terrain, camera3d, time, sun, sky, fog_range)
        });

        self.renderer.bind_world(eye, 0.0, 0.0, sun, sky, fog_range);
        if let Some(mesh) = render::gate_curtain(&self.course, &self.terrain, time) {
            self.renderer
                .draw_lit_mesh(&mesh, eye, 0.0, 0.0, sun, sky, fog_range, false);
        }
        // Dust billboards face the camera, so they need its basis vectors.
        let forward = (camera3d.target - eye).normalize_or(Vec3::Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        perf::time("w.dust", || {
            if let Some(mesh) = self.dust.mesh(right, right.cross(forward)) {
                self.renderer
                    .draw_lit_mesh(&mesh, eye, 0.0, 0.0, sun, sky, fog_range, false);
            }
        });

        self.renderer.unbind();
    }

    fn draw_interface(&self, camera3d: &Camera3D) {
        let fonts = &self.fonts;
        let device = self.input.device();
        match self.screen {
            Screen::Title => {
                // Blink the caret twice a second while the seed is being typed.
                let blink = (get_time() * 2.0) as i64 % 2 == 0;
                hud::draw_title(
                    &self.seed_input,
                    self.records
                        .best(self.parsed_seed(), &self.tuning.world_scale()),
                    blink,
                    &help::title(device, &self.bindings),
                    fonts,
                );
            }
            Screen::Loading => {}
            Screen::Preview => self.draw_preview_hud(),
            Screen::Options => hud::draw_options(&self.options_view()),
            Screen::Racing => self.draw_race_hud(camera3d),
            Screen::Results => {
                let splits: Vec<f32> = self.course.flags.iter().filter_map(|f| f.split).collect();
                hud::draw_results(
                    self.final_position,
                    self.finish_time,
                    self.records.best(self.seed, self.terrain.scale()),
                    self.new_record,
                    &splits,
                    &help::results(device),
                    fonts,
                );
            }
        }
        self.draw_touch();
        // The race HUD draws its own banners; elsewhere only gamepad notices
        // and the like reach here.
        if let (true, Some((label, remaining))) = (self.screen != Screen::Racing, &self.message) {
            hud::draw_banner(label, *remaining, fonts);
        }
    }

    fn draw_race_hud(&self, camera3d: &Camera3D) {
        let minimap = (!self.minimap_line.is_empty()).then(|| hud::Minimap {
            line: &self.minimap_line,
            over: &self.minimap_over,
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
            target_noun: crate::course::TARGET_NOUN,
            seed: self.seed,
            best: self.records.best(self.seed, self.terrain.scale()),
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
            pause: self.pause_view(),
            fonts: &self.fonts,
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

        hud::draw_field_view_hud(self.field_view.layer.label(), &self.fonts);
    }

    fn draw_preview_hud(&self) {
        let Some(preview) = &self.preview else {
            return;
        };
        hud::draw_preview(&hud::PreviewInfo {
            seed: self.seed,
            towns: self
                .terrain
                .towns()
                .iter()
                .map(|town| town.name.as_str())
                .collect(),
            length_m: preview.length(),
            stops: self.course.flags.len(),
            target_noun: crate::course::TARGET_NOUN,
            best: self.records.best(self.seed, self.terrain.scale()),
            minimap: hud::Minimap {
                line: preview.line(),
                over: &[],
                player: preview.position(),
                rivals: Vec::new(),
                target: None,
            },
            help: help::preview(self.input.device()),
            fonts: &self.fonts,
        });
    }

    /// The "3 / 2 / 1" banner, which takes priority over any other message.
    fn countdown_message(&self) -> Option<(String, f32)> {
        (self.countdown > 0.0).then(|| (format!("{}", self.countdown.ceil() as i32), 1.0))
    }

    fn parsed_seed(&self) -> u64 {
        self.seed_input.parse().unwrap_or(0)
    }
}
