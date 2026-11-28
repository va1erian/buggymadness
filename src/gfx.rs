//! The renderer: materials, the shadow pass, the sky and the water surface.
//!
//! Lighting is per pixel. The world is drawn three times each frame - once from
//! the sun into a shadow map, once from the camera mirrored in the water plane
//! into the reflection buffer, and once from the camera itself - and the shadow
//! map is sampled with a nine-tap filter to soften its edges.
//!
//! Everything here is deliberately failure-tolerant: if a shader will not
//! compile on the host's driver, the material is simply absent and the affected
//! pass falls back to macroquad's default material. A missing highlight is
//! better than a black screen.

use macroquad::camera::{Camera, Camera3D, Projection};
use macroquad::prelude::*;
use macroquad::window::miniquad::*;

use crate::config::{DEEP_WATER, SHALLOW_WATER, WATER_LEVEL};
use crate::terrain::Terrain;

/// Resolution of the shadow map, in texels per side. Fixed - unlike the
/// extent below, this is a texture size, not a distance, and does not follow
/// `Tuning::shadow_distance`; widening the extent at a fixed resolution
/// simply spends the same texel budget over more ground, coarsening shadows
/// rather than growing the texture.
const SHADOW_RESOLUTION: u32 = 4096;
/// Default half-width of the area the shadow map covers, in metres - live at
/// `Tuning::shadow_distance` from here, not read directly; see
/// [`Renderer::shadow_pass`]. Small enough to keep the texels dense around
/// the buggy, which is the only place shadow detail is legible at speed.
const SHADOW_EXTENT: f32 = 85.0;
/// How far back along the sun ray the shadow camera sits, and how deep it
/// sees, as a multiple of the *live* extent [`Renderer::shadow_pass`] is
/// actually called with - so a wider tuned distance keeps proportionally
/// deep coverage instead of clipping tall geometry it would have caught at
/// the default extent.
const SHADOW_DEPTH_RATIO: f32 = 420.0 / SHADOW_EXTENT;

/// Side length of the water grid, in metres, and how many cells it is cut into.
///
/// The cell size is what the shoreline is drawn at: the depth of water over the
/// seabed is a per-vertex value, so at ten metres a cell the shallows break up
/// into visible triangles. At five they do not.
///
/// A higher-resolution grid was tried here to soften the shoreline's sawtooth
/// (the render mesh's diagonals all cut the same way, so a shallow/foam
/// boundary crossing the grid at an angle shows the triangulation through it)
/// but reverted: raising this past a chunk's worth of vertices corrupted
/// geometry well beyond the water, not just the shore. Left at the original
/// value until that regression is understood - see git history for the
/// attempt and revert.
const WATER_EXTENT: f32 = 620.0;
const WATER_CELLS: usize = 128;

/// Metres the water plane sits above `WATER_LEVEL` - see [`water_grid`]'s doc
/// comment for why a flat plane exactly at `WATER_LEVEL` fights the rising
/// shoreline for depth, worst from far off at a shallow angle.
const WATER_BIAS: f32 = 0.15;

/// The seabed under the water grid is sampled every this many cells and
/// interpolated across the vertices in between.
///
/// Depth over the bed varies over tens of metres, so it does not need a sample
/// per vertex - and it must not have one, because `Terrain::height` is eleven
/// octaves of noise and the grid is sixteen thousand vertices. At this stride
/// the lattice costs the same 4k samples the old ten-metre grid did, and the
/// render mesh is four times finer than the lattice for free.
const SEABED_STRIDE: usize = 2;

/// The planar reflection is rendered at this fraction of the window size.
///
/// Full size, because halving it buys nothing. The pass is a second run over
/// the whole visible world and it is bound by that geometry, not by fill: on a
/// lake view it measured 2.5 ms either way, while against a scene target that
/// is itself 1.5x oversampled a half-size buffer lands three times magnified on
/// screen. Paying the same for visible blocks is not a trade.
const REFLECTION_DIVISOR: u32 = 1;

/// How far a bent reflection ray is followed before being projected back onto
/// the reflection buffer, in metres.
///
/// It stands in for the distance to whatever is being reflected, which nothing
/// here knows. It only ever scales how far the ripples push the reflected world
/// about: on flat water the lookup is the exact mirror whatever this is set to.
/// Higher is more physical for a distant shore and less legible - past twenty
/// or so the reflection stops holding together as an image and reads as noise.
const REFLECTION_REACH: f32 = 12.0;

/// How far below the surface the reflection pass keeps drawing.
///
/// The cut has to sit slightly under the water plane rather than exactly on it:
/// the surface itself is displaced by waves, so a cut at the flat plane opens a
/// hairline gap along every shore where the reflection has nothing to show.
const REFLECTION_CLIP_BIAS: f32 = 0.6;

/// `clip_height` for every pass that is not the reflection: below the world.
const NO_CLIP: f32 = -1.0e9;

/// The world is rendered at this multiple of the window size and downsampled on
/// the way to the screen. Supersampling costs fill rate and nothing else, and it
/// is the cheapest way to clean up the hard edges a low-poly world is full of.
const SUPERSAMPLE: f32 = 1.0;

/// The bloom chain runs at a fraction of the screen size. Blurring at reduced
/// resolution is both cheaper and wider for the same tap count.
const BLOOM_DIVISOR: u32 = 4;

/// Radius the sky dome is drawn at. Any value works; this one keeps it clear of
/// the near plane without needing a distant far plane.
const SKY_DOME_RADIUS: f32 = 40.0;

// ---------------------------------------------------------------------------
// Scene lighting
// ---------------------------------------------------------------------------

/// Direction *towards* the sun, from its elevation and azimuth in degrees.
///
/// Elevation is measured up from the horizon and azimuth around it from +Z, so
/// this is an ordinary horizontal-coordinate sky position: the same pair of
/// numbers an ephemeris would give for a real sun. Both are tunable from the
/// panel, which is what lets the sky be dialled from a low, raking evening
/// light to a high midday one without a rebuild.
pub fn sun_direction(elevation_deg: f32, azimuth_deg: f32) -> Vec3 {
    let elevation = elevation_deg.to_radians();
    let azimuth = azimuth_deg.to_radians();
    let horizontal = elevation.cos();
    Vec3::new(
        horizontal * azimuth.sin(),
        elevation.sin(),
        horizontal * azimuth.cos(),
    )
}

/// The high-noon palette: what the sky, ambient light and sun disc look like
/// with the sun well clear of the horizon.
const SUN_COLOR: Vec3 = Vec3::new(1.62, 1.44, 1.12);
const SKY_AMBIENT: Vec3 = Vec3::new(0.26, 0.36, 0.54);
const GROUND_AMBIENT: Vec3 = Vec3::new(0.15, 0.13, 0.10);
const ZENITH: Vec3 = Vec3::new(0.16, 0.38, 0.92);
const HAZE: Vec3 = Vec3::new(0.66, 0.78, 0.94);

/// The low-sun palette: what the same points look like with the sun sitting
/// just above the horizon, the way real skies redden as the light rakes
/// through more atmosphere.
const SUN_COLOR_LOW: Vec3 = Vec3::new(2.10, 1.05, 0.55);
const SKY_AMBIENT_LOW: Vec3 = Vec3::new(0.30, 0.24, 0.30);
const GROUND_AMBIENT_LOW: Vec3 = Vec3::new(0.17, 0.11, 0.09);
const ZENITH_LOW: Vec3 = Vec3::new(0.20, 0.20, 0.40);
const HAZE_LOW: Vec3 = Vec3::new(0.95, 0.58, 0.40);

/// Sky, ambient and sun colours for one frame, derived from the sun's
/// elevation so a low sun reddens the whole scene rather than just itself.
pub struct SkyPalette {
    pub sun_color: Vec3,
    pub sky_ambient: Vec3,
    pub ground_ambient: Vec3,
    pub zenith: Vec3,
    pub haze: Vec3,
}

/// Blends between the low-sun and high-noon palettes over this elevation
/// range, in degrees. Below it the sky is fully the sunset palette; above it,
/// fully the midday one.
const PALETTE_LOW_DEG: f32 = 8.0;
const PALETTE_HIGH_DEG: f32 = 42.0;

pub fn sky_palette(elevation_deg: f32) -> SkyPalette {
    let t =
        ((elevation_deg - PALETTE_LOW_DEG) / (PALETTE_HIGH_DEG - PALETTE_LOW_DEG)).clamp(0.0, 1.0);
    let t = t * t * (3.0 - 2.0 * t);
    SkyPalette {
        sun_color: SUN_COLOR_LOW.lerp(SUN_COLOR, t),
        sky_ambient: SKY_AMBIENT_LOW.lerp(SKY_AMBIENT, t),
        ground_ambient: GROUND_AMBIENT_LOW.lerp(GROUND_AMBIENT, t),
        zenith: ZENITH_LOW.lerp(ZENITH, t),
        haze: HAZE_LOW.lerp(HAZE, t),
    }
}

fn to_color(v: Vec3) -> Color {
    Color::new(v.x, v.y, v.z, 1.0)
}

pub struct Renderer {
    world: Option<Material>,
    depth: Option<Material>,
    sky: Option<Material>,
    water: Option<Material>,
    /// Sun's-eye depth buffer, written each frame by [`Renderer::shadow_pass`].
    shadow_map: RenderTarget,
    /// The world seen from the camera mirrored in the water plane, written by
    /// [`Renderer::begin_reflection`] and sampled by the water shader.
    reflection: RenderTarget,
    /// Whether [`Renderer::begin_reflection`] has filled that buffer. Until it
    /// has, the water falls back to shading its reflection from the sky.
    reflection_ready: bool,
    /// World height below which lit geometry is discarded. Only the reflection
    /// pass sets this; every other pass leaves it far under the terrain.
    clip_height: f32,
    /// Light view-projection matrix matching the current shadow map contents.
    light_matrix: Mat4,
    /// The world-metre half-width [`Renderer::shadow_pass`] was last called
    /// with - tunable now (`Tuning::shadow_distance`), so [`Renderer::bind_world`]
    /// reads it back here rather than a fixed constant, to keep
    /// `shadow_normal_offset` scaled to the *actual* texel size of whatever
    /// extent this frame's shadow map was rendered at.
    shadow_extent: f32,
    sky_dome: Mesh,
    /// Unit direction for each sky dome vertex, used to re-centre the dome on
    /// the camera every frame.
    dome_directions: Vec<Vec3>,
    /// The water grid, with the terrain seed and camera cell it was built for.
    /// The grid is snapped to whole cells, so it only changes when the camera
    /// crosses one - rebuilding it every frame is thousands of terrain samples
    /// for a mesh that is usually identical to the last one. The seed is in the
    /// key because a new race can start in the same cell over a different
    /// seabed, and a cache that missed that would float the old shoreline on
    /// the new lake.
    water_mesh: Option<Mesh>,
    water_cell: Option<(u64, i32, i32)>,
    /// Seabed heights already sampled for the water grid, by lattice point,
    /// and the seed they belong to. Consecutive grids overlap almost
    /// entirely, so each rebuild only samples the strip it newly covers.
    seabed: (u64, std::collections::HashMap<(i32, i32), f32>),

    bright: Option<Material>,
    blur: Option<Material>,
    composite: Option<Material>,
    /// The world is rendered here, then tone mapped onto the screen.
    scene: RenderTarget,
    /// Ping-pong pair for the bloom blur, at `BLOOM_DIVISOR` of screen size.
    bloom: [RenderTarget; 2],
    /// Size the offscreen targets were built for, so they can follow a resize.
    target_size: (u32, u32),
    /// The baked detail textures the world shader samples - see [`crate::texgen`].
    detail: crate::texgen::DetailTextures,
    /// Race track markings: the start line's arc length, then the grid's
    /// row count, row spacing and lane offset. See [`Renderer::set_track`].
    track_start: f32,
    track_grid: Vec3,
    /// The pipelines retained geometry is drawn with - see [`crate::gpu`].
    retained: crate::gpu::Retained,
    /// The render pass and view-projection the current pass draws with,
    /// for retained geometry, which does not go through macroquad's camera.
    pass: Option<macroquad::window::miniquad::RenderPass>,
    projection: Mat4,
    /// Centre and inner edge of the near ring's geomorph band - see
    /// [`Renderer::set_morph`].
    morph_centre: Vec2,
    morph_start: f32,
}

impl Renderer {
    pub fn new() -> Self {
        let shadow_map = render_target_ex(
            SHADOW_RESOLUTION,
            SHADOW_RESOLUTION,
            RenderTargetParams {
                depth: true,
                ..Default::default()
            },
        );
        shadow_map.texture.set_filter(FilterMode::Linear);

        let (sky_dome, dome_directions) = build_sky_dome();
        let size = screen_size();
        let (scene, bloom, reflection) = build_scene_targets(size);

        Self {
            world: build_world_material(),
            depth: build_depth_material(),
            sky: build_sky_material(),
            water: build_water_material(),
            shadow_map,
            reflection,
            reflection_ready: false,
            clip_height: NO_CLIP,
            light_matrix: Mat4::IDENTITY,
            shadow_extent: SHADOW_EXTENT,
            sky_dome,
            dome_directions,
            water_mesh: None,
            water_cell: None,
            seabed: (u64::MAX, std::collections::HashMap::new()),

            bright: build_bright_material(),
            blur: build_blur_material(),
            composite: build_composite_material(),
            scene,
            bloom,
            target_size: size,
            detail: crate::texgen::DetailTextures::bake(),
            track_start: -1.0e6,
            track_grid: Vec3::ZERO,
            retained: crate::gpu::Retained::new(),
            pass: None,
            projection: Mat4::IDENTITY,
            morph_centre: Vec2::ZERO,
            morph_start: 1.0e9,
        }
    }

    /// Whether retained geometry can be drawn at all on this machine.
    pub fn retained_available(&self) -> bool {
        self.retained.available()
    }

    /// Where the near ring blends into the far one: a square of half-width
    /// `half_extent` round `centre` - see `chunks::morph_deltas`.
    pub fn set_morph(&mut self, centre: Vec3, half_extent: f32) {
        self.morph_centre = Vec2::new(centre.x, centre.z);
        self.morph_start = half_extent - crate::chunks::GEOMORPH_BAND;
    }

    /// Draws retained `meshes` lit, into the current pass - the same
    /// shading [`Renderer::bind_world`] sets up for macroquad meshes.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_retained(
        &self,
        camera_position: Vec3,
        specular: f32,
        detail: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
        meshes: &[&crate::gpu::GpuMesh],
    ) {
        let block = crate::gpu::Block::default()
            .mat4(self.projection)
            .mat4(Mat4::IDENTITY)
            .mat4(self.light_matrix)
            .f1(2.0 * self.shadow_extent / SHADOW_RESOLUTION as f32 * 2.5)
            .f2(self.morph_centre)
            .f2(Vec2::new(self.morph_start, crate::chunks::GEOMORPH_BAND))
            .f1(self.track_start)
            .f3(self.track_grid)
            .f3(sun)
            .f3(palette.sun_color)
            .f3(palette.sky_ambient)
            .f3(palette.ground_ambient)
            .f3(camera_position)
            .f4(palette.haze.extend(1.0))
            .f2(fog_range)
            .f2(Vec2::splat(1.0 / SHADOW_RESOLUTION as f32))
            .f1(specular)
            .f1(detail)
            .f1(self.clip_height);
        self.retained.draw_world(
            self.pass,
            block,
            [
                self.shadow_map.texture.raw_miniquad_id(),
                self.detail.ground.raw_miniquad_id(),
                self.detail.rock.raw_miniquad_id(),
            ],
            meshes.iter().copied(),
        );
    }

    /// Rebuilds the offscreen targets when the window changes size.
    fn resize_targets(&mut self) {
        let size = screen_size();
        if size == self.target_size {
            return;
        }
        let (scene, bloom, reflection) = build_scene_targets(size);
        self.scene = scene;
        self.bloom = bloom;
        self.reflection = reflection;
        // The old reflection is gone with its buffer; the water shades from the
        // sky for the one frame it takes to fill the new one.
        self.reflection_ready = false;
        self.target_size = size;
    }

    /// Begins the scene pass, directing the world into the offscreen target.
    ///
    /// The clear is not optional: the shadow pass has already cleared its own
    /// target this frame, and macroquad counts that as the clear for the frame
    /// and skips the implicit one - which would leave a stale depth buffer here
    /// and reject every solid draw.
    pub fn begin_scene(&mut self, camera: &Camera3D) {
        self.resize_targets();

        // Camera3D is not Clone, so the scene camera is rebuilt from the game's
        // camera with the offscreen target attached.
        let scene_camera = Camera3D {
            position: camera.position,
            target: camera.target,
            up: camera.up,
            fovy: camera.fovy,
            aspect: camera.aspect,
            projection: camera.projection,
            z_near: camera.z_near,
            z_far: camera.z_far,
            render_target: self.post_enabled().then(|| self.scene.clone()),
            viewport: camera.viewport,
        };
        self.pass = self
            .post_enabled()
            .then(|| self.scene.render_pass.raw_miniquad_id());
        self.projection = scene_camera.matrix();
        set_camera(&scene_camera);
        clear_background(BLACK);
    }

    /// Resolves the scene onto the screen: bloom, tone mapping and vignette.
    ///
    /// `speed` is the speed of the buggy as a fraction of its top speed, and
    /// drives the radial blur.
    pub fn present(&self, speed: f32) {
        if !self.post_enabled() {
            set_default_camera();
            return;
        }

        let bright = self.bright.as_ref().expect("checked by post_enabled");
        let blur = self.blur.as_ref().expect("checked by post_enabled");
        let composite = self.composite.as_ref().expect("checked by post_enabled");
        let bloom_size = vec2(
            self.bloom[0].texture.width(),
            self.bloom[0].texture.height(),
        );

        // Bright pass: scene into bloom[0], at reduced resolution. Not
        // displayed on its own, so no flip - see blit's doc comment.
        bright.set_uniform("threshold", 0.72f32);
        blit(
            &self.scene.texture,
            Some(&self.bloom[0]),
            bright,
            bloom_size,
            false,
        );

        // Two separable blur passes, ping-ponging between the bloom targets.
        // Also unflipped - the Gaussian blur is orientation-agnostic, and
        // these are still offscreen intermediates.
        blur.set_uniform("direction", Vec2::new(1.0 / bloom_size.x, 0.0));
        blit(
            &self.bloom[0].texture,
            Some(&self.bloom[1]),
            blur,
            bloom_size,
            false,
        );
        blur.set_uniform("direction", Vec2::new(0.0, 1.0 / bloom_size.y));
        blit(
            &self.bloom[1].texture,
            Some(&self.bloom[0]),
            blur,
            bloom_size,
            false,
        );

        // Composite onto the screen.
        composite.set_uniform("bloom_strength", 0.55f32);
        composite.set_uniform("speed_blur", speed.clamp(0.0, 1.0).powf(1.5) * 1.2);
        composite.set_uniform("vignette_strength", 0.38f32);
        composite.set_uniform("exposure", 1.30f32);
        composite.set_uniform("saturation", 1.08f32);
        composite.set_texture("bloom", self.bloom[0].texture.clone());
        blit(
            &self.scene.texture,
            None,
            composite,
            vec2(screen_width(), screen_height()),
            true,
        );

        set_default_camera();
    }

    /// Whether the whole post chain compiled. If any part of it is missing, the
    /// world is drawn straight to the screen instead.
    fn post_enabled(&self) -> bool {
        self.bright.is_some() && self.blur.is_some() && self.composite.is_some()
    }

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
        sun: Vec3,
        extent: f32,
    ) {
        self.shadow_extent = extent;
        let depth = extent * SHADOW_DEPTH_RATIO;
        let texel = 2.0 * extent / SHADOW_RESOLUTION as f32;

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

    /// Closes the reflection pass and marks its buffer as usable.
    pub fn end_reflection(&mut self) {
        self.clip_height = NO_CLIP;
        self.reflection_ready = true;
        gl_use_default_material();
    }

    // -----------------------------------------------------------------------
    // Scene passes
    // -----------------------------------------------------------------------

    /// Draws the sky. Must come first: the sky material has no depth test, so it
    /// fills the frame and everything after it draws on top.
    pub fn draw_sky(&mut self, camera_position: Vec3, sun: Vec3, palette: &SkyPalette) {
        let Some(sky) = &self.sky else {
            clear_background(to_color(palette.haze));
            return;
        };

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
        world.set_uniform("shadow_texel", Vec2::splat(1.0 / SHADOW_RESOLUTION as f32));
        world.set_uniform("specular_strength", specular);
        world.set_uniform("detail_strength", detail);
        world.set_uniform("clip_height", self.clip_height);
        // Scaled to the shadow map's *actual* texel size this frame - see
        // `shadow_extent`'s doc comment - so the offset stays about a texel
        // wide however the volume is configured, including a live-tuned one.
        world.set_uniform(
            "shadow_normal_offset",
            2.0 * self.shadow_extent / SHADOW_RESOLUTION as f32 * 2.5,
        );
        world.set_texture("shadow_map", self.shadow_map.texture.clone());
        world.set_texture("ground_tex", self.detail.ground.clone());
        world.set_texture("rock_tex", self.detail.rock.clone());
        world.set_uniform("track_start", self.track_start);
        world.set_uniform("track_grid", self.track_grid);
        gl_use_material(world);
    }

    /// Draws the lake surface: a camera-following grid displaced by travelling
    /// waves, shaded with a Fresnel mix of the water body and the planar
    /// reflection filled in by [`Renderer::begin_reflection`].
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
        self.build_water_mesh(terrain, camera.position);
        let (Some(water), Some(mesh)) = (&self.water, &self.water_mesh) else {
            return;
        };
        let camera_position = camera.position;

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

        gl_use_material(water);
        draw_mesh(mesh);
        gl_use_default_material();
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
        self.water_cell = Some(key);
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

// ---------------------------------------------------------------------------
// Materials
// ---------------------------------------------------------------------------

/// Standard pipeline for depth-tested geometry with alpha blending.
///
/// miniquad ties the depth *test* to `depth_write`: turning writes off disables
/// testing altogether. So there is no "test but do not write" pass available
/// here - transparent surfaces write depth like everything else and are simply
/// drawn last.
fn pipeline(depth: bool) -> PipelineParams {
    PipelineParams {
        depth_test: if depth {
            Comparison::LessOrEqual
        } else {
            Comparison::Always
        },
        depth_write: depth,
        color_blend: Some(BlendState::new(
            Equation::Add,
            BlendFactor::Value(BlendValue::SourceAlpha),
            BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
        )),
        ..Default::default()
    }
}

/// Compiles a material, reporting rather than panicking on failure so a driver
/// that dislikes one shader does not take the whole game down.
fn compile(name: &str, vertex: &str, fragment: &str, params: MaterialParams) -> Option<Material> {
    if !matches!(
        unsafe { get_internal_gl() }.quad_context.info().backend,
        Backend::OpenGl
    ) {
        return None;
    }
    match load_material(ShaderSource::Glsl { vertex, fragment }, params) {
        Ok(material) => Some(material),
        Err(error) => {
            eprintln!("shader '{name}' failed to compile: {error}");
            None
        }
    }
}

fn build_world_material() -> Option<Material> {
    compile(
        "world",
        crate::shaders::WORLD_VERTEX,
        &crate::shaders::world_fragment(),
        MaterialParams {
            pipeline_params: pipeline(true),
            textures: vec![
                "shadow_map".to_string(),
                "ground_tex".to_string(),
                "rock_tex".to_string(),
            ],
            uniforms: vec![
                UniformDesc::new("track_start", UniformType::Float1),
                UniformDesc::new("track_grid", UniformType::Float3),
                UniformDesc::new("light_matrix", UniformType::Mat4),
                UniformDesc::new("sun_direction", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("sky_ambient", UniformType::Float3),
                UniformDesc::new("ground_ambient", UniformType::Float3),
                UniformDesc::new("camera_position", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float4),
                UniformDesc::new("fog_range", UniformType::Float2),
                UniformDesc::new("shadow_texel", UniformType::Float2),
                UniformDesc::new("specular_strength", UniformType::Float1),
                UniformDesc::new("detail_strength", UniformType::Float1),
                UniformDesc::new("shadow_normal_offset", UniformType::Float1),
                UniformDesc::new("clip_height", UniformType::Float1),
            ],
        },
    )
}

fn build_depth_material() -> Option<Material> {
    compile(
        "depth",
        crate::shaders::DEPTH_VERTEX,
        &crate::shaders::depth_fragment(),
        MaterialParams {
            pipeline_params: pipeline(true),
            ..Default::default()
        },
    )
}

fn build_sky_material() -> Option<Material> {
    compile(
        "sky",
        crate::shaders::SKY_VERTEX,
        crate::shaders::SKY_FRAGMENT,
        MaterialParams {
            // No depth interaction at all: the dome is a background fill.
            pipeline_params: pipeline(false),
            uniforms: vec![
                UniformDesc::new("sun_direction", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("zenith_color", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float4),
                UniformDesc::new("camera_position", UniformType::Float3),
            ],
            ..Default::default()
        },
    )
}

fn build_bright_material() -> Option<Material> {
    compile(
        "bright",
        crate::shaders::POST_VERTEX,
        crate::shaders::BRIGHT_FRAGMENT,
        MaterialParams {
            pipeline_params: pipeline(false),
            uniforms: vec![UniformDesc::new("threshold", UniformType::Float1)],
            ..Default::default()
        },
    )
}

fn build_blur_material() -> Option<Material> {
    compile(
        "blur",
        crate::shaders::POST_VERTEX,
        crate::shaders::BLUR_FRAGMENT,
        MaterialParams {
            pipeline_params: pipeline(false),
            uniforms: vec![UniformDesc::new("direction", UniformType::Float2)],
            ..Default::default()
        },
    )
}

fn build_composite_material() -> Option<Material> {
    compile(
        "composite",
        crate::shaders::POST_VERTEX,
        crate::shaders::COMPOSITE_FRAGMENT,
        MaterialParams {
            pipeline_params: pipeline(false),
            textures: vec!["bloom".to_string()],
            uniforms: vec![
                UniformDesc::new("bloom_strength", UniformType::Float1),
                UniformDesc::new("speed_blur", UniformType::Float1),
                UniformDesc::new("vignette_strength", UniformType::Float1),
                UniformDesc::new("exposure", UniformType::Float1),
                UniformDesc::new("saturation", UniformType::Float1),
            ],
        },
    )
}

fn build_water_material() -> Option<Material> {
    compile(
        "water",
        &crate::shaders::water_vertex(),
        &crate::shaders::water_fragment(),
        MaterialParams {
            pipeline_params: pipeline(true),
            textures: vec!["reflection".to_string()],
            uniforms: vec![
                UniformDesc::new("time", UniformType::Float1),
                UniformDesc::new("sun_direction", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("zenith_color", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float4),
                UniformDesc::new("fog_range", UniformType::Float2),
                UniformDesc::new("camera_position", UniformType::Float3),
                UniformDesc::new("shallow_color", UniformType::Float3),
                UniformDesc::new("deep_color", UniformType::Float3),
                UniformDesc::new("reflection_amount", UniformType::Float1),
                UniformDesc::new("reflection_reach", UniformType::Float1),
                UniformDesc::new("view_projection", UniformType::Mat4),
            ],
        },
    )
}

// ---------------------------------------------------------------------------
// Offscreen targets
// ---------------------------------------------------------------------------

fn screen_size() -> (u32, u32) {
    (
        screen_width().max(1.0) as u32,
        screen_height().max(1.0) as u32,
    )
}

fn build_scene_targets(
    (width, height): (u32, u32),
) -> (RenderTarget, [RenderTarget; 2], RenderTarget) {
    // The scene target carries depth and multisampling, and is rendered larger
    // than the window; the bloom targets are plain colour buffers at a fraction
    // of the window size.
    let scene = render_target_ex(
        (width as f32 * SUPERSAMPLE) as u32,
        (height as f32 * SUPERSAMPLE) as u32,
        RenderTargetParams {
            depth: true,
            sample_count: 4,
        },
    );
    scene.texture.set_filter(FilterMode::Linear);

    let bloom = [(); 2].map(|()| {
        let target = render_target(
            (width / BLOOM_DIVISOR).max(1),
            (height / BLOOM_DIVISOR).max(1),
        );
        target.texture.set_filter(FilterMode::Linear);
        target
    });

    // The reflection buffer keeps the window's aspect ratio: the mirrored
    // camera reuses the main camera's projection, which macroquad derives from
    // the window rather than from whatever it is drawing into.
    let reflection = render_target_ex(
        (width / REFLECTION_DIVISOR).max(1),
        (height / REFLECTION_DIVISOR).max(1),
        RenderTargetParams {
            depth: true,
            sample_count: 1,
        },
    );
    reflection.texture.set_filter(FilterMode::Linear);

    (scene, bloom, reflection)
}

/// Runs one full-screen pass: draws `source` through `material` into `target`,
/// or onto the screen when `target` is `None`.
///
/// Render target textures are stored bottom up, so a blit that lands on
/// screen (or otherwise feeds something read at the same UV as a
/// right-way-round texture, like `composite`'s `bloom` sampler) needs
/// `flip` to keep the image the right way round. A blit that only feeds the
/// *next* offscreen pass in a chain (bright pass, blur) should leave `flip`
/// false - it's never displayed on its own, and flipping mid-chain is what
/// used to leave the bloom texture upside down relative to the scene it's
/// composited against, since both are sampled at the same `v_uv` in the
/// composite shader.
fn blit(
    source: &Texture2D,
    target: Option<&RenderTarget>,
    material: &Material,
    size: Vec2,
    flip: bool,
) {
    let camera = Camera2D {
        zoom: vec2(2.0 / size.x, 2.0 / size.y),
        target: size * 0.5,
        render_target: target.cloned(),
        ..Default::default()
    };
    set_camera(&camera);

    gl_use_material(material);
    draw_texture_ex(
        source,
        0.0,
        0.0,
        WHITE,
        DrawTextureParams {
            dest_size: Some(size),
            flip_y: flip,
            ..Default::default()
        },
    );
    gl_use_default_material();
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// Builds the sky dome and the unit direction of each of its vertices.
///
/// The dome has no depth interaction, so its radius is arbitrary; the shader
/// only ever uses the direction from the camera to the fragment.
fn build_sky_dome() -> (Mesh, Vec<Vec3>) {
    const RINGS: usize = 16;
    const SEGMENTS: usize = 32;

    let mut vertices = Vec::with_capacity((RINGS + 1) * (SEGMENTS + 1));
    let mut directions = Vec::with_capacity(vertices.capacity());
    for ring in 0..=RINGS {
        // Sweep from a little below the horizon to the zenith; the lower half is
        // never visible past the terrain.
        let phi = (ring as f32 / RINGS as f32) * 0.62 * std::f32::consts::PI - 0.15;
        for segment in 0..=SEGMENTS {
            let theta = segment as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            let direction = Vec3::new(phi.cos() * theta.sin(), phi.sin(), phi.cos() * theta.cos());
            directions.push(direction);
            vertices.push(Vertex::new(0.0, 0.0, 0.0, 0.0, 0.0, WHITE));
        }
    }

    let stride = SEGMENTS + 1;
    let mut indices = Vec::with_capacity(RINGS * SEGMENTS * 6);
    for ring in 0..RINGS {
        for segment in 0..SEGMENTS {
            let a = (ring * stride + segment) as u16;
            let b = a + 1;
            let c = a + stride as u16;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    (
        Mesh {
            vertices,
            indices,
            texture: None,
        },
        directions,
    )
}

/// Builds the water surface: a grid that follows the camera, snapped to whole
/// cells so its vertices do not swim as you drive.
///
/// Each vertex carries the ground height beneath it in the unused `normal.w`
/// slot, which the shader uses to fade the water out over shallows and to pick
/// the depth tint. That height is interpolated off a coarser lattice rather than
/// being one `Terrain::height` call per vertex, which would be sixteen thousand
/// noise evaluations per rebuild.
///
/// The plane itself sits at `WATER_LEVEL + WATER_BIAS`, not exactly
/// `WATER_LEVEL`: the shader never discards on dry land (see
/// `water_fragment`'s `alpha`/`foam` - a wet shoreline edge fades rather than
/// cuts), so the water plane draws, alpha-blended, over every shoreline it
/// crosses. A flat plane and the rising terrain surface are then nearly
/// coplanar right along that crossing, and depth precision is worst exactly
/// where a shore is seen from far off and at a shallow angle - both true of
/// this game's own long sightlines. A few centimetres of upward bias settles
/// that fight in the water's favour every time, invisible on the water
/// itself (its own waves move it far more than this) and imperceptible as a
/// "float" at the shoreline.
fn water_grid(
    terrain: &Terrain,
    origin: (i32, i32),
    cell: f32,
    seabed_cache: &mut std::collections::HashMap<(i32, i32), f32>,
) -> Mesh {
    // `Mesh::indices` is `Vec<u16>`: past this, indices silently wrap and the
    // mesh scrambles rather than failing loudly.
    const _: () = assert!((WATER_CELLS + 1) * (WATER_CELLS + 1) <= u16::MAX as usize + 1);

    let origin_x = origin.0 as f32 * cell - WATER_EXTENT * 0.5;
    let origin_z = origin.1 as f32 * cell - WATER_EXTENT * 0.5;
    let stride = WATER_CELLS + 1;

    // The seabed lattice, one sample every SEABED_STRIDE cells.
    let span = SEABED_STRIDE as f32 * cell;
    // Anchored to its own span-aligned grid rather than to `origin_x`:
    // `origin_x` only snaps to whole *cells*, so its offset from a
    // span-aligned point flips by half a lattice cell every time `origin.0`'s
    // parity flips - which is on almost every rebuild, since the water grid
    // re-centres on the camera every `cell` of travel. Sampling relative to
    // that drifting anchor re-tiled the whole seabed field, and the foam
    // facets it drives, on nearly every rebuild - seen as the shoreline and
    // the shallow patches over submerged hills crawling as the camera moved.
    // Anchoring to a fixed grid instead means two overlapping rebuilds always
    // agree on the seabed height at the same world point.
    let lattice_origin_x = (origin_x / span).floor() * span;
    let lattice_origin_z = (origin_z / span).floor() * span;
    // +2 rather than +1: one lattice cell of margin absorbs the offset above,
    // and the far edge still needs a cell to interpolate into.
    let lattice = WATER_CELLS / SEABED_STRIDE + 2;
    let mut seabed = Vec::with_capacity(lattice * lattice);
    let (base_x, base_z) = (
        (lattice_origin_x / span).round() as i32,
        (lattice_origin_z / span).round() as i32,
    );
    for row in 0..lattice {
        for column in 0..lattice {
            let key = (base_x + column as i32, base_z + row as i32);
            let height = *seabed_cache.entry(key).or_insert_with(|| {
                terrain.height(key.0 as f32 * span, key.1 as f32 * span)
            });
            seabed.push(height);
        }
    }

    // Bilinear across the lattice. What took the facets out of the shallows was
    // the finer mesh and the move to interpolating over lattice *squares*: the
    // old grid ran the seabed straight into the vertices and interpolated it
    // linearly across triangles, so the shoreline colours creased along every
    // diagonal as well as every edge. An easing curve on the weights would be
    // smoother still, but not at this stride - the only interior sample sits at
    // t = 0.5, where every symmetric curve agrees with the linear one.
    let sample = |x: f32, z: f32| -> f32 {
        let fx = (x - lattice_origin_x) / span;
        let fz = (z - lattice_origin_z) / span;
        let cx = (fx.floor() as usize).min(lattice - 2);
        let cz = (fz.floor() as usize).min(lattice - 2);
        let (wx, wz) = (fx - cx as f32, fz - cz as f32);

        let top = seabed[cz * lattice + cx] * (1.0 - wx) + seabed[cz * lattice + cx + 1] * wx;
        let bottom =
            seabed[(cz + 1) * lattice + cx] * (1.0 - wx) + seabed[(cz + 1) * lattice + cx + 1] * wx;
        top * (1.0 - wz) + bottom * wz
    };

    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            let x = origin_x + column as f32 * cell;
            let z = origin_z + row as f32 * cell;
            let mut vertex = Vertex::new(x, WATER_LEVEL + WATER_BIAS, z, 0.0, 0.0, WHITE);
            vertex.normal = Vec4::new(0.0, 1.0, 0.0, sample(x, z));
            vertices.push(vertex);
        }
    }

    let mut indices = Vec::with_capacity(WATER_CELLS * WATER_CELLS * 6);
    for row in 0..WATER_CELLS {
        for column in 0..WATER_CELLS {
            let a = (row * stride + column) as u16;
            let b = a + 1;
            let c = a + stride as u16;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    Mesh {
        vertices,
        indices,
        texture: None,
    }
}
