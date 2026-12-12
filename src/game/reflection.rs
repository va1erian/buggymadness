//! The water reflection pass: the world drawn again from under the lake, for the water shader.

use super::draw::Buggies;
use super::*;
use crate::gpu::GpuMesh;
use crate::{config, gfx, render};

use std::sync::atomic::{AtomicU32, Ordering};

/// Whether this is a handheld's frame, where the reflection pass is made
/// cheaper.
fn handheld() -> bool {
    gfx::tier().is_handheld()
}

/// How far from the eye the reflection pass draws ground on a handheld, in
/// metres.
const REFLECTED_REACH: f32 = 190.0;

impl Game {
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

    pub(super) fn reflection_pass(
        &mut self,
        camera3d: &Camera3D,
        time: f32,
        sun: Vec3,
        sky: &gfx::SkyPalette,
        buggies: &Buggies,
    ) {
        if !self.water_in_view(camera3d.position) {
            self.renderer.skip_reflection();
            return;
        }
        // A handheld redraws the reflection every other frame: the ripples
        // hide a buffer one frame old, and each pass is costly there.
        static FRAME: AtomicU32 = AtomicU32::new(0);
        if handheld()
            && self.renderer.reflection_ready()
            && FRAME.fetch_add(1, Ordering::Relaxed) % 2 == 1
        {
            return;
        }
        let Some(eye) = self.renderer.begin_reflection(camera3d, sky) else {
            return;
        };
        // Mirrored water shows the near shore, not the far hills, through its
        // ripples: the handheld draws only the ground within reach of that.
        let view = self.view(camera3d);
        let view = if handheld() {
            view.within(REFLECTED_REACH)
        } else {
            view
        };
        let fog_range = self.fog_range();

        self.renderer.clear_sky(sky);

        self.renderer
            .bind_world(eye, 0.15, 0.0, sun, sky, fog_range);
        // Only what is in front of the camera: the mirror flips height, not
        // heading, so the same cone the main pass draws covers it.
        if self.renderer.retained_available() {
            // The far ring too, so a distant lake mirrors the hills behind
            // it rather than empty haze.
            // A handheld skips the far ring here: a mirrored distant range is
            // the least noticed part of the reflection and a real share of its
            // cost.
            let far = if handheld() {
                Vec::new()
            } else {
                self.chunks_far.gpu_visible(eye, view)
            };
            let near = self.chunks.gpu_visible(eye, view);
            crate::perf::add("k.refl", || {
                GpuMesh::thousand_triangles(far.iter().chain(&near))
            });
            self.renderer.draw_retained_ground(
                eye,
                0.15,
                0.0,
                sun,
                sky,
                fog_range,
                far,
                near,
                Vec::new(),
            );
        } else {
            for mesh in self.chunks.meshes_visible(eye, view) {
                draw_mesh(mesh);
            }
        }
        self.renderer.draw_sky(eye, sun, sky);
        self.renderer
            .bind_world(eye, 0.15, 0.0, sun, sky, fog_range);
        if !handheld() {
            let gates = render::gates_mesh(&self.course, &self.terrain, time);
            self.renderer
                .draw_lit_mesh(&gates, eye, 0.15, 0.0, sun, sky, fog_range, false);
        }
        self.draw_towns_reflected(eye, sun, sky, fog_range);

        self.renderer
            .bind_world(eye, 0.85, 0.0, sun, sky, fog_range);
        // On a handheld only the player's own car is mirrored.
        let cars = if handheld() { 1 } else { usize::MAX };
        if buggies.uploaded() {
            let flexing = buggies.flexing(true, !handheld());
            self.renderer
                .draw_retained_static(eye, 0.85, 0.0, sun, sky, fog_range, flexing, false);
        } else {
            for car in buggies.cars(true).take(cars) {
                draw_mesh(&car.mesh);
            }
        }
        let placed = buggies.placed_first(self.buggy_models.as_ref(), true, cars);
        self.renderer
            .draw_retained_placed(eye, 0.85, 0.0, sun, sky, fog_range, &placed);

        self.renderer.bind_world(eye, 0.0, 0.0, sun, sky, fog_range);
        if !handheld() {
            if let Some(mesh) = render::gate_curtain(&self.course, &self.terrain, time, sky.unlit())
            {
                self.renderer
                    .draw_lit_mesh(&mesh, eye, 0.0, 0.0, sun, sky, fog_range, false);
            }
        }

        self.renderer.end_reflection();
    }
}
