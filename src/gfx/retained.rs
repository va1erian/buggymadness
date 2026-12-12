//! Drawing retained (GPU-resident) geometry lit: the terrain rings and the
//! buggies' rigid parts.

use super::*;

impl Renderer {
    /// Whether retained geometry can be drawn at all on this machine.
    pub fn retained_available(&self) -> bool {
        self.retained.available()
    }

    /// Whether this pass draws the world whole - not clipped at the
    /// waterline, as the reflection pass is.
    fn whole_pass(&self) -> bool {
        self.clip_height <= NO_CLIP
    }

    /// Whether the water is drawn retained too.
    pub fn water_retained(&self) -> bool {
        self.retained.water_available()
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

    /// Half-width of the square round the streaming centre the near ring is
    /// drawn in when the far ring takes over outside it: as far as the near
    /// ring has ground, or to the end of its morph band if that is further,
    /// since up to there it is not yet the far ring's shape. A little past
    /// that, so that no pixel on the line itself is dropped by both rings.
    pub fn near_cut(&self) -> f32 {
        /// How far the rings overlap at the cut, in metres.
        const OVERLAP: f32 = 0.5;
        let morph_end = self.morph_band.x + self.morph_band.y;
        self.near_cover.max(morph_end) + OVERLAP
    }

    /// Draws both terrain rings.
    ///
    /// Only one ring is ever drawn at any point. The far ring's tiles are
    /// 512 m across and only dropped once wholly inside the near ring, so one
    /// straddling its edge reaches hundreds of metres in under the near
    /// ground, where its coarse lattice knows nothing of a road cutting or a
    /// town's levelled pads and stands metres off the true surface. So the
    /// far ring is cut away per pixel wherever the near ring has ground, and
    /// the near ring is cut away past [`Self::near_cut`]. Where they meet,
    /// the near ring has morphed into exactly what the far ring draws (see
    /// `shaders::world_vertex_retained`), so the line between them cannot be
    /// seen, and it slides with the camera rather than jumping a tile at a
    /// time.
    ///
    /// `near` is the near ring's tiles wholly inside that cut and `near_edge`
    /// the ones it runs through (`ChunkCache::gpu_visible_split`): in the
    /// main pass the first go through the pipeline that cannot discard, and
    /// so can hide what is behind them before it is shaded.
    // The same per-pass lighting inputs `draw_retained_placed` takes, plus
    // the rings: bundling them for one call would only move the list.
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
        near_edge: Vec<&crate::gpu::GpuMesh>,
    ) {
        let block = |inside: f32, outside: f32| {
            self.world_block(camera_position, specular, detail, sun, palette, fog_range)
                .f4(self.morph_centre.extend(inside).extend(outside))
                .f1(0.0)
        };
        // With no far ring to take over (a handheld's reflection), the near
        // ring is drawn to the end of its tiles.
        let near_end = if far.is_empty() { 0.0 } else { self.near_cut() };
        let textures = self.world_textures();
        if !self.whole_pass() {
            let near = near.into_iter().chain(near_edge).collect();
            let groups = vec![
                (block(self.near_cover, 0.0), far),
                (block(0.0, near_end), near),
            ];
            self.retained
                .draw_world_groups(self.pass, groups, textures, false);
            return;
        }
        // The near ring first, through the pipeline that can hide what is
        // behind it: most of the far ring, which then costs next to nothing.
        self.retained
            .draw_world_groups(self.pass, vec![(block(0.0, 0.0), near)], textures, true);
        let cut = vec![
            (block(0.0, near_end), near_edge),
            (block(self.near_cover, 0.0), far),
        ];
        self.retained.draw_world_behind(self.pass, cut, textures);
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
        self.retained.draw_world_groups(
            self.pass,
            vec![(block, meshes)],
            self.world_textures(),
            self.whole_pass(),
        );
    }

    /// Draws a mesh that was built this frame, lit: uploaded at its own size
    /// and drawn retained when that is possible, and through macroquad's
    /// batch - with whatever material the caller has bound - when it is not.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_lit_mesh(
        &self,
        mesh: &Mesh,
        camera_position: Vec3,
        specular: f32,
        detail: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
        facade: bool,
    ) {
        if !self.retained_available() {
            draw_mesh(mesh);
        } else if let Some(gpu) = crate::gpu::GpuMesh::upload(mesh, None) {
            let meshes = vec![&gpu];
            self.draw_retained_static(
                camera_position,
                specular,
                detail,
                sun,
                palette,
                fog_range,
                meshes,
                facade,
            );
        }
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
            self.whole_pass(),
        );
    }

    /// A water sheet on the GPU, if the retained water pipeline is there to
    /// draw it.
    pub(super) fn upload_water(&self, mesh: Option<&Mesh>) -> Option<crate::gpu::GpuMesh> {
        if !self.retained.water_available() {
            return None;
        }
        crate::gpu::GpuMesh::upload(mesh?, None)
    }

    /// The retained water pipeline's uniforms - see
    /// `gpu::water::WATER_UNIFORMS` - all but the last, `far_sheet`, which
    /// the caller appends.
    pub(super) fn water_block(
        &self,
        camera: &Camera3D,
        time: f32,
        sun: Vec3,
        palette: &SkyPalette,
        fog_range: Vec2,
    ) -> crate::gpu::Block {
        crate::gpu::Block::default()
            .mat4(self.projection)
            .mat4(Mat4::IDENTITY)
            .f1(time)
            .f3(sun)
            .f3(palette.sun_color)
            .f3(palette.zenith)
            .f4(palette.haze.extend(1.0))
            .f2(fog_range)
            .f3(camera.position)
            .f3(SHALLOW_WATER)
            .f3(DEEP_WATER)
            .f1(if self.reflection_ready { 1.0 } else { 0.0 })
            .f1(REFLECTION_REACH)
            .f1(self.exposure)
            .f1(palette.unlit())
            // The mirrored camera reuses the main camera's projection, so
            // this is the matrix the reflection buffer was drawn with as well.
            .mat4(camera.matrix())
            .f3(self.water_box)
    }

    /// The shadow map, the detail textures and light grid the retained world
    /// shader samples.
    fn world_textures(&self) -> [TextureId; 5] {
        [
            self.shadow_map.texture.raw_miniquad_id(),
            self.detail.ground.raw_miniquad_id(),
            self.detail.rock.raw_miniquad_id(),
            self.detail.cave.raw_miniquad_id(),
            self.lamp_grid.texture.raw_miniquad_id(),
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
        let [beam_pos, beam_colour, beam_aim] = self.beam_floats();
        crate::gpu::Block::default()
            .mat4(self.projection)
            .mat4(Mat4::IDENTITY)
            .mat4(self.light_matrix)
            .f1(2.0 * self.shadow_extent / self.tier.shadow_resolution() as f32 * 2.5)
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
            .f2(Vec2::splat(1.0 / self.tier.shadow_resolution() as f32))
            .f1(specular)
            .f1(detail)
            .f1(self.clip_height)
            .f1(self.exposure)
            .f1(palette.lamps_on)
            .floats(&beam_pos)
            .floats(&beam_colour)
            .floats(&beam_aim)
            .f1(self.beams.count as f32)
            .f2(self.lamp_grid.origin)
    }
}
