//! Render passes: shadow map, water reflection, sky, world and water.

use super::*;

impl Renderer {
    // -----------------------------------------------------------------------
    // Shadow pass
    // -----------------------------------------------------------------------

    /// Renders `casters` from the sun into the shadow map.
    ///
    /// The shadow volume is centred a little ahead of the buggy so most of its
    /// resolution lands where the driver is looking. It is snapped to whole
    /// texels first: without that, moving the camera slides the sample grid
    /// under every static shadow and the edges crawl.
    ///
    /// The snap has to happen along the shadow camera's own right/up axes, not
    /// the world's x/z/y: `look_at_rh` builds those from the sun direction, so
    /// they only line up with the world axes when the sun sits on a cardinal
    /// azimuth. Flooring world-space coordinates instead left the sample grid
    /// sliding under the light for every other azimuth, which is most of
    /// them: the dynamic shadow on a static decoration a texel or two from
    /// the moving focus would crawl frame to frame, reading as a flicker at
    /// the edge of the shadow volume.
    pub fn shadow_pass<'a>(
        &mut self,
        focus: Vec3,
        casters: impl Iterator<Item = &'a Mesh>,
        retained: &[&crate::gpu::GpuMesh],
        placed: &[(&crate::gpu::GpuMesh, Mat4)],
        sun: Vec3,
        extent: f32,
    ) {
        self.shadow_extent = extent;
        let depth = extent * SHADOW_DEPTH_RATIO;
        let texel = 2.0 * extent / self.tier.shadow_resolution() as f32;

        let forward = (-sun).normalize();
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward).normalize();
        let snap_along = |axis: Vec3| axis * ((focus.dot(axis) / texel).floor() * texel);
        let centre = snap_along(right) + snap_along(up) + forward * focus.dot(forward);

        let camera = Camera3D {
            position: centre + sun * (depth * 0.5),
            target: centre,
            // The sun is never straight up, so world up is a safe reference.
            up: Vec3::Y,
            // For an orthographic camera macroquad reads fovy as the full height
            // of the view volume.
            fovy: extent * 2.0,
            aspect: Some(1.0),
            projection: Projection::Orthographics,
            z_near: 1.0,
            z_far: depth,
            render_target: Some(self.shadow_map.clone()),
            viewport: None,
        };

        self.light_matrix = camera.matrix();

        set_camera(&camera);
        // White is "nothing here", i.e. maximum depth: anything not drawn is lit.
        clear_background(WHITE);
        if let Some(depth) = &self.depth {
            gl_use_material(depth);
        }
        for mesh in casters {
            draw_mesh(mesh);
        }
        if self.depth.is_some() {
            gl_use_default_material();
        }
        self.retained.draw_depth(
            Some(self.shadow_map.render_pass.raw_miniquad_id()),
            self.light_matrix,
            retained.iter().copied(),
        );
        self.retained.draw_depth_placed(
            Some(self.shadow_map.render_pass.raw_miniquad_id()),
            self.light_matrix,
            placed.iter().copied(),
        );
    }

    // -----------------------------------------------------------------------
    // Reflection pass
    // -----------------------------------------------------------------------

    /// Aims the world at the reflection buffer and returns the eye position to
    /// draw it from, or `None` if there is no water shader to consume it.
    ///
    /// The camera is reflected in the water plane, so the mirrored render lines
    /// up with the screen: whatever the water shows at a pixel is what the
    /// mirrored camera drew at that same pixel. That is what lets the water
    /// shader look its reflection up by its own screen position instead of
    /// tracing anything.
    ///
    /// Everything drawn between this and [`Renderer::end_reflection`] must go
    /// through [`Renderer::bind_world`] or [`Renderer::draw_sky`], which are
    /// what apply the clip plane that keeps the lake bed out of the sky.
    pub fn begin_reflection(&mut self, camera: &Camera3D, sky: &SkyPalette) -> Option<Vec3> {
        // Nothing samples the buffer without the water material, so do not fill
        // it. Losing that shader is already a fallback path; this keeps it from
        // also being the most expensive one.
        self.water.as_ref()?;
        self.resize_targets();

        let mirrored = MirrorCamera {
            base: camera.matrix(),
            plane: WATER_LEVEL,
            target: self.reflection.clone(),
        };

        self.pass = Some(self.reflection.render_pass.raw_miniquad_id());
        self.projection = mirrored.matrix();
        set_camera(&mirrored);
        // Haze, not black: the water samples this buffer through a distorted
        // lookup, so the pixels it reaches for past the edge of the geometry
        // should read as distance rather than as a hole.
        clear_background(to_color(sky.haze));
        self.clip_height = WATER_LEVEL - REFLECTION_CLIP_BIAS;

        // The geometry is drawn unmoved and the mirror lives in the matrix, but
        // the shading still has to be evaluated from where the reflected view
        // actually sees the world from - which is the mirrored eye.
        Some(Vec3::new(
            camera.position.x,
            2.0 * WATER_LEVEL - camera.position.y,
            camera.position.z,
        ))
    }

    /// Marks the reflection buffer stale: the pass was skipped this frame,
    /// so the far water sheet - which can show lakes past the reach the pass
    /// is skipped by - shades from the sky instead of last frame's world.
    pub fn skip_reflection(&mut self) {
        self.reflection_ready = false;
    }

    /// Whether the reflection buffer holds a drawn reflection.
    pub fn reflection_ready(&self) -> bool {
        self.reflection_ready
    }

    /// Closes the reflection pass and marks its buffer as usable.
    pub fn end_reflection(&mut self) {
        self.clip_height = NO_CLIP;
        self.reflection_ready = true;
        gl_use_default_material();
    }

    // -----------------------------------------------------------------------
    // Scene passes
    // -----------------------------------------------------------------------

    /// Stands in for the sky when its shader is missing: a pass that will end
    /// in [`Renderer::draw_sky`] starts with this.
    pub fn clear_sky(&self, palette: &SkyPalette) {
        if self.sky.is_none() {
            clear_background(to_color(palette.haze));
        }
    }

    /// Draws the sky. Comes after the ground and before anything that may be
    /// see-through: the dome sits on the far plane, so it only fills what
    /// nothing else has drawn to, and lamps, flames, water and dust blend
    /// over it.
    pub fn draw_sky(&mut self, camera_position: Vec3, sun: Vec3, palette: &SkyPalette) {
        let Some(sky) = &self.sky else { return };

        // The dome's vertices double as view directions, which the shader
        // recovers by subtracting the camera position.
        for (vertex, direction) in self.sky_dome.vertices.iter_mut().zip(&self.dome_directions) {
            vertex.position = camera_position + *direction * SKY_DOME_RADIUS;
        }
        sky.set_uniform("sun_direction", sun);
        sky.set_uniform("sun_color", palette.sun_color);
        sky.set_uniform("zenith_color", palette.zenith);
        sky.set_uniform("fog_color", palette.haze.extend(1.0));
        sky.set_uniform("camera_position", camera_position);
        sky.set_uniform("exposure", self.exposure);
        sky.set_uniform("night", palette.night);
        if self.tier.direct_display() {
            // Not in the reflection pass, whose colour stays linear for the water.
            sky.set_uniform(
                "display_on",
                if self.clip_height < -1.0e6 {
                    1.0f32
                } else {
                    0.0
                },
            );
        }
        gl_use_material(sky);
        draw_mesh(&self.sky_dome);
        gl_use_default_material();
    }

    /// Binds the lit material for solid and emissive geometry.
    ///
    /// `specular` is the highlight strength and `detail` how strongly the
    /// procedural surface noise is applied, both varying by what is being drawn:
    /// the ground wants grain and a matte finish, the buggy wants gloss and
    /// clean paint.
    /// Where the race track's start line and grid are painted: the start
    /// line at arc length `start`, and `rows` grid rows of two slots each,
    /// `spacing` metres apart behind it, `lane` metres either side of the
    /// centre.
    pub fn set_track(&mut self, start: f32, rows: f32, spacing: f32, lane: f32) {
        self.track_start = start;
        self.track_grid = Vec3::new(rows, spacing, lane);
    }

    pub fn bind_world(
        &self,
        camera_position: Vec3,
        specular: f32,
        detail: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
    ) {
        let Some(world) = &self.world else { return };
        world.set_uniform("light_matrix", self.light_matrix);
        world.set_uniform("sun_direction", sun);
        world.set_uniform("sun_color", palette.sun_color);
        world.set_uniform("sky_ambient", palette.sky_ambient);
        world.set_uniform("ground_ambient", palette.ground_ambient);
        world.set_uniform("camera_position", camera_position);
        world.set_uniform("fog_color", palette.haze.extend(1.0));
        world.set_uniform("fog_range", fog_range);
        world.set_uniform(
            "shadow_texel",
            Vec2::splat(1.0 / self.tier.shadow_resolution() as f32),
        );
        world.set_uniform("specular_strength", specular);
        world.set_uniform("detail_strength", detail);
        world.set_uniform("clip_height", self.clip_height);
        world.set_uniform("exposure", self.exposure);
        world.set_uniform("lamps_on", palette.lamps_on);
        let [beam_pos, beam_colour, beam_aim] = self.beam_floats();
        world.set_uniform_array("beam_pos", &beam_pos);
        world.set_uniform_array("beam_colour", &beam_colour);
        world.set_uniform_array("beam_aim", &beam_aim);
        world.set_uniform("beam_count", self.beams.count as f32);
        world.set_uniform("lamp_grid_origin", self.lamp_grid.origin);
        world.set_texture("lamp_grid", self.lamp_grid.texture.clone());
        // Scaled to the shadow map's *actual* texel size this frame - see
        // `shadow_extent`'s doc comment - so the offset stays about a texel
        // wide however the volume is configured, including a live-tuned one.
        world.set_uniform(
            "shadow_normal_offset",
            2.0 * self.shadow_extent / self.tier.shadow_resolution() as f32 * 2.5,
        );
        world.set_texture("shadow_map", self.shadow_map.texture.clone());
        world.set_texture("ground_tex", self.detail.ground.clone());
        world.set_texture("rock_tex", self.detail.rock.clone());
        world.set_texture("cave_tex", self.detail.cave.clone());
        world.set_uniform("track_start", self.track_start);
        world.set_uniform("track_grid", self.track_grid);
        world.set_uniform("far_cut", Vec4::ZERO);
        world.set_uniform("facade", 0.0f32);
        gl_use_material(world);
    }

    /// [`Renderer::bind_world`] for the towns' buildings, whose vertex alpha
    /// is a facade material code - see `shaders::facade`.
    pub fn bind_facades(
        &self,
        camera_position: Vec3,
        specular: f32,
        detail: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
    ) {
        self.bind_world(camera_position, specular, detail, sun, palette, fog_range);
        if let Some(world) = &self.world {
            world.set_uniform("facade", 1.0f32);
        }
    }

    /// Draws the lake surface: a camera-following grid displaced by travelling
    /// waves, shaded with a Fresnel mix of the water body and the planar
    /// reflection filled in by [`Renderer::begin_reflection`] - and then the
    /// rivers' running water (see [`super::rivers`]).
    ///
    /// The camera is needed whole, not just its position: the shader projects
    /// bent reflection rays back onto the reflection buffer, which means it
    /// needs the matrix that buffer was rendered with.
    pub fn draw_water(
        &mut self,
        terrain: &Terrain,
        camera: &Camera3D,
        time: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
    ) {
        self.draw_lake(terrain, camera, time, sun, palette, fog_range);
        self.draw_rivers(terrain, camera, time, sun, palette, fog_range);
    }

    /// The lake half of [`Self::draw_water`].
    fn draw_lake(
        &mut self,
        terrain: &Terrain,
        camera: &Camera3D,
        time: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
    ) {
        self.build_water_mesh(terrain, camera.position);
        self.build_far_water(terrain, camera.position, fog_range.y);
        let (Some(water), Some(mesh)) = (&self.water, &self.water_mesh) else {
            return;
        };
        let camera_position = camera.position;

        // From the GPU when it can be: the grid is sixteen thousand vertices
        // that only change when the camera crosses a cell.
        if let Some(grid) = &self.water_gpu[0] {
            let block = |far_sheet: f32| {
                self.water_block(camera, time, sun, palette, fog_range)
                    .f1(far_sheet)
            };
            let far = self.water_gpu[1].as_ref().map(|far| (block(1.0), far));
            let sheets = far.into_iter().chain([(block(0.0), grid)]).collect();
            let reflection = self.reflection.texture.raw_miniquad_id();
            self.retained.draw_water(self.pass, sheets, reflection);
            return;
        }

        water.set_uniform("time", time);
        water.set_uniform("sun_direction", sun);
        water.set_uniform("sun_color", palette.sun_color);
        water.set_uniform("zenith_color", palette.zenith);
        water.set_uniform("fog_color", palette.haze.extend(1.0));
        water.set_uniform("fog_range", fog_range);
        water.set_uniform("camera_position", camera_position);
        water.set_uniform("shallow_color", SHALLOW_WATER);
        water.set_uniform("deep_color", DEEP_WATER);
        water.set_uniform(
            "reflection_amount",
            if self.reflection_ready { 1.0f32 } else { 0.0 },
        );
        water.set_uniform("reflection_reach", REFLECTION_REACH);
        // The mirrored camera reuses the main camera's projection, so this is
        // the matrix the reflection buffer was drawn with as well.
        water.set_uniform("view_projection", camera.matrix());
        water.set_texture("reflection", self.reflection.texture.clone());
        water.set_uniform("grid_box", self.water_box);
        water.set_uniform("exposure", self.exposure);
        water.set_uniform("light", palette.unlit());

        gl_use_material(water);
        // The far sheet first, cut away under the grid, then the grid.
        if let Some(far) = &self.water_far {
            water.set_uniform("far_sheet", 1.0f32);
            draw_mesh(far);
        }
        water.set_uniform("far_sheet", 0.0f32);
        draw_mesh(mesh);
        gl_use_default_material();
    }

    /// Rebuilds the far water sheet when the camera moves into a new cell
    /// of it, or the fog it reaches to moves.
    fn build_far_water(&mut self, terrain: &Terrain, camera_position: Vec3, reach: f32) {
        let origin = (
            (camera_position.x / FAR_WATER_CELL).round() as i32,
            (camera_position.z / FAR_WATER_CELL).round() as i32,
        );
        let cells = ((2.0 * reach / FAR_WATER_CELL).ceil() as usize + 2)
            .next_multiple_of(2)
            .min(FAR_WATER_MAX_CELLS);
        let key = (terrain.seed, origin.0, origin.1, cells);
        if self.water_far_key == Some(key) {
            return;
        }
        if self.seabed_far.0 != terrain.seed || self.seabed_far.1.len() > 60_000 {
            self.seabed_far = (terrain.seed, std::collections::HashMap::new());
        }
        let cache = &mut self.seabed_far.1;
        self.water_far = Some(far_water_sheet(
            terrain,
            origin,
            FAR_WATER_CELL,
            cells,
            cache,
        ));
        self.water_gpu[1] = self.upload_water(self.water_far.as_ref());
        self.water_far_key = Some(key);
    }

    /// Rebuilds the water grid if the camera has moved into a new cell.
    fn build_water_mesh(&mut self, terrain: &Terrain, camera_position: Vec3) {
        let cell = WATER_EXTENT / WATER_CELLS as f32;
        let origin = (
            (camera_position.x / cell).floor() as i32,
            (camera_position.z / cell).floor() as i32,
        );
        let key = (terrain.seed, origin.0, origin.1);
        if self.water_cell == Some(key) && self.water_mesh.is_some() {
            return;
        }
        if self.seabed.0 != terrain.seed || self.seabed.1.len() > 200_000 {
            self.seabed = (terrain.seed, std::collections::HashMap::new());
        }
        self.water_mesh = Some(water_grid(terrain, origin, cell, &mut self.seabed.1));
        self.water_gpu[0] = self.upload_water(self.water_mesh.as_ref());
        self.water_cell = Some(key);
        self.water_box = Vec3::new(
            origin.0 as f32 * cell,
            origin.1 as f32 * cell,
            WATER_EXTENT * 0.5,
        );
    }

    pub fn unbind(&self) {
        gl_use_default_material();
    }
}

// ---------------------------------------------------------------------------
// The mirrored camera
// ---------------------------------------------------------------------------

/// Renders the world as seen in the water's surface.
///
/// The obvious way to do this is to hand [`Camera3D`] a mirrored eye, target and
/// up vector, and it very nearly works: the geometry lands in the right place
/// and the horizon lines up along the shore. It is also wrong, and wrong in a
/// way that hides. `Camera3D` builds its view with `look_at_rh`, which derives
/// the right vector from a cross product and so always returns a *right-handed*
/// basis - while a reflection reverses handedness. What comes back is therefore
/// the true mirror with its right vector negated: the reflection, flipped left
/// to right. On a still lake facing a roughly symmetric shore that is invisible.
/// Turn the camera and it is not - the reflected world slides the opposite way
/// to the real one, at about twice the rate.
///
/// No choice of `up` fixes it, because `look_at_rh` cannot express an improper
/// transform at all. So the reflection is applied to the world instead of to the
/// camera: same image, expressible as a matrix, and the geometry keeps its true
/// world coordinates for the shader to light and clip with.
struct MirrorCamera {
    /// View-projection of the camera being mirrored.
    base: Mat4,
    /// Height of the mirror plane.
    plane: f32,
    target: RenderTarget,
}

impl Camera for MirrorCamera {
    fn matrix(&self) -> Mat4 {
        // y -> 2 * plane - y, and nothing else moves.
        let reflect = Mat4::from_cols(
            Vec4::new(1.0, 0.0, 0.0, 0.0),
            Vec4::new(0.0, -1.0, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.0, 2.0 * self.plane, 0.0, 1.0),
        );
        self.base * reflect
    }

    fn depth_enabled(&self) -> bool {
        true
    }

    fn render_pass(&self) -> Option<macroquad::texture::RenderPass> {
        Some(self.target.render_pass.clone())
    }

    fn viewport(&self) -> Option<(i32, i32, i32, i32)> {
        None
    }
}
