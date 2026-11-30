//! The overhead pass: the world from above, into a small target for the second screen.

use super::*;

impl Renderer {
    /// Aims drawing at the overhead target, sized `size`, from `camera`, and
    /// clears it to haze. Everything is then drawn as in the main pass; end
    /// it with [`Renderer::end_overhead`].
    ///
    /// The target is plain: no multisampling, no bloom and no reflection, so
    /// the water shades from the sky - a second run over the world is paid
    /// for at the display's size, which is small.
    pub fn begin_overhead(&mut self, camera: &Camera3D, size: (u32, u32), sky: &SkyPalette) {
        let stale = self
            .overhead
            .as_ref()
            .is_none_or(|t| (t.texture.width() as u32, t.texture.height() as u32) != size);
        if stale {
            let target = render_target_ex(
                size.0,
                size.1,
                RenderTargetParams {
                    depth: true,
                    sample_count: 1,
                },
            );
            target.texture.set_filter(FilterMode::Linear);
            self.overhead = Some(target);
        }
        let target = self.overhead.clone().expect("built above");
        let overhead = Camera3D {
            position: camera.position,
            target: camera.target,
            up: camera.up,
            fovy: camera.fovy,
            aspect: camera.aspect,
            projection: camera.projection,
            z_near: camera.z_near,
            z_far: camera.z_far,
            render_target: Some(target.clone()),
            viewport: None,
        };
        self.pass = Some(target.render_pass.raw_miniquad_id());
        self.projection = overhead.matrix();
        set_camera(&overhead);
        clear_background(to_color(sky.haze));
        self.reflection_ready = false;
    }

    /// Closes the overhead pass and returns what it drew.
    pub fn end_overhead(&mut self) -> Option<&RenderTarget> {
        set_default_camera();
        gl_use_default_material();
        self.overhead.as_ref()
    }
}
