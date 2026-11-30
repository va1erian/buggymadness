//! The sky view: the race seen from above, drawn for a handheld's second screen.

use super::draw::Buggies;
use super::*;
use crate::second_screen::SkyView;
use crate::{gfx, render};

/// Radius of ground drawn round the car, in metres: what the camera can see
/// from its height, with room to spare for the corners. Kept tight - this
/// pass runs on a handheld's GPU beside the main one.
const REACH: f32 = 220.0;

impl Game {
    /// Draws the world from above the car into the overhead target and sends
    /// it to the second screen. Does nothing without one, and only while a
    /// race (or the fly-over) is on, so menus leave the screen on its last view.
    pub(super) fn draw_sky_view(
        &mut self,
        time: f32,
        sun: Vec3,
        sky: &gfx::SkyPalette,
        buggies: &Buggies,
    ) {
        if !matches!(self.screen, Screen::Racing | Screen::Preview) {
            return;
        }
        let Some(size) = self.sky_view.wanted() else {
            return;
        };
        let car = self.vehicle.pos;
        let camera = SkyView::camera(car, self.vehicle.forward(), size, self.far_clip());
        let eye = camera.position;
        let fog_range = self.fog_range() + Vec2::splat(eye.y);

        self.renderer.begin_overhead(&camera, size, sky);
        self.renderer
            .bind_world(eye, 0.15, 1.0, sun, sky, fog_range);
        if self.renderer.retained_available() {
            // The near ring alone: from this height nothing past it is in view.
            let near = self.chunks.gpu_near(car, REACH);
            self.renderer.draw_retained_ground(
                eye,
                0.15,
                1.0,
                sun,
                sky,
                fog_range,
                Vec::new(),
                near,
            );
        } else {
            for mesh in self.chunks.meshes_near(car, REACH) {
                draw_mesh(mesh);
            }
        }
        draw_mesh(&render::gates_mesh(&self.course, &self.terrain, time));

        self.renderer
            .bind_world(eye, 0.3, 0.05, sun, sky, fog_range);
        for mesh in self.trackside.meshes_near(car) {
            draw_mesh(mesh);
        }
        self.renderer
            .bind_facades(eye, 0.35, 0.12, sun, sky, fog_range);
        for mesh in self.townscape.meshes_within(car, REACH) {
            draw_mesh(mesh);
        }

        self.renderer
            .bind_world(eye, 0.85, 0.10, sun, sky, fog_range);
        for buggy in buggies.cars(true) {
            draw_mesh(&buggy.mesh);
        }
        let placed = buggies.placed(self.buggy_models.as_ref(), true);
        self.renderer
            .draw_retained_placed(eye, 0.85, 0.10, sun, sky, fog_range, &placed);

        self.renderer.bind_world(eye, 0.0, 0.0, sun, sky, fog_range);
        if let Some(mesh) = render::gate_curtain(&self.course, &self.terrain, time) {
            draw_mesh(&mesh);
        }
        self.renderer.unbind();

        if let Some(target) = self.renderer.end_overhead() {
            self.sky_view.present(target);
        }
    }
}
