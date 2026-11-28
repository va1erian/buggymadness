//! Biome, road and race screenshot tours and the road flythrough timing.

use macroquad::window::gl_set_drawcall_buffer_capacity;

use super::*;
use crate::course::Course;
use crate::game::{load_fonts, Game};
use crate::terrain::Terrain;
use crate::world::biomes;
use crate::{MAX_BATCH_INDICES, MAX_BATCH_VERTICES, MAX_FRAME_TIME};

/// The world position, within one archetype's province, where that
/// archetype's dominance weight peaks - the most representative spot to
/// stand and look at it, and never a border blend with some other
/// archetype's colour bleeding in. Underwater candidates are skipped
/// outright rather than accepted and nudged ashore afterwards: a lake can
/// sit anywhere regardless of archetype, and the peak-weight cell often
/// lands right at one, but a point merely *nudged* to the nearest shore is
/// still typically standing at the water's edge - accepting only a dry
/// candidate to begin with means the whole neighbourhood around it, not just
/// the exact point, is actually representative of the archetype. `None` if
/// the archetype never won a single dry biome-grid cell in this seed's world
/// at all.
fn find_archetype_point(terrain: &Terrain, archetype: usize) -> Option<Vec2> {
    let biome = terrain.field().biome();
    let mut best: Option<(Vec2, u8)> = None;
    for iz in 0..biome.resolution() {
        for ix in 0..biome.resolution() {
            let cell = biome.get_at(ix, iz);
            if cell[0] as usize != archetype {
                continue;
            }
            if best.is_none_or(|(_, weight)| cell[1] > weight) {
                let (x, z) = biome.world_pos(ix, iz);
                if terrain.is_underwater(x, z) {
                    continue;
                }
                best = Some((Vec2::new(x, z), cell[1]));
            }
        }
    }
    best.map(|(p, _)| p)
}

/// Builds a tour of every archetype that actually appears in this seed's
/// world, hovering above each one's most representative point (see
/// [`find_archetype_point`]) and looking mostly straight down at it.
///
/// High and steep rather than at eye level looking at the horizon: the
/// peak-weight point can land right next to a lake or another province
/// (biome provinces are a few hundred metres across, and water pools
/// wherever the heightfield dips regardless of archetype), and an eye-level
/// shot in the wrong direction ends up looking across the water at some
/// *other* biome's hills instead of the one it was meant to show off. An
/// oblique aerial view keeps the actual point of interest filling the frame
/// no matter what happens to sit past it.
fn biome_tour_waypoints(terrain: &Terrain) -> Vec<Waypoint> {
    const EYE_HEIGHT: f32 = 45.0;
    const FORWARD_REACH: f32 = 25.0;

    let mut waypoints = Vec::new();
    for (index, archetype) in biomes::ARCHETYPES.iter().enumerate() {
        let Some(xz) = find_archetype_point(terrain, index) else {
            continue;
        };
        // Nudge off any patch of water the peak-weight cell happened to
        // land on - a lake can sit anywhere, biome archetype notwithstanding.
        let xz = terrain.nearest_dry_land(xz.x, xz.y);
        let eye = Vec3::new(xz.x, terrain.height(xz.x, xz.y) + EYE_HEIGHT, xz.y);
        // A fixed compass heading rather than looking at the map centre:
        // the point itself might *be* the map centre, which would leave
        // `look_at` undefined.
        let look_at = eye + Vec3::new(FORWARD_REACH, -EYE_HEIGHT * 0.85, FORWARD_REACH);
        waypoints.push(Waypoint {
            label: archetype.name.to_string(),
            eye,
            look_at,
        });
    }
    waypoints
}

/// Flies to each archetype's most representative point in turn and saves a
/// screenshot, for eyeballing whether the biomes actually read as distinct
/// country rather than a uniform wash with different trees on top - see
/// `Terrain::biome_tint`.
pub(crate) async fn biome_tour(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let fonts = load_fonts().await;
    let mut game = Game::new(seed, fonts);
    game.start_race(seed, false);
    game.noclip = true;

    let waypoints = biome_tour_waypoints(&game.terrain);
    println!(
        "biome-tour: seed {seed}, {} of {} archetypes present",
        waypoints.len(),
        biomes::ARCHETYPES.len()
    );

    const SETTLE_FRAMES: usize = 30;

    for waypoint in &waypoints {
        game.free_cam.position = waypoint.eye;
        game.free_cam.look_towards(waypoint.look_at);
        game.chunks.prime(&game.terrain, waypoint.eye, game.sun());

        for frame in 0..SETTLE_FRAMES {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            game.update(dt);
            game.draw();
            if frame == SETTLE_FRAMES - 1 {
                save_screenshot(
                    &format!("biome_{}", waypoint.label),
                    waypoint.eye,
                    game.free_cam.forward(),
                );
            }
            next_frame().await;
        }
    }
}

/// Road spots worth looking at, each as an oblique "from above" view and a
/// low "from the driver's seat" view along the road: the tightest bend, the
/// steepest grade, and the stretch nearest the origin. Picked from
/// `Terrain::road_centrelines`, so they follow whatever the stamper produced.
fn road_tour_waypoints(terrain: &Terrain) -> Vec<Waypoint> {
    let mut tightest: Option<(f32, Vec2, Vec2)> = None;
    let mut steepest: Option<(f32, Vec2, Vec2)> = None;
    let mut nearest: Option<(f32, Vec2, Vec2)> = None;
    for line in terrain.road_centrelines() {
        for window in line.windows(3) {
            let (a, b, c) = (window[0], window[1], window[2]);
            let (d0, d1) = ((b - a).normalize_or_zero(), (c - b).normalize_or_zero());
            if d0 == Vec2::ZERO || d1 == Vec2::ZERO {
                continue;
            }
            let turn = d0.dot(d1).clamp(-1.0, 1.0).acos();
            if tightest.is_none_or(|(best, _, _)| turn > best) {
                tightest = Some((turn, b, d0));
            }
            let grade = (terrain.height(c.x, c.y) - terrain.height(a.x, a.y)).abs()
                / (c - a).length().max(1e-3);
            if steepest.is_none_or(|(best, _, _)| grade > best) {
                steepest = Some((grade, b, d0));
            }
            let dist = b.length();
            if nearest.is_none_or(|(best, _, _)| dist < best) {
                nearest = Some((dist, b, d0));
            }
        }
    }

    let mut waypoints = Vec::new();
    for (name, spot) in [("bend", tightest), ("grade", steepest), ("near", nearest)] {
        let Some((_, pos, dir)) = spot else { continue };
        let ground = |p: Vec2| terrain.height(p.x, p.y);
        // High and oblique: behind and above, looking down the road.
        let high = pos - dir * 55.0;
        waypoints.push(Waypoint {
            label: format!("road_{name}_high"),
            eye: Vec3::new(
                high.x,
                (ground(pos) + 45.0).max(ground(high) + 25.0),
                high.y,
            ),
            look_at: Vec3::new(pos.x, ground(pos), pos.y),
        });
        // Low: a driver's-eye view along the road.
        let low = pos - dir * 12.0;
        let ahead = pos + dir * 30.0;
        waypoints.push(Waypoint {
            label: format!("road_{name}_low"),
            eye: Vec3::new(low.x, ground(low) + 2.5, low.y),
            look_at: Vec3::new(ahead.x, ground(ahead) + 0.5, ahead.y),
        });
    }
    waypoints
}

/// Flies a free camera along the longest road at 30 m/s and prints
/// frame-time percentiles. Chunks stream in as it goes, so a slow chunk
/// build shows up as a spike here even though a standing benchmark
/// (`--road-tour`) never sees one.
pub(crate) async fn road_flight(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let fonts = load_fonts().await;
    let mut game = Game::new(seed, fonts);
    game.start_race(seed, false);
    game.noclip = true;

    let Some(line) = game
        .terrain
        .road_centrelines()
        .iter()
        .max_by(|a, b| a.len().cmp(&b.len()))
        .cloned()
    else {
        println!("road-flight: no roads on seed {seed}");
        return;
    };
    let path: Vec<Vec3> = line
        .iter()
        .map(|p| Vec3::new(p.x, game.terrain.height(p.x, p.y) + 6.0, p.y))
        .collect();
    let start = path[0];
    game.free_cam.position = start;
    game.chunks.prime(&game.terrain, start, game.sun());

    const SPEED: f32 = 30.0;
    const FRAMES: usize = 900;
    let mut distance = 0.0f32;
    let mut times = Vec::with_capacity(FRAMES);
    let mut updates: Vec<f32> = Vec::with_capacity(FRAMES);
    for frame in 0..FRAMES {
        distance += SPEED / 60.0;
        // Position `distance` metres along the path.
        let mut remaining = distance;
        let mut eye = *path.last().unwrap();
        let mut look = eye;
        for pair in path.windows(2) {
            let len = pair[0].distance(pair[1]);
            if remaining <= len {
                eye = pair[0].lerp(pair[1], remaining / len.max(1e-3));
                look = pair[1] + (pair[1] - pair[0]);
                break;
            }
            remaining -= len;
        }
        game.free_cam.position = eye;
        game.free_cam.look_towards(look);
        let dt = get_frame_time().min(MAX_FRAME_TIME);
        let update_start = std::time::Instant::now();
        game.update(dt);
        let update_ms = update_start.elapsed().as_secs_f32() * 1000.0;
        game.draw();
        next_frame().await;
        if frame >= 30 {
            times.push(get_frame_time() * 1000.0);
            updates.push(update_ms);
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = times.len();
    let mean = times.iter().sum::<f32>() / n as f32;
    println!(
        "road-flight: {} frames, {:.0} m flown  mean {mean:.2} ms  median {:.2}  p95 {:.2}  p99 {:.2}  worst {:.2}  (frames over 25 ms: {})",
        n,
        distance,
        times[n / 2],
        times[n * 95 / 100],
        times[n * 99 / 100],
        times[n - 1],
        times.iter().filter(|&&t| t > 25.0).count()
    );
    updates.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let m = updates.len();
    println!(
        "  game.update (CPU: physics + chunk streaming): mean {:.2} ms  p95 {:.2}  p99 {:.2}  worst {:.2}  (over 8 ms: {})",
        updates.iter().sum::<f32>() / m as f32,
        updates[m * 95 / 100],
        updates[m * 99 / 100],
        updates[m - 1],
        updates.iter().filter(|&&t| t > 8.0).count()
    );
}

/// Saves the [`road_tour_waypoints`] screenshots, then exits - the road
/// counterpart to [`biome_tour`], for looking at corridor geometry by eye.
/// Driver's-eye and overhead views spaced evenly round the road race's lap.
fn race_tour_waypoints(course: &Course, terrain: &Terrain, count: usize) -> Vec<Waypoint> {
    let route = &course.route;
    let ground = |p: Vec2| terrain.height(p.x, p.y);
    let mut waypoints = Vec::new();
    for k in 0..count {
        let s = course.start_s + route.length() * k as f32 / count as f32;
        let (eye, _) = route.at(s - 9.0);
        let (ahead, _) = route.at(s + 22.0);
        waypoints.push(Waypoint {
            label: format!("race_{k:02}_low"),
            eye: Vec3::new(eye.x, ground(eye) + 3.2, eye.y),
            look_at: Vec3::new(ahead.x, ground(ahead) + 0.8, ahead.y),
        });
        if k % 3 == 0 {
            let (here, dir) = route.at(s);
            let side = Vec2::new(-dir.y, dir.x);
            let high = here - dir * 40.0 + side * 35.0;
            waypoints.push(Waypoint {
                label: format!("race_{k:02}_high"),
                eye: Vec3::new(high.x, ground(here).max(ground(high)) + 32.0, high.y),
                look_at: Vec3::new(here.x, ground(here), here.y),
            });
        }
    }
    waypoints
}

pub(crate) async fn race_tour(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let fonts = load_fonts().await;
    let mut game = Game::new(seed, fonts);
    game.start_race(seed, false);
    game.noclip = true;
    let count = std::env::var("RACE_TOUR_SHOTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    let waypoints = race_tour_waypoints(&game.course, &game.terrain, count);
    println!("race-tour: seed {seed}, {} waypoints", waypoints.len());
    for waypoint in &waypoints {
        game.free_cam.position = waypoint.eye;
        game.free_cam.look_towards(waypoint.look_at);
        game.chunks.prime(&game.terrain, waypoint.eye, game.sun());
        game.chunks_far
            .prime(&game.terrain, waypoint.eye, game.sun());
        let mut frame_times = Vec::with_capacity(60);
        for frame in 0..100 {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            game.update(dt);
            // Re-aim after the update: noclip mouse-look can take a large
            // first-frame delta and tip the camera at the sky.
            game.free_cam.position = waypoint.eye;
            game.free_cam.look_towards(waypoint.look_at);
            game.draw();
            if frame == 39 {
                save_screenshot(&waypoint.label, waypoint.eye, game.free_cam.forward());
            }
            next_frame().await;
            if frame >= 40 {
                frame_times.push(get_frame_time());
            }
        }
        let avg = frame_times.iter().sum::<f32>() / frame_times.len() as f32;
        let worst = frame_times.iter().cloned().fold(0.0f32, f32::max);
        println!(
            "  {:<16} avg {:>6.2} ms  worst {:>6.2} ms",
            waypoint.label,
            avg * 1000.0,
            worst * 1000.0
        );
    }
}

pub(crate) async fn road_tour(seed: u64) {
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);
    let fonts = load_fonts().await;
    let mut game = Game::new(seed, fonts);
    game.start_race(seed, false);
    game.noclip = true;

    let waypoints = road_tour_waypoints(&game.terrain);
    println!("road-tour: seed {seed}, {} waypoints", waypoints.len());

    const SETTLE_FRAMES: usize = 30;
    const TIMED_FRAMES: usize = 60;
    for waypoint in &waypoints {
        game.free_cam.position = waypoint.eye;
        game.free_cam.look_towards(waypoint.look_at);
        game.chunks.prime(&game.terrain, waypoint.eye, game.sun());
        let mut frame_times = Vec::with_capacity(TIMED_FRAMES);
        for frame in 0..SETTLE_FRAMES + TIMED_FRAMES {
            let dt = get_frame_time().min(MAX_FRAME_TIME);
            game.update(dt);
            game.draw();
            if frame == SETTLE_FRAMES - 1 {
                save_screenshot(&waypoint.label, waypoint.eye, game.free_cam.forward());
            }
            next_frame().await;
            if frame >= SETTLE_FRAMES {
                frame_times.push(get_frame_time());
            }
        }
        let avg = frame_times.iter().sum::<f32>() / frame_times.len() as f32;
        let worst = frame_times.iter().cloned().fold(0.0f32, f32::max);
        println!(
            "  {:<22} avg {:>6.2} ms ({:>5.1} fps)  worst {:>6.2} ms",
            waypoint.label,
            avg * 1000.0,
            1.0 / avg,
            worst * 1000.0
        );
    }
}
