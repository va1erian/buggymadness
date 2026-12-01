//! [`ChunkCache`]'s GPU upload and its mesh, culling and height-sampling queries.

use super::*;

impl ChunkCache {
    /// Uploads chunks that have no GPU copy yet, and replaces copies that
    /// have gone stale, nearest first. Main thread only; a no-op until
    /// [`Self::enable_gpu`].
    ///
    /// Only a few go up per call while driving: streamed chunks arrive at the
    /// ring's far edge, where a frame's delay goes unseen, a stale copy keeps
    /// drawing until it is replaced, and a burst of uploads in one frame was
    /// itself a 4 ms stall. A large backlog of missing chunks - a world just
    /// loaded, or a restart that moved the start - goes up at once, since
    /// each one missing is a hole.
    pub(crate) fn upload(&mut self) {
        const MISSING_PER_FRAME: usize = 6;
        const STALE_PER_FRAME: usize = 4;
        const BULK: usize = 24;
        let Some(gpu) = &mut self.gpu else { return };
        let (cx, cz) = world_to_chunk(self.spec.tile_size, self.centre);
        let near_first = |ids: &mut Vec<ChunkId>| {
            ids.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
        };
        let mut missing: Vec<ChunkId> = self
            .chunks
            .keys()
            .filter(|id| !gpu.contains_key(id))
            .copied()
            .collect();
        near_first(&mut missing);
        if missing.len() <= BULK {
            missing.truncate(MISSING_PER_FRAME);
        }
        let mut stale: Vec<ChunkId> = self.gpu_stale.iter().copied().collect();
        near_first(&mut stale);
        stale.truncate(STALE_PER_FRAME);
        for id in missing.into_iter().chain(stale) {
            self.gpu_stale.remove(&id);
            let mesh = &self.chunks[&id];
            // An empty mesh has nothing to draw, but is done all the same.
            let uploaded = GpuMesh::upload(mesh, self.morphs.get(&id).map(|m| m.as_slice()));
            gpu.insert(id, uploaded);
        }
    }

    /// The GPU copies of the chunks [`Self::meshes_visible`] would return.
    pub(crate) fn gpu_visible(&self, eye: Vec3, view: View) -> Vec<&GpuMesh> {
        let Some(gpu) = &self.gpu else {
            return Vec::new();
        };
        self.visible_ids(eye, view)
            .filter_map(|id| gpu.get(&id).and_then(|m| m.as_ref()))
            .collect()
    }

    /// [`Self::gpu_visible`] in two parts: the chunks wholly inside the
    /// square of half-width `inside` round the last streaming centre, and
    /// the rest - the ones a cut at that distance runs through, or leaves
    /// out (`Renderer::draw_retained_ground`).
    pub(crate) fn gpu_visible_split(
        &self,
        eye: Vec3,
        view: View,
        inside: f32,
    ) -> (Vec<&GpuMesh>, Vec<&GpuMesh>) {
        let Some(gpu) = &self.gpu else {
            return (Vec::new(), Vec::new());
        };
        let (mut within, mut rest) = (Vec::new(), Vec::new());
        for id in self.visible_ids(eye, view) {
            if let Some(mesh) = gpu.get(&id).and_then(|m| m.as_ref()) {
                if self.spec.excludes_within(self.centre, id, inside) {
                    within.push(mesh);
                } else {
                    rest.push(mesh);
                }
            }
        }
        (within, rest)
    }

    /// The GPU copies of the chunks that can cast a shadow into the shadow map:
    /// those overlapping the square of half-width `extent` round `focus`, or
    /// lying within `reach` metres of it towards the sun (`toward_sun`, a
    /// horizontal direction), since a shadow falls away from the sun and so
    /// comes from that side only. Every other tile is wasted work in a pass
    /// that costs a handheld dear.
    pub(crate) fn gpu_shadow(
        &self,
        focus: Vec3,
        extent: f32,
        toward_sun: Vec2,
        reach: f32,
    ) -> Vec<&GpuMesh> {
        let Some(gpu) = &self.gpu else {
            return Vec::new();
        };
        let tile = self.spec.tile_size;
        let sweep = toward_sun.normalize_or_zero() * reach;
        gpu.iter()
            .filter(|((x, z), _)| {
                let centre = Vec2::new((*x as f32 + 0.5) * tile, (*z as f32 + 0.5) * tile);
                casts_into(
                    centre - Vec2::new(focus.x, focus.z),
                    tile * 0.5,
                    extent,
                    sweep,
                )
            })
            .filter_map(|(_, mesh)| mesh.as_ref())
            .collect()
    }

    /// Half the side of this ring's square of tiles - where the geomorph
    /// band (see [`geomorph_band`]) has reached the far ring's surface.
    pub(crate) fn half_extent(&self) -> f32 {
        self.spec.radius as f32 * self.spec.tile_size
    }

    /// Where this ring's scenery shrinks away - see [`scenery_fade`].
    pub(crate) fn scenery_fade(&self) -> (f32, f32) {
        scenery_fade(self.spec, self.half_extent())
    }

    /// Where trees shrink away on this ring and the far one, whose tiles are
    /// `far_tile_size` across - see [`tree_fade`].
    pub(crate) fn tree_fade(&self, far_tile_size: f32) -> (f32, f32) {
        tree_fade(self.spec.tree_radius, far_tile_size)
    }

    /// Half-width of the largest square round the last streaming centre
    /// that this ring has ground drawn for without a gap: as far as the
    /// nearest tile in range that is missing (from the GPU, when it keeps
    /// GPU copies, and with something to draw), or the edge of the range.
    /// `0` when the tile under the centre is not there. The far ring is cut
    /// away inside this square, so it must never claim ground that is not
    /// actually drawn - a hole would show the sky.
    ///
    /// Measured to the missing tile itself rather than in whole rings of
    /// tiles: as the centre crosses into a new tile a whole row comes into
    /// range at once, a ring's width away, and the cover should not fall
    /// back by that ring for the few frames the row takes to arrive.
    pub(crate) fn covered_half_extent(&self) -> f32 {
        let size = self.spec.tile_size;
        let (cx, cz) = world_to_chunk(size, self.centre);
        let radius = self.spec.radius;
        let resident = |id: &ChunkId| match &self.gpu {
            Some(gpu) => gpu.get(id).is_some_and(Option::is_some),
            None => self.chunks.contains_key(id),
        };
        let (x, z) = (self.centre.x, self.centre.z);
        // How far the centre is from a tile, along the axis it is furthest.
        let to_tile = |(tx, tz): ChunkId| {
            let apart = |at: f32, tile: i32| {
                let low = tile as f32 * size;
                (low - at).max(at - (low + size)).max(0.0)
            };
            apart(x, tx).max(apart(z, tz))
        };
        let mut cover = (x - (cx - radius) as f32 * size)
            .min((cx + radius + 1) as f32 * size - x)
            .min(z - (cz - radius) as f32 * size)
            .min((cz + radius + 1) as f32 * size - z);
        for tz in cz - radius..=cz + radius {
            for tx in cx - radius..=cx + radius {
                if !resident(&(tx, tz)) {
                    cover = cover.min(to_tile((tx, tz)));
                }
            }
        }
        cover.max(0.0)
    }

    pub fn meshes(&self) -> impl Iterator<Item = &Mesh> {
        self.chunks.values()
    }

    /// The chunks that could plausibly be on screen from `eye` looking
    /// towards `forward` (horizontal, need not be normalised) - a coarse,
    /// horizontal-only cull: no pitch, no true frustum planes, just "is this
    /// tile's footprint within a generous cone in front of the camera."
    ///
    /// Cheap because it is a handful of scalar ops per resident tile, not
    /// per vertex, and it matters once a cache's own radius gets large
    /// enough that most of what it keeps loaded, at any one heading, sits
    /// behind the camera rather than in front of it - true of the far ring
    /// at its doubled `far_view_radius` default (625 tiles resident, a
    /// handful actually on screen at once), and, since `near_view_radius`
    /// became tunable, of the near ring too at the top of its own range:
    /// unlike the far ring's coarse, scenery-free tiles, a near-ring tile
    /// carries full tessellation and scenery, so drawing its whole resident
    /// area unconditionally at a widened radius measured as a real
    /// double-digit-millisecond hit - both draw calls reach for this now.
    /// [`Self::meshes`] is still what everything else (including tests, and
    /// the reflection pass, which looks a different direction this cull was
    /// not built to reason about) uses.
    pub fn meshes_visible(&self, eye: Vec3, view: View) -> impl Iterator<Item = &Mesh> {
        self.visible_ids(eye, view)
            .filter_map(move |id| self.chunks.get(&id))
    }

    pub(super) fn visible_ids(&self, eye: Vec3, view: View) -> impl Iterator<Item = ChunkId> + '_ {
        let forward = view.forward.normalize_or(Vec2::X);
        let tile_size = self.spec.tile_size;
        // Half the tile's diagonal: the radius of a circle guaranteed to
        // contain the whole tile, so the angular test below only ever
        // under-culls (draws a tile it did not need to), never over-culls.
        let bounding_radius = tile_size * std::f32::consts::SQRT_2 * 0.5;
        self.chunks.keys().copied().filter(move |&(tx, tz)| {
            let centre = Vec2::new((tx as f32 + 0.5) * tile_size, (tz as f32 + 0.5) * tile_size);
            let to_tile = centre - Vec2::new(eye.x, eye.z);
            let dist = to_tile.length();
            // The camera is inside (or right next to) this tile's own
            // footprint - direction is meaningless at that range, and it
            // is almost certainly on screen anyway.
            if dist <= bounding_radius {
                return true;
            }
            // Wholly past where the fog has swallowed everything, or past the
            // pass's own reach: nothing of the tile can show.
            if to_tile.dot(forward) - bounding_radius > view.fog_depth
                || dist - bounding_radius > view.max_distance
            {
                return false;
            }
            let half_angle = view.half_angle + (bounding_radius / dist).atan();
            to_tile.normalize_or(forward).dot(forward) >= half_angle.cos()
        })
    }

    /// The chunks within `radius` metres of `centre`, for the shadow pass.
    ///
    /// The shadow volume only covers the ground near the buggy, so feeding it
    /// the whole visible world would double the frame's geometry for nothing.
    pub fn meshes_near(&self, centre: Vec3, radius: f32) -> impl Iterator<Item = &Mesh> {
        let (cx, cz) = world_to_chunk(self.spec.tile_size, centre);
        // Chunk coordinates are corners, so allow one extra ring for overlap.
        let reach = (radius / self.spec.tile_size).ceil() as i32 + 1;
        self.chunks
            .iter()
            .filter(move |((x, z), _)| (x - cx).abs() <= reach && (z - cz).abs() <= reach)
            .map(|(_, mesh)| mesh)
    }

    /// Bilinearly samples this cache's own baked terrain height at an
    /// arbitrary world `(x, z)`, reading straight out of whichever cached
    /// tile's vertex grid covers that point - `None` if that tile is not
    /// currently resident (streamed out, or not streamed in yet).
    ///
    /// This reads the vertex data exactly as built - already carrying
    /// whatever `height_bias`/`height_bias_steepness_scale` it was built
    /// with - rather than recomputing an idealised height from `Terrain`
    /// directly, which is the whole point: [`geomorph_seam`] uses this to
    /// blend a neighbouring level's edge towards what this cache is
    /// *actually drawing* at that point, not towards a value that could
    /// drift from it.
    #[cfg(test)]
    pub(crate) fn sample_height(&self, x: f32, z: f32) -> Option<f32> {
        let tile_size = self.spec.tile_size;
        let cells = self.spec.cells;
        let tx = (x / tile_size).floor() as i32;
        let tz = (z / tile_size).floor() as i32;
        let mesh = self.chunks.get(&(tx, tz))?;
        let stride = cells + 1;

        let cell = tile_size / cells as f32;
        let local_x = (x - tx as f32 * tile_size) / cell;
        let local_z = (z - tz as f32 * tile_size) / cell;
        let col = (local_x.floor() as i32).clamp(0, cells as i32 - 1) as usize;
        let row = (local_z.floor() as i32).clamp(0, cells as i32 - 1) as usize;
        let fx = (local_x - col as f32).clamp(0.0, 1.0);
        let fz = (local_z - row as f32).clamp(0.0, 1.0);

        let at = |row: usize, col: usize| mesh.vertices[row * stride + col].position.y;
        let h00 = at(row, col);
        let h10 = at(row, col + 1);
        let h01 = at(row + 1, col);
        let h11 = at(row + 1, col + 1);
        Some(
            h00 * (1.0 - fx) * (1.0 - fz)
                + h10 * fx * (1.0 - fz)
                + h01 * (1.0 - fx) * fz
                + h11 * fx * fz,
        )
    }
}

/// What a pass can see, for dropping whole tiles it could not show.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View {
    /// The horizontal direction the camera looks.
    pub forward: Vec2,
    /// Half-angle of the cone in front of it, before a tile's own width is
    /// added.
    pub half_angle: f32,
    /// Tiles wholly deeper than this along `forward` are fogged out.
    pub fog_depth: f32,
    /// Tiles wholly farther than this from the eye are not drawn.
    pub max_distance: f32,
}

/// Slack, in radians, beyond the camera's own horizontal half-field of view:
/// for the pitch of the view, which the horizontal test ignores.
const VIEW_MARGIN: f32 = 8.0 * std::f32::consts::PI / 180.0;

/// Slack, in metres, past the fog's end, for the height of the ground the
/// depth test ignores.
const FOG_MARGIN: f32 = 300.0;

impl View {
    /// The view of `camera`, whose window is `aspect` wide for its height, with
    /// the fog ending `fog_end` metres out.
    pub fn of(camera: &macroquad::camera::Camera3D, aspect: f32, fog_end: f32) -> View {
        let forward = camera.target - camera.position;
        let half = ((camera.fovy * 0.5).tan() * aspect).atan() + VIEW_MARGIN;
        View {
            forward: Vec2::new(forward.x, forward.z),
            half_angle: half.min(FAR_RING_CULL_HALF_ANGLE),
            fog_depth: fog_end + FOG_MARGIN,
            max_distance: f32::INFINITY,
        }
    }

    /// The same view, but only as far as `distance` metres from the eye.
    pub fn within(mut self, distance: f32) -> View {
        self.max_distance = distance;
        self
    }
}

/// Whether a square tile of half-width `half`, `offset` from the shadow focus,
/// overlaps the square of half-width `extent` round the focus swept `sweep`
/// metres towards the sun.
fn casts_into(offset: Vec2, half: f32, extent: f32, sweep: Vec2) -> bool {
    // The nearest point of the swept path, in the max-norm: sampled finely
    // enough (a step well under a tile) that no tile slips between samples.
    let steps = ((sweep.length() / (half + extent).max(1.0)).ceil() as usize).max(1) * 4;
    (0..=steps).any(|i| {
        let at = sweep * (i as f32 / steps as f32);
        let d = (offset - at).abs();
        d.x.max(d.y) <= extent + half
    })
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use macroquad::camera::Camera3D;

    fn camera() -> Camera3D {
        Camera3D {
            position: Vec3::ZERO,
            target: Vec3::new(0.0, 0.0, -10.0),
            fovy: 0.95,
            ..Default::default()
        }
    }

    #[test]
    fn the_cone_follows_the_cameras_own_field_of_view() {
        let wide = View::of(&camera(), 2.2, 4000.0).half_angle;
        let narrow = View::of(&camera(), 1.0, 4000.0).half_angle;
        assert!(narrow < wide);
        // 16:9 at this FOV is about 42.5 degrees to the screen edge, plus the margin.
        let hd = View::of(&camera(), 16.0 / 9.0, 4000.0)
            .half_angle
            .to_degrees();
        assert!((49.0..52.0).contains(&hd), "{hd}");
    }

    #[test]
    fn the_cone_never_exceeds_the_old_fixed_one() {
        let v = View::of(&camera(), 10.0, 4000.0);
        assert!(v.half_angle <= FAR_RING_CULL_HALF_ANGLE);
    }

    #[test]
    fn only_tiles_that_can_shadow_the_volume_are_chosen() {
        let (half, extent, reach) = (32.0, 45.0, 120.0);
        let sun = Vec2::new(1.0, 0.0) * reach;
        // Under the focus, and next to the volume.
        assert!(casts_into(Vec2::ZERO, half, extent, sun));
        assert!(casts_into(Vec2::new(60.0, 0.0), half, extent, sun));
        // Sunward, within reach: a shadow from there can fall on the volume.
        assert!(casts_into(Vec2::new(150.0, 0.0), half, extent, sun));
        // Sunward past reach, or on the far side, or off to one side: it cannot.
        assert!(!casts_into(Vec2::new(300.0, 0.0), half, extent, sun));
        assert!(!casts_into(Vec2::new(-200.0, 0.0), half, extent, sun));
        assert!(!casts_into(Vec2::new(0.0, 200.0), half, extent, sun));
        // No sweep: just the square.
        assert!(!casts_into(Vec2::new(150.0, 0.0), half, extent, Vec2::ZERO));
    }

    #[test]
    fn within_caps_the_distance_only() {
        let v = View::of(&camera(), 1.8, 4000.0);
        assert!(v.max_distance.is_infinite());
        let w = v.within(200.0);
        assert_eq!(w.max_distance, 200.0);
        assert_eq!(w.fog_depth, v.fog_depth);
    }
}
