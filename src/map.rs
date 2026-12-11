//! `--map`: a headless top-down picture of a seed's world - biomes, relief,
//! water, the road network and the road race laid over it - saved as a PNG.
//!
//! Nothing here opens a window. It exists so the shape of a generated track
//! (does the lap loop cleanly, does it cross several biomes, where does it run
//! steep) can be judged at a glance across many seeds, which a drive-through
//! cannot do.

use macroquad::prelude::*;

use crate::course::Course;
use crate::terrain::Terrain;
use crate::world::biomes::ARCHETYPES;

/// Picture side, in pixels.
const SIZE: usize = 1024;

/// Renders `seed`'s map to `path`, centred on `centre` and `extent` metres
/// across. Returns the course it drew, so a caller can report on it.
pub fn render(
    seed: u64,
    path: &str,
    terrain: &Terrain,
    course: &Course,
    centre: Vec2,
    extent: f32,
) {
    let metres_per_pixel = extent / SIZE as f32;
    let to_world = |px: usize, py: usize| {
        Vec2::new(
            centre.x + (px as f32 + 0.5 - SIZE as f32 / 2.0) * metres_per_pixel,
            centre.y + (py as f32 + 0.5 - SIZE as f32 / 2.0) * metres_per_pixel,
        )
    };
    let to_pixel = |p: Vec2| {
        Vec2::new(
            (p.x - centre.x) / metres_per_pixel + SIZE as f32 / 2.0,
            (p.y - centre.y) / metres_per_pixel + SIZE as f32 / 2.0,
        )
    };

    let mut rgb = vec![Vec3::ZERO; SIZE * SIZE];
    let sun = Vec3::new(-0.6, 0.7, -0.4).normalize();
    for py in 0..SIZE {
        for px in 0..SIZE {
            let p = to_world(px, py);
            let h = terrain.height(p.x, p.y);
            let mut colour = biome_colour(terrain, p);
            let n = terrain.normal(p.x, p.y);
            let shade = 0.45 + 0.75 * n.dot(sun).max(0.0);
            colour *= shade;
            // Steep ground darkened red so climbs stand out.
            let steep = terrain.steepness(p.x, p.y);
            if steep > 0.45 {
                colour = colour.lerp(Vec3::new(0.5, 0.1, 0.1), 0.35);
            }
            if terrain.is_underwater(p.x, p.y) {
                let depth = (crate::config::WATER_LEVEL - h).clamp(0.0, 12.0) / 12.0;
                colour = Vec3::new(0.25, 0.45, 0.7).lerp(Vec3::new(0.08, 0.15, 0.35), depth);
            }
            // Contour every 10 m.
            if (h / 10.0).fract().abs() < 0.04 * (1.0 + metres_per_pixel) {
                colour *= 0.85;
            }
            rgb[py * SIZE + px] = colour;
        }
    }

    let mut plot = |p: Vec2, radius: f32, colour: Vec3| {
        let c = to_pixel(p);
        let r = radius.ceil() as i32;
        for dy in -r..=r {
            for dx in -r..=r {
                if (dx * dx + dy * dy) as f32 > radius * radius {
                    continue;
                }
                let (x, y) = (c.x as i32 + dx, c.y as i32 + dy);
                if x >= 0 && y >= 0 && (x as usize) < SIZE && (y as usize) < SIZE {
                    rgb[y as usize * SIZE + x as usize] = colour;
                }
            }
        }
    };

    let road_radius = (9.0 / metres_per_pixel).max(1.0);
    for line in terrain.road_centrelines() {
        for pair in line.windows(2) {
            let steps = (pair[0].distance(pair[1]) / (metres_per_pixel * 0.5)).ceil() as usize;
            for k in 0..=steps {
                let p = pair[0].lerp(pair[1], k as f32 / steps.max(1) as f32);
                plot(p, road_radius, Vec3::splat(0.12));
            }
        }
    }

    // Every town's buildings, as dark roofs.
    for town in terrain.towns() {
        for building in &town.buildings {
            let step = (metres_per_pixel * 0.7).max(0.5);
            let (nu, nv) = (
                (building.half.x * 2.0 / step).ceil() as i32,
                (building.half.y * 2.0 / step).ceil() as i32,
            );
            let across = Vec2::new(-building.along.y, building.along.x);
            for iu in 0..=nu {
                for iv in 0..=nv {
                    let u = -building.half.x + iu as f32 * step;
                    let v = -building.half.y + iv as f32 * step;
                    let p = building.centre + building.along * u + across * v;
                    plot(p, 0.6, Vec3::new(0.55, 0.22, 0.18));
                }
            }
        }
    }

    {
        let route = &course.route;
        let step = metres_per_pixel * 0.5;
        let mut s = 0.0;
        while s < route.length() {
            let (p, _) = route.at(s);
            // Colour the line by grade: green flat, yellow ~10%, red 20%+.
            let (q, _) = route.at(s + 4.0);
            let grade = (terrain.height(q.x, q.y) - terrain.height(p.x, p.y)).abs() / 4.0;
            let t = (grade / 0.2).clamp(0.0, 1.0);
            let colour = if t < 0.5 {
                Vec3::new(0.1, 0.9, 0.2).lerp(Vec3::new(1.0, 0.9, 0.1), t * 2.0)
            } else {
                Vec3::new(1.0, 0.9, 0.1).lerp(Vec3::new(1.0, 0.1, 0.1), t * 2.0 - 1.0)
            };
            plot(p, (road_radius * 0.45).max(1.0), colour);
            s += step;
        }
    }
    for (index, flag) in course.flags.iter().enumerate() {
        let p = Vec2::new(flag.pos.x, flag.pos.z);
        plot(p, 6.0, Vec3::ZERO);
        plot(
            p,
            4.0,
            if index + 1 == course.flags.len() {
                Vec3::new(1.0, 1.0, 1.0)
            } else {
                Vec3::new(1.0, 0.3, 0.9)
            },
        );
    }
    plot(Vec2::new(course.start.x, course.start.z), 7.0, Vec3::ZERO);
    plot(
        Vec2::new(course.start.x, course.start.z),
        5.0,
        Vec3::new(0.1, 1.0, 1.0),
    );

    let mut image = Image::gen_image_color(SIZE as u16, SIZE as u16, BLACK);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let c = rgb[py * SIZE + px];
            // export_png flips rows; write upside down so north stays up
            // (world -z at the top).
            image.set_pixel(
                px as u32,
                (SIZE - 1 - py) as u32,
                Color::new(c.x.min(1.0), c.y.min(1.0), c.z.min(1.0), 1.0),
            );
        }
    }
    image.export_png(path);
    println!("map saved: {path} (seed {seed}, {extent:.0} m across)");
}

fn biome_colour(terrain: &Terrain, p: Vec2) -> Vec3 {
    let mut total = Vec3::ZERO;
    let mut weight = 0.0;
    for (index, archetype) in ARCHETYPES.iter().enumerate() {
        let w = terrain
            .field()
            .biome()
            .sample_archetype_weight(index as u8, p.x, p.y)
            .unwrap_or(0.0);
        total += archetype.color * w;
        weight += w;
    }
    if weight > 0.0 {
        total / weight
    } else {
        Vec3::new(0.35, 0.5, 0.3)
    }
}

/// Prints the baked area's (and the wider region's) lowest and highest
/// ground and how much of it is lake, so two world scales can be compared by
/// number as well as by picture.
fn print_relief(terrain: &Terrain) {
    println!("{:?}", terrain.scale());
    let (centre, area, region) = extents(terrain);
    print_relief_over(terrain, "baked area", centre, area);
    print_relief_over(terrain, "region", centre, region);
}

/// The centre of the field's baked area, its side, and the side of the
/// region round it the mountain mask reaches over - in metres.
fn extents(terrain: &Terrain) -> (Vec2, f32, f32) {
    let field = terrain.field();
    let (lo, hi) = field.bounds();
    (
        (lo + hi) * 0.5,
        hi.x - lo.x,
        field.massif().half_extent() * 2.0,
    )
}

fn print_relief_over(terrain: &Terrain, label: &str, centre: Vec2, extent: f32) {
    const STEPS: usize = 256;
    let (mut low, mut high, mut wet) = (f32::INFINITY, f32::NEG_INFINITY, 0usize);
    let mut peak = Vec2::ZERO;
    for iz in 0..STEPS {
        for ix in 0..STEPS {
            let p = centre + (Vec2::new(ix as f32, iz as f32) / (STEPS - 1) as f32 - 0.5) * extent;
            let h = terrain.height(p.x, p.y);
            low = low.min(h);
            if h > high {
                (high, peak) = (h, p);
            }
            wet += usize::from(terrain.is_underwater(p.x, p.y));
        }
    }
    println!(
        "{label} ({extent:.0} m): lowest {low:.0} m, highest {high:.0} m at ({:.0}, {:.0}), {:.0}% lake",
        peak.x,
        peak.y,
        100.0 * wet as f32 / (STEPS * STEPS) as f32
    );
}

/// The `--map` entry point: builds the world and course for `seed` and saves
/// three pictures: the baked area, the region round it, and a close-up of
/// the race.
pub fn run(seed: u64) {
    let terrain = Terrain::new(seed);
    let course = Course::generate(&terrain);
    let _ = std::fs::create_dir_all("screenshots");
    print_relief(&terrain);
    let (centre, area, region) = extents(&terrain);
    render(
        seed,
        &format!("screenshots/map_{seed}_world.png"),
        &terrain,
        &course,
        centre,
        area,
    );
    // The mountain mask reaches far past the baked area; this shows the
    // horizon.
    render(
        seed,
        &format!("screenshots/map_{seed}_region.png"),
        &terrain,
        &course,
        centre,
        region,
    );
    // Close-up framed on the course.
    let mut lo = Vec2::splat(f32::INFINITY);
    let mut hi = Vec2::splat(f32::NEG_INFINITY);
    let mut grow = |p: Vec2| {
        lo = lo.min(p);
        hi = hi.max(p);
    };
    grow(Vec2::new(course.start.x, course.start.z));
    for flag in &course.flags {
        grow(Vec2::new(flag.pos.x, flag.pos.z));
    }
    let mut s = 0.0;
    while s < course.route.length() {
        grow(course.route.at(s).0);
        s += 10.0;
    }
    let extent = ((hi - lo).max_element() * 1.15).max(400.0);
    render(
        seed,
        &format!("screenshots/map_{seed}_course.png"),
        &terrain,
        &course,
        (lo + hi) * 0.5,
        extent,
    );
}
