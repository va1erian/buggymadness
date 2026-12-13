//! Drawing the game: shadow and reflection passes, the world and the HUD.

use super::*;
use crate::chunks;
use crate::gpu::GpuMesh;
use crate::{camera, gfx, hud, perf, render, tuning};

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
        if self.screen == Screen::Title {
            self.draw_title_screen();
            return;
        }
        if self.screen == Screen::Generation {
            self.draw_generation_screen();
            return;
        }
        if let Screen::Select(step) = self.screen {
            self.draw_select(step);
            return;
        }
        if self.screen == Screen::Loading && self.preview_after_load {
            // The track screen, waiting on its first world.
            clear_background(Color::new(0.05, 0.06, 0.08, 1.0));
            self.draw_track_hud(false);
            self.draw_touch();
            return;
        }
        if self.screen == Screen::Loading {
            let (stage, fraction) = self.loading_progress();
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
        // The eye adapts to where it is: deep in a tunnel it opens up by
        // day and closes down at night, under the lamps.
        let cover = self.terrain.structures().tunnel_cover(camera3d.position);
        let target = gfx::exposure_target(&sky, cover);
        self.renderer.adapt_exposure(target, get_frame_time());
        // The cars' headlights, and every lamp round the camera.
        let slots = gfx::tier().beam_slots();
        let beams = self.headlights(sky.lamps_on.max(cover), slots);
        self.renderer.set_beams(crate::lights::Beams::pack(&beams));
        perf::time("lamps", || {
            let lights = self.props.lights();
            self.renderer.place_lamps(lights, camera3d.position)
        });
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
        // The moon throws no flare.
        hud::draw_sun_flare(&camera3d, sun, sky.sun_color * (1.0 - sky.night));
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
    /// The headlights lighting the road, `on` as far as they are on: the
    /// player's, and those of the rivals nearest it, `count` in all.
    fn headlights(&self, on: f32, count: usize) -> Vec<crate::lights::Beam> {
        if on <= 0.01 || count == 0 {
            return Vec::new();
        }
        let mut rivals: Vec<&crate::vehicle::Vehicle> =
            self.cpu_drivers.iter().map(|d| &d.vehicle).collect();
        let from = self.vehicle.pos;
        rivals.sort_unstable_by(|a, b| a.pos.distance(from).total_cmp(&b.pos.distance(from)));
        std::iter::once(&self.vehicle)
            .chain(rivals)
            .take(count)
            .map(|v| crate::lights::headlights(v.pos, v.rot, on))
            .collect()
    }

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
                .chain(self.props.meshes_within(focus, extent))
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
        retained_ground.extend(self.props.gpu_within(focus, extent));
        retained_ground.extend(buggies.flexing(true, true));
        perf::add("k.shadow", || {
            GpuMesh::thousand_triangles(retained_ground.iter())
        });
        let mut placed = buggies.placed(self.buggy_models.as_ref(), true);
        placed.extend(self.props.placed());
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
        // painted, glossy thing in the scene - the world shader lacquers
        // whatever is drawn this shiny - and none of the ground's grain.
        self.renderer
            .bind_world(eye, 0.85, 0.0, sun, sky, fog_range);
        let with_player =
            self.camera.mode != camera::CameraMode::Cockpit || self.screen == Screen::Preview;
        perf::time("w.cars", || {
            if buggies.uploaded() {
                let flexing = buggies.flexing(with_player, true);
                self.renderer
                    .draw_retained_static(eye, 0.85, 0.0, sun, sky, fog_range, flexing, false);
            } else {
                for car in buggies.cars(with_player) {
                    draw_mesh(&car.mesh);
                }
            }
            let placed = buggies.placed(self.buggy_models.as_ref(), with_player);
            self.renderer
                .draw_retained_placed(eye, 0.85, 0.0, sun, sky, fog_range, &placed);
        });

        // Then everything see-through, drawn last so it blends over the world.
        perf::time("w.water", || {
            self.renderer
                .draw_water(&self.terrain, camera3d, time, sun, sky, fog_range)
        });

        self.renderer.bind_world(eye, 0.0, 0.0, sun, sky, fog_range);
        if let Some(mesh) = render::gate_curtain(&self.course, &self.terrain, time, sky.unlit()) {
            self.renderer
                .draw_lit_mesh(&mesh, eye, 0.0, 0.0, sun, sky, fog_range, false);
        }
        // Dust billboards face the camera, so they need its basis vectors.
        let forward = (camera3d.target - eye).normalize_or(Vec3::Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        perf::time("w.dust", || {
            if let Some(mesh) = self.dust.mesh(right, right.cross(forward), sky.unlit()) {
                self.renderer
                    .draw_lit_mesh(&mesh, eye, 0.0, 0.0, sun, sky, fog_range, false);
            }
        });
        // The lamps' halos, last of all: they fade to nothing at their rims
        // but still write depth there, hiding whatever came after. Larger
        // without the bloom, which spreads a desktop's further.
        let basis = (right, right.cross(forward));
        let lights = self.props.lights();
        let boost = if gfx::tier().bloom() { 1.0 } else { 1.5 };
        if let Some(mesh) = crate::lights::halos(lights, eye, forward, basis, sky.lamps_on, boost) {
            self.renderer
                .draw_lit_mesh(&mesh, eye, 0.0, 0.0, sun, sky, fog_range, false);
        }

        self.renderer.unbind();
    }
}
