//! Headless and scripted developer tools selected from the command line.

use macroquad::prelude::*;

use crate::config;
use crate::course::Course;
use crate::terrain::Terrain;
use crate::world::{Grid, WorldField};

mod buggy_tour;
mod menu_tour;
mod picker_shot;
mod render_bench;
mod stats;
mod structure_stats;
mod tours;

pub(crate) use buggy_tour::buggy_tour;
pub(crate) use menu_tour::menu_tour;
pub(crate) use picker_shot::picker_shot;
pub(crate) use render_bench::render_bench;
pub(crate) use stats::{geom_stats, road_stats, settlement_stats};
pub(crate) use structure_stats::structure_stats;
pub(crate) use tours::{biome_tour, race_tour, road_flight, road_tour};

/// Prints the layout of a seed's course, for checking a map without driving it.
pub(crate) fn inspect(seed: u64) {
    let pregen_start = std::time::Instant::now();
    let terrain = Terrain::new(seed);
    let pregen_elapsed = pregen_start.elapsed();
    let course = Course::generate(&terrain);

    println!("seed {seed}");
    let route = &course.route;
    println!(
        "ROAD RACE: {} of {:.0} m",
        if route.is_closed() {
            "lap"
        } else {
            "there and back"
        },
        route.length()
    );
    for town in terrain.towns() {
        println!(
            "town {:<12} {:<7} {:>4.0}-{:>4.0} m along the lap, {} buildings",
            town.name,
            town.kind.label(),
            town.span.0,
            town.span.1,
            town.buildings.len()
        );
    }
    println!(
        "start ({:.1}, {:.1}) ground {:.1} m  slope {:.2}, water at {:.1} m",
        course.start.x,
        course.start.z,
        terrain.height(course.start.x, course.start.z),
        terrain.steepness(course.start.x, course.start.z),
        config::WATER_LEVEL
    );
    for (index, flag) in course.flags.iter().enumerate() {
        let previous = if index == 0 {
            course.start
        } else {
            course.flags[index - 1].pos
        };
        let leg = Vec2::new(flag.pos.x - previous.x, flag.pos.z - previous.z).length();
        println!(
            "flag {:>2}  ({:>7.1}, {:>7.1})  height {:>6.1} m  slope {:.2}  leg {:>6.1} m",
            index + 1,
            flag.pos.x,
            flag.pos.z,
            flag.pos.y,
            terrain.steepness(flag.pos.x, flag.pos.z),
            leg
        );
    }

    println!();
    println!("pregen: {:.3} ms", pregen_elapsed.as_secs_f64() * 1000.0);
    println!(
        "field content hash: {:016x}",
        terrain.field().content_hash()
    );
    print_field_stats(terrain.field());
}

/// Prints resolution and extent for every `WorldField` layer that exists
/// today, plus the sparse overlay's cell count.
///
/// Extend this - not `inspect` itself - when a later generation pass adds a
/// layer or a summary statistic worth reporting on: network length and
/// settlement count once roads exist (#31/#32), a tree count once scenery is
/// baked into the field rather than scattered per chunk. A per-archetype
/// biome split is a natural next addition now that biome provinces (#30) are
/// live, just not one this pass added. Each is one more `println!` here.
fn print_field_stats(field: &WorldField) {
    println!("world field layers:");
    print_grid_stats("height residual", field.height_residual());
    print_grid_stats("flow accumulation", field.flow());
    print_grid_stats("surface class", field.surface());
    print_grid_stats("biome weights", field.biome());
    println!(
        "  {:<18} {} cells stamped",
        "overlay (sparse)",
        field.overlay().len()
    );

    // Future stats, once the passes that produce them land:
    // println!("  road network length   ... m");     // #31/#32
    // println!("  settlement count      ...");        // later
    // println!("  biome split   alpine .. / mesa .. / ..."); // decode field.biome() per archetype
    // println!("  tree count            ...");         // later
}

fn print_grid_stats<T: Copy>(name: &str, grid: &Grid<T>) {
    println!(
        "  {name:<18} {res}x{res} cells  {spacing:.1} m spacing  {extent:.0} m extent",
        name = name,
        res = grid.resolution(),
        spacing = grid.spacing(),
        extent = grid.half_extent() * 2.0
    );
}

/// The arguments that rebuild `seed`'s world as the stats saw it: the seed,
/// and the generation params the command line set, if it set any - without
/// them a printed `--spawn-at` would land in another world.
fn world_args(seed: u64) -> String {
    use crate::world::GenParams;
    if !GenParams::overridden() {
        return format!("--seed {seed}");
    }
    let params = GenParams::active();
    match params.preset_name() {
        Some(name) => format!("--seed {seed} --gen {name}"),
        None => format!("--seed {seed} --gen-params {}", params.changes()),
    }
}

/// An oblique-approach `--spawn-at` argument (`x,y,z,yaw,pitch`) looking
/// down at `target` from up and behind it - the same framing
/// `biome_tour_waypoints` uses, so whatever is at `target` actually reads
/// as something in frame rather than a single point directly underfoot.
/// Shared by `--road-stats` and `--settlement-stats`, both of which point
/// at a spot the arena's ~4 km extent makes otherwise easy to never
/// stumble across on foot.
fn spawn_at_command(terrain: &Terrain, target: Vec2) -> String {
    const BACK_OFFSET: f32 = 55.0;
    const EYE_HEIGHT: f32 = 40.0;
    let eye_xz = target + Vec2::new(BACK_OFFSET, BACK_OFFSET);
    let eye_y = terrain.height(eye_xz.x, eye_xz.y) + EYE_HEIGHT;
    let to_target = Vec3::new(
        target.x - eye_xz.x,
        terrain.height(target.x, target.y) - eye_y,
        target.y - eye_xz.y,
    );
    let yaw = to_target.z.atan2(to_target.x).to_degrees();
    let pitch = (to_target.y / to_target.length())
        .clamp(-1.0, 1.0)
        .asin()
        .to_degrees();
    format!(
        "--spawn-at {:.0},{eye_y:.0},{:.0},{yaw:.0},{pitch:.0}",
        eye_xz.x, eye_xz.y
    )
}

/// Saves the just-drawn frame to
/// `screenshots/<label>_p<x>,<y>,<z>_y<yaw>_p<pitch>_<millis-since-epoch>.png`,
/// creating the directory if needed, and returns the path written.
///
/// The eye position and look orientation are folded into the filename (and
/// echoed to stdout) specifically so a screenshot from a graphics-iteration
/// session is reproducible later - noclipping back to roughly the same
/// framing by eye is tedious and imprecise, while `x,y,z`/`yaw,pitch` can be
/// pasted straight into `--spawn-at` to stand in exactly the same spot.
///
/// Must be called after [`Game::draw`] but before `next_frame().await` -
/// `get_screen_data` reads back whatever is currently in the frame buffer,
/// so any earlier call would still be holding the previous frame, and any
/// later one (after the swap) risks the buffer macroquad has already started
/// clearing for the next frame.
pub(crate) fn save_screenshot(label: &str, eye: Vec3, forward: Vec3) -> String {
    const DIR: &str = "screenshots";
    let _ = std::fs::create_dir_all(DIR);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    // Same convention `FreeCamera` itself builds `forward` from, inverted:
    // `atan2`/`asin` of the look direction rather than storing yaw/pitch
    // separately, so this works for any caller's forward vector, not just
    // an actual `FreeCamera`'s.
    let yaw = forward.z.atan2(forward.x).to_degrees();
    let pitch = forward.y.clamp(-1.0, 1.0).asin().to_degrees();
    let path = format!(
        "{DIR}/{label}_p{:.1},{:.1},{:.1}_y{yaw:.0}_p{pitch:.0}_{millis}.png",
        eye.x, eye.y, eye.z
    );
    get_screen_data().export_png(&path);
    println!("screenshot saved: {path}");
    path
}

/// One stop on a scripted flythrough - [`render_bench`]'s course tour or
/// [`biome_tour`]'s archetype tour.
struct Waypoint {
    label: String,
    eye: Vec3,
    look_at: Vec3,
}
