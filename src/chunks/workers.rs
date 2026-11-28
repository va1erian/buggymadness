//! The shared chunk-building thread pool and the work one worker does per chunk.

use super::*;

pub(super) type Job = Box<dyn FnOnce() + Send>;

/// The shared pool of chunk-building threads - see [`worker_count`].
pub(super) fn pool() -> &'static Mutex<Sender<Job>> {
    static POOL: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    POOL.get_or_init(|| {
        let (sender, receiver) = channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        for index in 0..worker_count() {
            let receiver = Arc::clone(&receiver);
            std::thread::Builder::new()
                .name(format!("chunk-builder-{index}"))
                .spawn(move || loop {
                    let job = match receiver.lock() {
                        Ok(guard) => guard.recv(),
                        Err(_) => return,
                    };
                    match job {
                        Ok(job) => job(),
                        Err(_) => return,
                    }
                })
                .expect("could not start a chunk builder thread");
        }
        Mutex::new(sender)
    })
}

/// Threads to build chunks on while driving: all but two cores - left for
/// the main thread and the driver - between two and eight.
pub(crate) fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .saturating_sub(2)
        .clamp(2, 8)
}

/// Builds one chunk and, if the cache morphs towards a coarser ring, its
/// geomorph deltas - everything a worker thread does for a chunk.
pub(super) fn build_full(
    terrain: &Terrain,
    spec: ChunkSpec,
    morph_to: Option<ChunkSpec>,
    id: ChunkId,
    sun: Vec3,
    centre: Vec3,
) -> (Mesh, Option<Vec<f32>>, bool) {
    let (mesh, ground) = build_chunk_counted(terrain, spec, id, sun, centre);
    let morph = morph_to.map(|far| morph_deltas(terrain, far, &mesh, ground));
    (mesh, morph, scenery_here(spec, id, centre))
}
