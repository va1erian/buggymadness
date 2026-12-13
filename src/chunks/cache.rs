//! [`ChunkCache`] construction, spec/morph changes and its internal bookkeeping.

use super::*;

/// The light has moved far enough to rebake the terrain's sun term once it
/// has turned this far - the cosine of 1.5 degrees. Finer would rebake every
/// chunk every few seconds of a running day for a change no one can see;
/// the shadow map and the shading follow the light continuously meanwhile.
pub(super) const RELIGHT_COS: f32 = 0.999_66;

impl ChunkCache {
    pub(crate) fn with_spec(seed: u64, sun: Vec3, spec: ChunkSpec) -> Self {
        Self {
            spec,
            chunks: HashMap::new(),
            seed,
            sun,
            relight_queue: Vec::new(),
            scenery_included: HashMap::new(),
            scenery_scan_cursor: 0,
            morph_to: None,
            morphs: HashMap::new(),
            gpu: None,
            gpu_stale: HashSet::new(),
            centre: Vec3::ZERO,
            streaming: None,
            generation: 0,
            live_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    /// Keeps GPU copies of the chunks from now on (see [`Self::upload`]).
    /// Only for a cache living on the main thread with a window open.
    pub(crate) fn enable_gpu(&mut self) {
        self.gpu.get_or_insert_with(HashMap::new);
    }

    /// Sets the coarser ring this one blends into at its outer edge (see
    /// [`morph_targets`]); a change rebuilds the cache.
    pub(crate) fn set_morph_target(&mut self, far: Option<ChunkSpec>) {
        let same = match (far, self.morph_to) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a.tile_size == b.tile_size
                    && a.cells == b.cells
                    && a.lightmap_step == b.lightmap_step
                    && a.height_bias == b.height_bias
                    && a.height_bias_steepness_scale == b.height_bias_steepness_scale
            }
            _ => false,
        };
        if !same {
            self.morph_to = far;
            self.clear();
        }
    }

    /// Throws every chunk away, along with anything still being built.
    pub(super) fn clear(&mut self) {
        self.chunks.clear();
        self.morphs.clear();
        if let Some(gpu) = &mut self.gpu {
            gpu.clear();
        }
        self.scenery_included.clear();
        self.scenery_scan_cursor = 0;
        self.relight_queue.clear();
        self.gpu_stale.clear();
        if let Some(streaming) = &mut self.streaming {
            streaming.in_flight.clear();
        }
        self.generation += 1;
        self.live_generation
            .store(self.generation, std::sync::atomic::Ordering::Relaxed);
    }

    /// Swaps in a different spec at the same LOD level - a tuning-panel
    /// change to a ring's radius, exclusion boundary or seam bias (see
    /// [`ChunkSpec::lod1_tuned`]/[`ChunkSpec::lod0_tuned`]) - clearing every
    /// cached tile so nothing built under the old spec's radius, exclusion
    /// square or height bias lingers. A no-op, cheap to call every frame,
    /// when nothing that actually needs a full rebuild changed - the same
    /// treatment a seed change gets in [`Self::update`], just triggered by a
    /// slider instead of a new world.
    ///
    /// `scenery_radius` is deliberately excluded from this comparison: a
    /// change there is handled gradually, a few chunks at a time, by
    /// [`Self::update`]'s own re-scan (see [`Self::scenery_scan_cursor`])
    /// rather than forcing every resident chunk's *terrain* to be rebuilt
    /// just because the *scenery* cutoff moved.
    pub(crate) fn set_spec(&mut self, spec: ChunkSpec) {
        if spec.radius == self.spec.radius
            && (spec.tree_radius > 0.0) == (self.spec.tree_radius > 0.0)
            && spec.inner_exclude == self.spec.inner_exclude
            && spec.height_bias == self.spec.height_bias
            && spec.height_bias_steepness_scale == self.spec.height_bias_steepness_scale
        {
            self.spec = spec;
            return;
        }
        self.spec = spec;
        self.clear();
    }

    /// The part of an update every path shares: notice a new seed or sun,
    /// and drop what has gone out of range.
    pub(super) fn settle(&mut self, seed: u64, centre: Vec3, sun: Vec3) {
        let (cx, cz) = world_to_chunk(self.spec.tile_size, centre);
        let radius = self.spec.radius;
        if self.seed != seed {
            self.clear();
            self.seed = seed;
            self.sun = sun;
        } else if self.sun.dot(sun) < RELIGHT_COS {
            // The sun has not moved enough to matter until it is past
            // `RELIGHT_COS`; this keeps a running clock, or a slider being
            // nudged, from queuing a relight every frame. Past that, every cached
            // chunk's baked sun term is stale, but its geometry, albedo and
            // sky term are not - so queue it for a relight rather than
            // dropping it.
            self.sun = sun;
            self.relight_queue = self.chunks.keys().copied().collect();
            self.relight_queue
                .sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
        }

        let spec = self.spec;
        let keep = |&(x, z): &ChunkId| {
            (x - cx).abs() <= radius
                && (z - cz).abs() <= radius
                && !spec.excludes_for_drop(centre, (x, z))
        };
        self.chunks.retain(|id, _| keep(id));
        let chunks = &self.chunks;
        self.morphs.retain(|id, _| chunks.contains_key(id));
        self.gpu_stale.retain(|id| chunks.contains_key(id));
        self.centre = centre;
        if let Some(gpu) = &mut self.gpu {
            gpu.retain(|id, _| chunks.contains_key(id));
        }
        // A chunk that just fell out of range has nothing left to relight or
        // rescan for scenery.
        self.relight_queue.retain(|id| chunks.contains_key(id));
        self.scenery_included
            .retain(|id, _| chunks.contains_key(id));
    }

    /// Tiles in range that are not resident (nor, when streaming, already
    /// being built), nearest first.
    pub(super) fn wanted(&self, centre: Vec3) -> Vec<ChunkId> {
        self.missing(centre, true)
    }

    /// Tiles in range that are not resident, nearest first - leaving out
    /// those already being built when `skip_in_flight` is set.
    pub(super) fn missing(&self, centre: Vec3, skip_in_flight: bool) -> Vec<ChunkId> {
        let (cx, cz) = world_to_chunk(self.spec.tile_size, centre);
        let radius = self.spec.radius;
        let in_flight = self
            .streaming
            .as_ref()
            .filter(|_| skip_in_flight)
            .map(|s| &s.in_flight);
        // Build nearest-first so the ground under the buggy is never missing.
        // Anything the exclusion square already covers (see
        // ChunkSpec::inner_exclude) is skipped outright: a finer level is
        // going to draw over it anyway.
        let mut wanted: Vec<ChunkId> = Vec::new();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let id = (cx + dx, cz + dz);
                if !self.chunks.contains_key(&id)
                    && !self.spec.excludes(centre, id)
                    && !in_flight.is_some_and(|f| f.contains(&id))
                {
                    wanted.push(id);
                }
            }
        }
        wanted.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
        wanted
    }

    /// Installs a freshly built chunk, replacing any older copy.
    pub(super) fn install(
        &mut self,
        id: ChunkId,
        mesh: Mesh,
        morph: Option<Vec<MorphVertex>>,
        scenery: Scatter,
    ) {
        self.chunks.insert(id, mesh);
        match morph {
            Some(morph) => {
                self.morphs.insert(id, morph);
            }
            None => {
                self.morphs.remove(&id);
            }
        }
        if self.gpu.as_ref().is_some_and(|gpu| gpu.contains_key(&id)) {
            self.gpu_stale.insert(id);
        }
        self.scenery_included.insert(id, scenery);
    }

    /// Relights a few chunks towards the current sun, nearest first. A
    /// chunk built since the sun moved already carries it, so only chunks
    /// left over from before are ever in this queue.
    pub(super) fn relight_some(&mut self, terrain: &Terrain) {
        const RELIGHTS_PER_FRAME: usize = 6;
        let pending = self.relight_queue.len().min(RELIGHTS_PER_FRAME);
        let ids: Vec<ChunkId> = self.relight_queue.drain(..pending).collect();
        for id in ids {
            if let Some(mesh) = self.chunks.get_mut(&id) {
                relight_chunk(mesh, terrain, self.spec, id, self.sun);
                if let (Some(far), Some(targets)) = (self.morph_to, self.morphs.get_mut(&id)) {
                    relight_targets(targets, mesh, terrain, far, self.sun);
                }
                if self.gpu.as_ref().is_some_and(|gpu| gpu.contains_key(&id)) {
                    self.gpu_stale.insert(id);
                }
            }
        }
    }

    /// What the resident chunk `id` was built with of the scatter.
    pub(super) fn scattered(&self, id: ChunkId) -> Scatter {
        self.scenery_included.get(&id).copied().unwrap_or_default()
    }

    /// A rotating handful of resident chunks whose baked scenery no longer
    /// matches `scenery_radius` at `centre` - see
    /// [`ChunkSpec::scenery_radius`] and [`Self::scenery_scan_cursor`] for
    /// why this has to be a continuous scan rather than a one-shot check at
    /// build time: a chunk can drift into or back out of scenery_radius
    /// purely from the centre moving, with its own terrain untouched. Only
    /// chunks whose baked answer no longer matches are rebuilt.
    pub(super) fn scenery_mismatches(&mut self, centre: Vec3) -> Vec<ChunkId> {
        const SCENERY_RESCANS_PER_FRAME: usize = 6;
        let mut resident: Vec<ChunkId> = self.chunks.keys().copied().collect();
        if resident.is_empty() {
            return Vec::new();
        }
        resident.sort_unstable();
        let take = SCENERY_RESCANS_PER_FRAME.min(resident.len());
        let mut out = Vec::new();
        for offset in 0..take {
            let id = resident[(self.scenery_scan_cursor + offset) % resident.len()];
            if scatter_here(self.spec, id, centre) != self.scattered(id) {
                out.push(id);
            }
        }
        self.scenery_scan_cursor = (self.scenery_scan_cursor + take) % resident.len();
        out
    }
}
