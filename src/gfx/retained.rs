//! Drawing retained (GPU-resident) geometry lit: the terrain rings and the
//! buggies' rigid parts.

use super::*;

impl Renderer {
    /// Whether retained geometry can be drawn at all on this machine.
    pub fn retained_available(&self) -> bool {
        self.retained.available()
    }

    /// Where the near ring blends into the far one: over the band at the
    /// edge of a square of half-width `half_extent` round `centre` - see
    /// `chunks::geomorph_band`. `scenery` is where the near ring's props
    /// shrink away, as `chunks::scenery_fade` gives it, and `trees` where
    /// both rings' trees do (`chunks::tree_fade`). `covered` is the
    /// half-width of the square the near ring actually has ground drawn for
    /// right now (`ChunkCache::covered_half_extent`): the far ring is cut
    /// away inside it, see [`Renderer::draw_retained_ground`].
    pub fn set_morph(
        &mut self,
        centre: Vec3,
        half_extent: f32,
        covered: f32,
        scenery: (f32, f32),
        trees: (f32, f32),
    ) {
        self.tree_fade = Vec2::new(trees.0, trees.1);
        let band = crate::chunks::geomorph_band(half_extent);
        self.morph_centre = Vec2::new(centre.x, centre.z);
        self.morph_band = Vec4::new(half_extent - band, band, scenery.0, scenery.1);
        self.near_cover = covered;
    }

    /// Draws both terrain rings, far first.
    ///
    /// Only one ring is ever drawn at any point. The far ring's tiles are
    /// 512 m across and only dropped once wholly inside the near ring, so one
    /// straddling its edge reaches hundreds of metres in under the near
    /// ground, where its coarse lattice knows nothing of a road cutting or a
    /// town's levelled pads and stands metres off the true surface. So the
    /// far ring is cut away per pixel wherever the near ring has ground, and
    /// the near ring is cut away past that - or past the end of its morph
    /// band if that is further, since up to there it is not yet the far
    /// ring's shape. Where they meet, the near ring has morphed into exactly
    /// what the far ring draws (see `shaders::world_vertex_retained`), so
    /// the line between them cannot be seen, and it slides with the camera
    /// rather than jumping a tile at a time.
    // The same per-pass lighting inputs `draw_retained_placed` takes, plus
    // the two rings: bundling them for one call would only move the list.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_retained_ground(
        &self,
        camera_position: Vec3,
        specular: f32,
        detail: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
        far: Vec<&crate::gpu::GpuMesh>,
        near: Vec<&crate::gpu::GpuMesh>,
    ) {
        /// How far the rings overlap at the cut, in metres, so that no
        /// pixel on the line itself is dropped by both.
        const OVERLAP: f32 = 0.5;
        let block = |inside: f32, outside: f32| {
            self.world_block(camera_position, specular, detail, sun, palette, fog_range)
                .f4(self.morph_centre.extend(inside).extend(outside))
                .f1(0.0)
        };
        // With no far ring to take over (a handheld's reflection), the near
        // ring is drawn to the end of its tiles.
        let morph_end = self.morph_band.x + self.morph_band.y;
        let near_end = if far.is_empty() {
            0.0
        } else {
            self.near_cover.max(morph_end) + OVERLAP
        };
        let groups = vec![
            (block(self.near_cover, 0.0), far),
            (block(0.0, near_end), near),
        ];
        self.retained
            .draw_world_groups(self.pass, groups, self.world_textures());
    }

    /// Draws retained world-space meshes lit - the trackside furniture and the
    /// towns - with `facade` set for the towns' material codes.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_retained_static(
        &self,
        camera_position: Vec3,
        specular: f32,
        detail: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
        meshes: Vec<&crate::gpu::GpuMesh>,
        facade: bool,
    ) {
        if meshes.is_empty() {
            return;
        }
        let block = self
            .world_block(camera_position, specular, detail, sun, palette, fog_range)
            .f4(Vec4::ZERO)
            .f1(if facade { 1.0 } else { 0.0 });
        self.retained
            .draw_world_groups(self.pass, vec![(block, meshes)], self.world_textures());
    }

    /// Draws retained rigid templates lit, each at its own model matrix -
    /// the buggies' bodies and wheels.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_retained_placed(
        &self,
        camera_position: Vec3,
        specular: f32,
        detail: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
        placed: &[(&crate::gpu::GpuMesh, Mat4)],
    ) {
        if placed.is_empty() {
            return;
        }
        let block = self
            .world_block(camera_position, specular, detail, sun, palette, fog_range)
            .f4(Vec4::ZERO)
            .f1(0.0);
        self.retained.draw_world_placed(
            self.pass,
            block,
            self.world_textures(),
            placed.iter().copied(),
        );
    }

    /// The shadow map and detail textures the retained world shader samples.
    fn world_textures(&self) -> [TextureId; 3] {
        [
            self.shadow_map.texture.raw_miniquad_id(),
            self.detail.ground.raw_miniquad_id(),
            self.detail.rock.raw_miniquad_id(),
        ]
    }

    /// The retained world pipeline's uniforms for this pass - see
    /// [`crate::gpu::WORLD_UNIFORMS`] - all but the last two, `far_cut` and
    /// `facade`, which the caller appends.
    fn world_block(
        &self,
        camera_position: Vec3,
        specular: f32,
        detail: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
    ) -> crate::gpu::Block {
        crate::gpu::Block::default()
            .mat4(self.projection)
            .mat4(Mat4::IDENTITY)
            .mat4(self.light_matrix)
            .f1(2.0 * self.shadow_extent / SHADOW_RESOLUTION as f32 * 2.5)
            .f2(self.morph_centre)
            .f4(self.morph_band)
            .f2(self.tree_fade)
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
            .f1(self.clip_height)
    }
}
