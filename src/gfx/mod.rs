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
use crate::lights::BEAM_SLOTS;
use crate::terrain::Terrain;

mod adapt;
mod daylight;
mod lampgrid;
mod lighting;
mod materials;
mod meshes;
mod passes;
mod pools;
mod retained;
mod rivers;
mod targets;
mod tier;

pub use adapt::exposure_target;
pub use daylight::{
    advance_clock, daylight, parse_time, set_time_override, time_override, Daylight,
};
use lighting::to_color;
pub use lighting::{sun_direction, SkyPalette};
pub(crate) use materials::keep_alpha;
use materials::{
    build_blur_material, build_bright_material, build_composite_material, build_depth_material,
    build_sky_material, build_water_material, build_world_material,
};
use meshes::{build_sky_dome, far_water_sheet, water_grid};
use targets::{blit, build_scene_targets, screen_size};
pub use tier::{set_tier, tier, Tier};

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

/// Cell size of the far water sheet that carries lakes on past the water
/// grid to the fog line, and the most cells it may have a side. Flat and
/// seen from far off, so it only needs to be fine enough for its seabed
/// samples to say where the shallows are.
const FAR_WATER_CELL: f32 = 96.0;
const FAR_WATER_MAX_CELLS: usize = 120;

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

/// The exposure a frame is shown at until told otherwise - see
/// [`Renderer::exposure`]: midday's.
const EXPOSURE: f32 = 1.30;

/// Radius the sky dome is drawn at. Any value works; this one keeps it clear of
/// the near plane without needing a distant far plane.
const SKY_DOME_RADIUS: f32 = 40.0;

pub struct Renderer {
    /// The quality tier the targets were sized and the shaders compiled for.
    tier: Tier,
    /// What linear scene colour is multiplied by before tone mapping - in the
    /// composite pass, or in the scene shaders themselves on a handheld (see
    /// `shaders::display`). Adapts towards each frame's target - see
    /// [`Renderer::adapt_exposure`].
    exposure: f32,
    /// Whether `exposure` has had a target yet: the first is taken at once.
    exposure_settled: bool,
    /// The headlights lighting this frame - see [`Renderer::set_beams`].
    beams: crate::lights::Beams,
    /// Every lamp's light, round the camera - see [`Renderer::place_lamps`].
    lamp_grid: lampgrid::LampGrid,
    world: Option<Material>,
    depth: Option<Material>,
    sky: Option<Material>,
    water: Option<Material>,
    river: Option<Material>,
    /// The rivers' strips - see [`rivers`] - built for one world's seed.
    rivers: Option<rivers::RiverMeshes>,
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
    /// The water grid and the far sheet on the GPU, when the retained water
    /// pipeline can draw them - see [`Renderer::draw_water`].
    water_gpu: [Option<crate::gpu::GpuMesh>; 2],
    water_cell: Option<(u64, i32, i32)>,
    /// Where the water grid is: its centre in `xy`, half its side in `z`.
    water_box: Vec3,
    /// The far water sheet - see [`meshes::far_water_sheet`] - keyed like
    /// `water_cell`, plus its side in cells, which follows the fog.
    water_far: Option<Mesh>,
    water_far_key: Option<(u64, i32, i32, usize)>,
    seabed_far: (u64, std::collections::HashMap<(i32, i32), f32>),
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
    /// The band's start and width, then scenery's fade start and width:
    /// `morph_band` in `shaders::world_vertex_retained`.
    morph_band: Vec4,
    /// Where trees shrink away, start and width: `tree_fade` there.
    tree_fade: Vec2,
    /// Half-width of the square round `morph_centre` the near ring has
    /// resident ground for - see [`Renderer::set_morph`].
    near_cover: f32,
}

impl Renderer {
    pub fn new() -> Self {
        let tier = tier();
        let shadow_map = render_target_ex(
            tier.shadow_resolution(),
            tier.shadow_resolution(),
            RenderTargetParams {
                depth: true,
                ..Default::default()
            },
        );
        shadow_map.texture.set_filter(FilterMode::Linear);

        let (sky_dome, dome_directions) = build_sky_dome();
        let size = screen_size();
        let (scene, bloom, reflection) = build_scene_targets(size, tier);

        Self {
            tier,
            exposure: EXPOSURE,
            exposure_settled: false,
            beams: Default::default(),
            lamp_grid: lampgrid::LampGrid::new(tier.grid_slots()),
            world: build_world_material(),
            depth: build_depth_material(),
            sky: build_sky_material(),
            water: build_water_material(),
            river: rivers::build_river_material(),
            rivers: None,
            shadow_map,
            reflection,
            reflection_ready: false,
            clip_height: NO_CLIP,
            light_matrix: Mat4::IDENTITY,
            shadow_extent: SHADOW_EXTENT,
            sky_dome,
            dome_directions,
            water_mesh: None,
            water_gpu: [None, None],
            water_cell: None,
            water_box: Vec3::ZERO,
            water_far: None,
            water_far_key: None,
            seabed_far: (0, std::collections::HashMap::new()),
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
            morph_band: Vec4::new(1.0e9, 1.0, 1.0e9, 1.0),
            tree_fade: Vec2::new(1.0e9, 1.0),
            near_cover: 0.0,
        }
    }

    /// Sets the headlights that light the frame, before any pass binds them.
    pub fn set_beams(&mut self, beams: crate::lights::Beams) {
        self.beams = beams;
    }

    /// The headlights, flattened for the shader: positions and reaches,
    /// colours and aims, `BEAM_SLOTS` of each.
    fn beam_floats(&self) -> [[f32; 4 * BEAM_SLOTS]; 3] {
        let flat = |v: &[Vec4; BEAM_SLOTS]| {
            let mut out = [0.0; 4 * BEAM_SLOTS];
            for (chunk, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(v) {
                *chunk = v.to_array();
            }
            out
        };
        [
            flat(&self.beams.pos),
            flat(&self.beams.colour),
            flat(&self.beams.aim),
        ]
    }

    /// Moves the exposure the frame is drawn at `dt` seconds towards
    /// `target` (see [`exposure_target`]), as an eye adapts; before any
    /// pass binds it. The first target is taken at once.
    pub fn adapt_exposure(&mut self, target: f32, dt: f32) {
        self.exposure = if self.exposure_settled {
            adapt::adapt(self.exposure, target, dt)
        } else {
            target
        };
        self.exposure_settled = true;
    }

    /// Rebuilds the offscreen targets when the window changes size.
    fn resize_targets(&mut self) {
        let size = screen_size();
        if size == self.target_size {
            return;
        }
        let (scene, bloom, reflection) = build_scene_targets(size, self.tier);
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

        // Bloom is three render passes, and on a handheld's driver every pass
        // switch costs milliseconds of CPU time: it is a faint glow on the
        // brightest highlights there, so it is left out.
        if self.tier.bloom() {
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
        }

        // Composite onto the screen.
        composite.set_uniform(
            "bloom_strength",
            if self.tier.bloom() { 0.55f32 } else { 0.0 },
        );
        composite.set_uniform("speed_blur", speed.clamp(0.0, 1.0).powf(1.5) * 1.2);
        composite.set_uniform("vignette_strength", 0.38f32);
        composite.set_uniform("exposure", self.exposure);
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
        if self.tier.direct_display() {
            return false;
        }
        self.bright.is_some() && self.blur.is_some() && self.composite.is_some()
    }
}
