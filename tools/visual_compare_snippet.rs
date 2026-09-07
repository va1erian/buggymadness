// Injected by scripts/visual-compare.sh - not part of the normal build.
//
// A version-agnostic screenshot harness: it exists so the same fixed set of
// world-space viewpoints can be captured from two different git refs (an
// old one and a new one) and compared directly, image for image, to answer
// "did rendering actually change here" without relying on memory or on
// whatever ad hoc waypoints happened to be in --render-bench at the time.
//
// Deliberately built from only the handful of Game/Vehicle/Terrain APIs
// that have been stable since long before any of this was written -
// Game::new, start_race, the vehicle/camera/chunks/terrain fields, and
// ChaseCamera::snap - specifically so this same snippet can be inserted
// into an old ref's main.rs (which has none of --render-bench's newer
// scaffolding: no ChunkSpec, no free camera, no biome tour) and still
// compile and run unmodified. If a future refactor renames or removes any
// of those, update this snippet - it is meant to be re-injected fresh each
// run by the script, not maintained as a permanent part of main.rs.

/// Fixed world-space viewpoints. Position, then the direction to face (as a
/// dx/dz pair, need not be normalised), then eye height above the ground.
/// The exact same list is used for every ref this script is pointed at, so
/// two runs' output pairs up file-for-file - keep it that way rather than
/// tuning it per comparison.
const VISUAL_COMPARE_POINTS: &[(&str, f32, f32, f32, f32, f32)] = &[
    ("flat_open", 300.0, 300.0, 1.0, 0.3, 2.2),
    ("gentle_slope", 150.0, -200.0, -1.0, 0.5, 2.2),
    ("steep_slope", -250.0, 180.0, 1.0, -1.0, 2.2),
    ("aerial_wide", 0.0, 0.0, 0.2, 1.0, 60.0),
    ("shoreline", 60.0, -40.0, 1.0, 0.2, 2.2),
    ("course_start", 0.0, 0.0, 0.0, 1.0, 2.2),
];

/// Frames flown through before capturing, so chunk streaming and the
/// dynamic shadow map have settled - see --render-bench's own SETTLE_FRAMES
/// for the same reasoning.
const VISUAL_COMPARE_SETTLE_FRAMES: usize = 40;

async fn visual_compare(seed: u64, out_label: &str) {
    gl_set_drawcall_buffer_capacity(32_768, 131_072);
    let font = load_display_font().await;
    let mut game = Game::new(seed, font);
    game.start_race(seed);

    let dir = format!("screenshots/compare/{out_label}");
    let _ = std::fs::create_dir_all(&dir);

    for &(label, x, z, dx, dz, eye_height) in VISUAL_COMPARE_POINTS {
        let height = game.terrain.height(x, z);
        let pos = Vec3::new(x, height + eye_height, z);
        let heading = vehicle::heading_towards(dx, dz);
        game.vehicle = Vehicle::new(pos, heading);
        game.camera.snap(&game.vehicle);
        let sun = game.sun();
        game.chunks.prime(&game.terrain, pos, sun);

        for frame in 0..VISUAL_COMPARE_SETTLE_FRAMES {
            let dt = get_frame_time().min(0.1);
            game.update(dt);
            game.draw();
            if frame == VISUAL_COMPARE_SETTLE_FRAMES - 1 {
                let path = format!("{dir}/{label}.png");
                get_screen_data().export_png(&path);
                println!("visual-compare: saved {path}");
            }
            next_frame().await;
        }
    }
}
