//! [`ChunkCache`]'s per-frame streaming: synchronous and worker-thread updates, priming.

use super::cache::RELIGHT_COS;
use super::*;

impl ChunkCache {
    /// Rebuilds the cache around `centre`, adding any chunk that has come into
    /// range and dropping the ones that have left it, building on this
    /// thread.
    ///
    /// To keep frame times even, at most a couple of chunks are built per call;
    /// the rest arrive over the following frames, hidden by the distance fog.
    /// The game itself uses [`Self::update_streaming`], which builds on
    /// worker threads instead; this is for tools and tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn update(&mut self, terrain: &Terrain, centre: Vec3, sun: Vec3) {
        const BUILDS_PER_FRAME: usize = 2;
        self.settle(terrain.seed, centre, sun);
        for id in self.wanted(centre).into_iter().take(BUILDS_PER_FRAME) {
            let (mesh, morph, scenery) =
                build_full(terrain, self.spec, self.morph_to, id, sun, centre);
            self.install(id, mesh, morph, scenery);
        }
        self.relight_some(terrain);
        for id in self.scenery_mismatches(centre) {
            let (mesh, morph, scenery) =
                build_full(terrain, self.spec, self.morph_to, id, sun, centre);
            self.install(id, mesh, morph, scenery);
        }
    }

    /// [`Self::update`], with the building done on the shared worker pool
    /// (see [`pool`]) so a frame never waits for a chunk: finished chunks
    /// are collected, and the nearest missing ones handed out, only a few in
    /// flight at a time so the queue never runs far behind a moving centre.
    /// Building on the main thread a couple of chunks a frame cost 20-80 ms
    /// whenever new ground came into range, and that was the hitch.
    pub fn update_streaming(&mut self, terrain: &Arc<Terrain>, centre: Vec3, sun: Vec3) {
        let in_flight_cap = worker_count() + 2;
        self.settle(terrain.seed, centre, sun);
        let streaming = self.streaming.get_or_insert_with(|| {
            let (sender, receiver) = channel();
            Streaming {
                sender,
                receiver,
                in_flight: HashSet::new(),
            }
        });

        let mut arrived = Vec::new();
        while let Ok(built) = streaming.receiver.try_recv() {
            // A result from a cleared generation says nothing about the
            // job now in flight for the same tile, if there is one.
            if built.generation == self.generation {
                streaming.in_flight.remove(&built.id);
            }
            arrived.push(built);
        }
        let (cx, cz) = world_to_chunk(self.spec.tile_size, centre);
        for built in arrived {
            let (x, z) = built.id;
            let in_range = (x - cx).abs() <= self.spec.radius
                && (z - cz).abs() <= self.spec.radius
                && !self.spec.excludes_for_drop(centre, built.id);
            if built.generation != self.generation || !in_range {
                continue;
            }
            let stale_sun = self.sun.dot(built.sun) < 0.9999;
            self.install(built.id, built.mesh, built.morph, built.scenery);
            if stale_sun {
                self.relight_queue.push(built.id);
            }
        }

        let mut jobs: Vec<ChunkId> = self.wanted(centre);
        let in_flight = self.streaming.as_ref().map_or(0, |s| s.in_flight.len());
        // Only rescan scenery when there is room to act on it: the scan
        // moves on whether or not a mismatch it finds is rebuilt.
        if in_flight + jobs.len() < in_flight_cap {
            jobs.extend(self.scenery_mismatches(centre));
        }
        for id in jobs {
            let streaming = self.streaming.as_mut().expect("set above");
            if streaming.in_flight.len() >= in_flight_cap {
                break;
            }
            if !streaming.in_flight.insert(id) {
                continue;
            }
            let (terrain, spec, morph_to, generation) = (
                Arc::clone(terrain),
                self.spec,
                self.morph_to,
                self.generation,
            );
            let live = Arc::clone(&self.live_generation);
            let sender = streaming.sender.clone();
            let job: Job = Box::new(move || {
                // The cache was cleared while this job waited: skip it.
                if live.load(std::sync::atomic::Ordering::Relaxed) != generation {
                    return;
                }
                // A chunk that panics while building comes back empty rather
                // than taking its worker down and leaving the tile in flight
                // forever.
                let (mesh, morph, scenery) =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        build_full(&terrain, spec, morph_to, id, sun, centre)
                    }))
                    .unwrap_or_else(|_| {
                        let empty = Mesh {
                            vertices: Vec::new(),
                            indices: Vec::new(),
                            texture: None,
                        };
                        (empty, None, Scatter::Nothing)
                    });
                let _ = sender.send(Built {
                    generation,
                    id,
                    mesh,
                    morph,
                    scenery,
                    sun,
                });
            });
            if let Ok(pool) = pool().lock() {
                let _ = pool.send(job);
            }
        }

        self.relight_some(terrain);
    }

    /// Forces every in-range chunk to exist right now. Used when a course is
    /// loaded, so the first frame is not a half-built world. The chunks are
    /// built in parallel across the machine's cores.
    pub fn prime(&mut self, terrain: &Terrain, centre: Vec3, sun: Vec3) {
        self.prime_with(terrain, centre, sun, &|_| {});
    }

    /// [`Self::prime`], calling `progress` with the fraction done as chunks
    /// finish.
    pub fn prime_with(
        &mut self,
        terrain: &Terrain,
        centre: Vec3,
        sun: Vec3,
        progress: &(dyn Fn(f32) + Sync),
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // Under a sun that has moved - another time of day picked for the
        // same world - everything is built again, not relit: priming builds
        // it all at once anyway, and a relight only redoes the sun's term,
        // which leaves the kerbs' stripes and the picture's brightness wrong
        // until streaming has replaced each tile.
        if self.seed == terrain.seed && self.sun.dot(sun) < RELIGHT_COS {
            self.clear();
            self.sun = sun;
        }
        self.settle(terrain.seed, centre, sun);
        // Start the streaming threads now, behind the loading screen: started
        // with the first chunk to stream, eight threads attaching to the
        // graphics driver held up that frame's present for 70 ms here.
        let _ = pool();
        // Everything missing - including tiles a worker is still building,
        // which may not land in time - and every resident chunk whose
        // scenery no longer matches where the centre now is.
        let mut wanted = self.missing(centre, false);
        let spec = self.spec;
        wanted.extend(
            self.chunks
                .keys()
                .filter(|&&id| scatter_here(spec, id, centre) != self.scattered(id))
                .copied(),
        );
        let total = wanted.len().max(1);
        let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let (spec, morph_to) = (self.spec, self.morph_to);
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 16);
        type Piece = (ChunkId, Mesh, Option<Vec<MorphVertex>>, Scatter);
        let built: Vec<Piece> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|_| {
                    scope.spawn(|| {
                        let mut out = Vec::new();
                        loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            let Some(&id) = wanted.get(i) else { break };
                            let (mesh, morph, scenery) =
                                build_full(terrain, spec, morph_to, id, sun, centre);
                            out.push((id, mesh, morph, scenery));
                            let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
                            progress(finished as f32 / total as f32);
                        }
                        out
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().expect("chunk builder panicked"))
                .collect()
        });
        for (id, mesh, morph, scenery) in built {
            self.install(id, mesh, morph, scenery);
        }
        while !self.relight_queue.is_empty() {
            self.relight_some(terrain);
        }
    }
}
