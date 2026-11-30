//! Trackside furniture and the towns: static meshes drawn from the GPU.

use super::*;
use crate::perf;

impl Game {
    /// Puts the static meshes on the GPU, once, if the retained pipeline can
    /// draw them.
    pub(super) fn upload_static(&mut self) {
        if self.renderer.retained_available() {
            self.trackside.upload();
            self.townscape.upload();
        }
    }

    /// Draws the trackside furniture and the towns into the main pass.
    pub(super) fn draw_static(
        &mut self,
        eye: Vec3,
        sun: Vec3,
        sky: &gfx::SkyPalette,
        fog_range: Vec2,
    ) {
        if self.renderer.retained_available() {
            // Trackside: painted, so only a hint of surface detail. The towns:
            // plaster, brick, tiles and glass - see `shaders::facade`.
            perf::time("w.trackside", || {
                let meshes = self.trackside.gpu_near(eye);
                self.renderer
                    .draw_retained_static(eye, 0.3, 0.05, sun, sky, fog_range, meshes, false);
            });
            perf::time("w.towns", || {
                let meshes = self.townscape.gpu_near(eye);
                self.renderer
                    .draw_retained_static(eye, 0.35, 0.12, sun, sky, fog_range, meshes, true);
            });
            // What follows (the start lights) is drawn through macroquad with
            // whatever material is bound: the town one, as it always was.
            self.renderer
                .bind_facades(eye, 0.35, 0.12, sun, sky, fog_range);
            return;
        }
        self.renderer
            .bind_world(eye, 0.3, 0.05, sun, sky, fog_range);
        for mesh in self.trackside.meshes_near(eye) {
            draw_mesh(mesh);
        }
        self.renderer
            .bind_facades(eye, 0.35, 0.12, sun, sky, fog_range);
        for mesh in self.townscape.meshes_near(eye) {
            draw_mesh(mesh);
        }
    }

    /// Draws the towns into the reflection pass.
    pub(super) fn draw_towns_reflected(
        &mut self,
        eye: Vec3,
        sun: Vec3,
        sky: &gfx::SkyPalette,
        fog_range: Vec2,
    ) {
        if self.renderer.retained_available() {
            let meshes = self.townscape.gpu_within(eye, 700.0);
            self.renderer
                .draw_retained_static(eye, 0.3, 0.0, sun, sky, fog_range, meshes, true);
            return;
        }
        self.renderer
            .bind_facades(eye, 0.3, 0.0, sun, sky, fog_range);
        for mesh in self.townscape.meshes_within(eye, 700.0) {
            draw_mesh(mesh);
        }
    }
}
