//! The scripted render benchmark flythrough over a seed's course.

use macroquad::window::gl_set_drawcall_buffer_capacity;

use super::*;
use crate::config::FAR_TILE_SIZE;
use crate::course::Course;
use crate::game::{load_display_font, Game};
use crate::terrain::Terrain;
use crate::{MAX_BATCH_INDICES, MAX_BATCH_VERTICES, MAX_FRAME_TIME};

/// Builds a flythrough over the seed's own course - start line, then each
/// flag in order - so a render benchmark measures the ground the player
/// actually drives over rather than an arbitrary empty stretch of grass.
fn render_bench_waypoints(course: &Course, terrain: &Terrain) -> Vec<Waypoint> {
    const EYE_HEIGHT: f32 = 2.2;

    let mut points: Vec<(&'static str, Vec2)> =
        vec![("start", Vec2::new(course.start.x, course.start.z))];
    // A short label per flag is more useful in the printed report than a
    // bare index once there are more than a couple.
    for (index, flag) in course.flags.iter().enumerate() {
        let label = match index {
            0 => "flag 1",
            1 => "flag 2",
            2 => "flag 3",
            3 => "flag 4",
            4 => "flag 5",
            _ => "flag",
        };
        points.push((label, Vec2::new(flag.pos.x, flag.pos.z)));
        if index >= 4 {
            break;
        }
    }

    let mut waypoints = Vec::with_capacity(points.len());
    for (i, (label, xz)) in points.iter().enumerate() {
        let eye = Vec3::new(xz.x, terrain.height(xz.x, xz.y) + EYE_HEIGHT, xz.y);
        // Look towards the next stop, or hold the previous heading at the
        // last one rather than defaulting to something arbitrary.
        let look_at = if let Some((_, next_xz)) = points.get(i + 1) {
            Vec3::new(next_xz.x, eye.y, next_xz.y)
        } else if i > 0 {
            let (_, prev_xz) = points[i - 1];
            eye + (eye - Vec3::new(prev_xz.x, eye.y, prev_xz.y)).normalize_or(Vec3::X)
        } else {
            eye + Vec3::X
        };
        waypoints.push(Waypoint {
            label: label.to_string(),
            eye,
            look_at,
        });
    }
    waypoints
}

/// A point well beyond the far ring's own live reach at `start_race` time,
/// so arriving there forces genuinely fresh coarse-tile streaming rather
/// than landing on ground the initial full-radius prime around the start
/// line already built - which is all the five course waypoints above can
/// ever exercise, since they sit inside that same starting prime. This is
/// what #64's "zero hitches" acceptance criterion actually needs driven
/// through: the far ring's per-frame build budget (`BUILDS_PER_FRAME` in
/// `chunks.rs`) working through a patch of world it has never touched.
fn far_territory_waypoint(course: &Course, terrain: &Terrain, far_reach: f32) -> Waypoint {
    const EYE_HEIGHT: f32 = 40.0;
    let start = Vec2::new(course.start.x, course.start.z);
    // Any heading works - streaming cost doesn't depend on direction - so a
    // fixed compass bearing is as good as one derived from the seed.
    let direction = Vec2::new(1.0, 0.3).normalize();
    let xz = start + direction * (far_reach + 4.0 * FAR_TILE_SIZE);
    let eye = Vec3::new(xz.x, terrain.height(xz.x, xz.y) + EYE_HEIGHT, xz.y);
    let look_at = eye + Vec3::new(direction.x, 0.0, direction.y);
    Waypoint {
        label: "far territory".to_string(),
        eye,
        look_at,
    }
}

/// Flies a scripted camera path over the course at a fixed seed, timing
/// steady-state frame time at each stop and saving a screenshot, then exits.
///
/// This is the render-side counterpart to [`bench::run`]: that one drives
/// the physics headlessly and never opens a window, which is exactly wrong
/// for a rendering regression - the tree-geometry blowup `--geom-stats`
/// catches on the CPU side still has to be seen actually drawing to show up
/// as dropped frames. A fixed seed and a fixed camera path are what make two
/// runs of this comparable at all; see `TREE_CHANCE`'s doc comment in
/// `chunks.rs` for the change this tool was built to weigh.
pub(crate) async fn render_bench(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let font = load_display_font().await;
    let mut game = Game::new(seed, font);
    game.start_race(seed);
    game.noclip = true;

    let mut waypoints = render_bench_waypoints(&game.course, &game.terrain);
    let far_reach = {
        let far_spec = game.far_spec();
        far_spec.radius as f32 * far_spec.tile_size
    };
    waypoints.push(far_territory_waypoint(
        &game.course,
        &game.terrain,
        far_reach,
    ));
    println!("render-bench: seed {seed}, {} waypoints", waypoints.len());

    /// Frames flown through and discarded before timing starts, so chunk
    /// streaming and shadow-map warmup at a freshly-primed waypoint do not
    /// read as part of its steady-state cost.
    const SETTLE_FRAMES: usize = 20;
    /// Frames actually timed and averaged, once settled.
    const SAMPLE_FRAMES: usize = 60;
    /// Frames run (and, unlike the settled waypoints above, all timed - see
    /// below) at the far-territory waypoint, long enough to see the far
    /// ring's per-frame build budget working through freshly-streamed tiles
    /// without waiting for the whole radius to finish populating.
    const FAR_TERRITORY_FRAMES: usize = 180;

    let mut overall_frame_times: Vec<f32> = Vec::new();

    for waypoint in &waypoints {
        game.free_cam.position = waypoint.eye;
        game.free_cam.look_towards(waypoint.look_at);

        // Every other waypoint force-primes instantly so streaming pop-in
        // doesn't pollute its *steady-state* measurement - see the module
        // doc comment. That is exactly wrong for this one: the whole point
        // of the far-territory waypoint is to measure the streaming-in
        // itself, so it is left to the same per-frame budget a real drive
        // would hit, and none of its frames are discarded as "settling."
        let fresh_territory = waypoint.label == "far territory";
        if !fresh_territory {
            game.chunks.prime(&game.terrain, waypoint.eye, game.sun());
        }

        let (settle_frames, sample_frames) = if fresh_territory {
            (0, FAR_TERRITORY_FRAMES)
        } else {
            (SETTLE_FRAMES, SAMPLE_FRAMES)
        };

        let mut frame_times = Vec::with_capacity(sample_frames);
        let (mut update_ms, mut draw_ms, mut present_ms) = (0.0f64, 0.0f64, 0.0f64);
        for frame in 0..(settle_frames + sample_frames) {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            let t0 = std::time::Instant::now();
            game.update(dt);
            let t1 = std::time::Instant::now();
            game.draw();
            let t2 = std::time::Instant::now();
            if frame >= settle_frames {
                update_ms += (t1 - t0).as_secs_f64() * 1000.0;
                draw_ms += (t2 - t1).as_secs_f64() * 1000.0;
            }
            if frame == settle_frames + sample_frames - 1 {
                save_screenshot(
                    &format!("bench_{}", waypoint.label.replace(' ', "_")),
                    waypoint.eye,
                    game.free_cam.forward(),
                );
            }
            let t3 = std::time::Instant::now();
            next_frame().await;
            if frame >= settle_frames {
                present_ms += t3.elapsed().as_secs_f64() * 1000.0;
                frame_times.push(get_frame_time());
            }
        }
        let n = sample_frames as f64;
        println!(
            "    cpu: update {:.2} ms, draw {:.2} ms, present {:.2} ms",
            update_ms / n,
            draw_ms / n,
            present_ms / n
        );

        let avg = frame_times.iter().sum::<f32>() / frame_times.len() as f32;
        let max = frame_times.iter().cloned().fold(0.0f32, f32::max);
        let note = if fresh_territory {
            " (unprimed - measures live streaming, not steady state)"
        } else {
            ""
        };
        println!(
            "  {:<14} avg {:>6.2} ms ({:>5.1} fps)  worst {:>6.2} ms ({:>5.1} fps){note}",
            waypoint.label,
            avg * 1000.0,
            1.0 / avg,
            max * 1000.0,
            1.0 / max
        );
        // The far-territory waypoint measures something deliberately
        // different (streaming cost, not steady-state frame cost at a
        // primed viewpoint) - folding it into "overall" would conflate the
        // two, so it's reported on its own line above and left out here.
        if !fresh_territory {
            overall_frame_times.extend(frame_times);
        }
    }

    let avg = overall_frame_times.iter().sum::<f32>() / overall_frame_times.len().max(1) as f32;
    let worst = overall_frame_times.iter().cloned().fold(0.0f32, f32::max);
    println!(
        "overall  avg {:.2} ms ({:.1} fps)  worst {:.2} ms ({:.1} fps)",
        avg * 1000.0,
        1.0 / avg,
        worst * 1000.0,
        1.0 / worst
    );
}
