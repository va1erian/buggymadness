//! `--structure-stats`: the tunnels, bridges, forks and set pieces along a seed's circuit.

use super::*;
use crate::world::caves::{Bore, Light, Style};
use crate::world::structures::Kind;

/// A `--spawn-at` argument from a driver's eye on the circuit `back` metres
/// before the station nearest `from` (after it, if `back` is negative),
/// looking at `at`.
fn approach(terrain: &Terrain, from: Vec2, at: Vec3, back: f32) -> String {
    let stations = terrain.race_circuit().unwrap_or(&[]);
    let nearest = (0..stations.len())
        .min_by(|&a, &b| {
            stations[a]
                .distance(from)
                .total_cmp(&stations[b].distance(from))
        })
        .unwrap_or(0);
    let mut i = nearest;
    let mut run = 0.0;
    while run < back.abs() && !stations.is_empty() {
        let step = if back > 0.0 { stations.len() - 1 } else { 1 };
        let j = (i + step) % stations.len();
        run += stations[i].distance(stations[j]);
        i = j;
    }
    let eye_xz = stations.get(i).copied().unwrap_or(from);
    let eye = Vec3::new(eye_xz.x, terrain.height(eye_xz.x, eye_xz.y) + 3.0, eye_xz.y);
    let look = at - eye;
    format!(
        "--spawn-at {:.0},{:.1},{:.0},{:.0},{:.0}",
        eye.x,
        eye.y,
        eye.z,
        look.z.atan2(look.x).to_degrees(),
        (look.y / look.length()).asin().to_degrees()
    )
}

/// Prints the structures of `count` seeds from `seed` - each with commands to
/// see it - and a tally across them all.
pub(crate) fn structure_stats(seed: u64, count: u64) {
    let (mut tunnels, mut bridges, mut forks, mut joined) = (0, 0, 0, 0);
    let mut closed_streets = 0;
    let mut jumps = 0;
    let mut crossings = 0;
    let mut eights = 0;
    let mut seeds_with = [0; 3];
    let mut features = 0;
    let mut styles: std::collections::BTreeMap<Style, usize> = Default::default();
    let mut lights: std::collections::BTreeMap<Light, usize> = Default::default();
    let mut caves = 0;
    for seed in seed..seed + count.max(1) {
        let terrain = Terrain::new(seed);
        let structures = terrain.structures();
        println!(
            "seed {seed}: {} tunnels, {} bridges, {} jumps, {} crossings, {} forks, {} closed town streets",
            structures.tunnels().count(),
            structures.bridges().count(),
            structures.jumps().count(),
            structures.overpasses().count(),
            structures.forks.len(),
            structures.closed_streets.len()
        );
        let rivers = terrain.watercourses();
        let widest = rivers
            .rivers
            .iter()
            .flat_map(|r| &r.points)
            .map(|p| p.half_width * 2.0)
            .fold(0.0, f32::max);
        println!(
            "  {} rivers, {:.1} km of running water, up to {widest:.0} m wide",
            rivers.rivers.len(),
            rivers.total_length() / 1000.0
        );
        if let Some(mouth) = rivers
            .rivers
            .iter()
            .max_by(|a, b| a.length().total_cmp(&b.length()))
        {
            let p = mouth.points[mouth.points.len() / 2];
            println!(
                "    longest, from above: --seed {seed} --spawn-at {:.0},{:.0},{:.0},-135,-30",
                p.pos.x + 40.0,
                p.surface + 45.0,
                p.pos.y + 40.0
            );
        }
        for structure in &structures.list {
            let style = structure.cave.as_ref().map_or(Style::Lined, |c| c.style);
            if structure.is_tunnel() {
                *styles.entry(style).or_insert(0) += 1;
            }
            let label = match structure.kind {
                Kind::Tunnel => "tunnel",
                Kind::Bridge { over_water: true } => "bridge over water",
                Kind::Bridge { over_water: false } => "bridge",
                Kind::Jump => "jump",
                Kind::Overpass => "crossing, the lap passing over itself",
                // Listed with its overpass.
                Kind::Underpass => continue,
            };
            let first = &structure.sections[0];
            let mid = &structure.sections[structure.sections.len() / 2];
            let target = Vec3::new(first.pos.x, first.height + 3.0, first.pos.y);
            println!(
                "  {label}: {:.0}-{:.0} m along the lap, {:.0} m long",
                structure.start,
                structure.end,
                structure.length()
            );
            if let Some(cave) = &structure.cave {
                let (triangles, meshes) = crate::civil::cave_budget(structure);
                println!(
                    "    {}, lit by {}: {} chambers, {} pillars{}; {} triangles in {} meshes",
                    cave.style.label(),
                    cave.light.label(),
                    cave.chambers.len(),
                    cave.pillars.len(),
                    if cave.pool.is_some() { ", a pool" } else { "" },
                    triangles,
                    meshes
                );
                for chamber in &cave.chambers {
                    println!(
                        "    inside the chamber ({:.0} m long, {:.0} m wide, {:.0} m high): --seed {seed} {}",
                        2.0 * chamber.radii.x,
                        2.0 * chamber.radii.y,
                        chamber.top(),
                        cave_view(cave, chamber.s - chamber.radii.x * 0.8, chamber.s + chamber.radii.x)
                    );
                }
                if let Some(pool) = &cave.pool {
                    let side = pool.l.signum();
                    println!(
                        "    at the pool: --seed {seed} {}",
                        cave_look(
                            cave,
                            Vec3::new(
                                pool.s - pool.half.x * 0.9,
                                pool.l - side * pool.half.y * 1.4,
                                3.0
                            ),
                            Vec3::new(pool.s, pool.l, pool.level),
                        )
                    );
                }
            } else if structure.is_tunnel() {
                println!("    {}", Style::Lined.label());
            }
            println!(
                "    from above: --seed {seed} {}",
                spawn_at_command(&terrain, mid.pos)
            );
            println!(
                "    drive in: --seed {seed} {}",
                approach(&terrain, first.pos, target, 60.0)
            );
            if structure.is_jump() {
                let lip = Vec3::new(first.pos.x, first.height + 1.0, first.pos.y);
                println!(
                    "    up to the lip: --seed {seed} {}",
                    approach(&terrain, first.pos, lip, 22.0)
                );
            }
            if structure.is_overpass() {
                crossing_commands(&terrain, seed, structure);
            }
            if structure.is_tunnel() {
                let n = structure.sections.len();
                let (from, to) = (&structure.sections[n / 3], &structure.sections[n - 1]);
                let eye = Vec3::new(from.pos.x, from.height + 2.2, from.pos.y);
                let look = Vec3::new(to.pos.x, to.height + 2.0, to.pos.y) - eye;
                println!(
                    "    inside: --seed {seed} --spawn-at {:.0},{:.1},{:.0},{:.0},{:.0}",
                    eye.x,
                    eye.y,
                    eye.z,
                    look.z.atan2(look.x).to_degrees(),
                    (look.y / look.length()).asin().to_degrees()
                );
            }
            let last = &structure.sections[structure.sections.len() - 1];
            let target = Vec3::new(last.pos.x, last.height + 3.0, last.pos.y);
            println!(
                "    far end: --seed {seed} {}",
                approach(&terrain, last.pos, target, -60.0)
            );
        }
        for fork in &structures.forks {
            let closure = fork.closure();
            let start = &fork.sections[0];
            println!(
                "  fork at {:.0} m along the lap, {}",
                fork.s,
                if fork.joins {
                    "joining a network road"
                } else {
                    "a dead end"
                }
            );
            let target = Vec3::new(closure.pos.x, closure.height + 1.0, closure.pos.y);
            println!(
                "    from above: --seed {seed} {}",
                spawn_at_command(&terrain, closure.pos)
            );
            println!(
                "    see the closure: --seed {seed} {}",
                approach(&terrain, start.pos, target, 25.0)
            );
            // Close up, from the circuit side of the barrier.
            let back = &fork.sections[fork.closure.saturating_sub(6)];
            let eye = Vec3::new(
                back.pos.x,
                terrain.height(back.pos.x, back.pos.y) + 1.8,
                back.pos.y,
            );
            let look = target - eye;
            println!(
                "    close up: --seed {seed} --spawn-at {:.0},{:.1},{:.0},{:.0},{:.0}",
                eye.x,
                eye.y,
                eye.z,
                look.z.atan2(look.x).to_degrees(),
                (look.y / look.length()).asin().to_degrees()
            );
            joined += usize::from(fork.joins);
        }
        for feature in terrain.circuit_features() {
            let zone = &feature.zone;
            let middle = zone.world(Vec2::new(
                (zone.u.0 + zone.u.1) * 0.5,
                (zone.w.0 + zone.w.1) * 0.5,
            ));
            let entry = zone.world(Vec2::new(zone.u.0, 0.0));
            println!(
                "  {}: {:.0} m of climb or drop, {} hairpins",
                feature.kind.label(),
                feature.height,
                feature.hairpins
            );
            println!(
                "    from above: --seed {seed} {}",
                spawn_at_command(&terrain, middle)
            );
            let target = Vec3::new(middle.x, terrain.height(middle.x, middle.y) + 3.0, middle.y);
            println!(
                "    drive in: --seed {seed} {}",
                approach(&terrain, entry, target, 80.0)
            );
            features += 1;
        }
        caves += usize::from(
            terrain
                .circuit_features()
                .iter()
                .any(|f| f.kind == crate::world::circuit::features::Kind::Cave),
        );
        for cave in structures.tunnels().filter_map(|t| t.cave.as_ref()) {
            *lights.entry(cave.light).or_insert(0) += 1;
        }
        tunnels += structures.tunnels().count();
        bridges += structures.bridges().count();
        jumps += structures.jumps().count();
        crossings += structures.overpasses().count();
        eights += usize::from(crate::world::circuit::figure_eight::chosen(
            seed,
            terrain.generation(),
        ));
        forks += structures.forks.len();
        closed_streets += structures.closed_streets.len();
        seeds_with[0] += usize::from(structures.tunnels().count() > 0);
        seeds_with[1] += usize::from(structures.bridges().count() > 0);
        seeds_with[2] += usize::from(!structures.forks.is_empty());
    }
    if count > 1 {
        println!(
            "{count} seeds: {tunnels} tunnels (on {} seeds), {bridges} bridges (on {}), {jumps} jumps, {crossings} crossings, {forks} forks (on {}, {joined} joining a road)",
            seeds_with[0], seeds_with[1], seeds_with[2]
        );
        println!("{features} set pieces, {closed_streets} closed town streets");
        println!("{eights} seeds drew a figure eight; {crossings} built one");
        let tally = |map: &dyn Fn() -> Vec<String>| map().join(", ");
        println!(
            "caves on {caves} seeds; tunnels by look: {}; rock lit by {}",
            tally(&|| styles
                .iter()
                .map(|(k, n)| format!("{n} {}", k.label()))
                .collect()),
            tally(&|| lights
                .iter()
                .map(|(k, n)| format!("{n} {}", k.label()))
                .collect())
        );
    }
}

/// A `--spawn-at` argument from the middle of a cave's road at `from` along
/// it, looking along it to `to`, from a little over a car's roof.
fn cave_view(cave: &Bore, from: f32, to: f32) -> String {
    cave_look(cave, Vec3::new(from, 0.0, 3.5), Vec3::new(to, 0.0, 3.0))
}

/// A `--spawn-at` argument from `eye` looking at `at`, both `(s, l, y)` in
/// the cave's own frame.
fn cave_look(cave: &Bore, eye: Vec3, at: Vec3) -> String {
    look_from(
        cave.frames.world(eye.x, eye.y, eye.z),
        cave.frames.world(at.x, at.y, at.z),
    )
}

/// A `--spawn-at` argument with the eye at `eye`, looking at `at`.
fn look_from(eye: Vec3, at: Vec3) -> String {
    let look = at - eye;
    format!(
        "--spawn-at {:.0},{:.1},{:.0},{:.0},{:.0}",
        eye.x,
        eye.y,
        eye.z,
        look.z.atan2(look.x).to_degrees(),
        (look.y / look.length()).asin().to_degrees()
    )
}

/// Where to see a crossing from: under the deck on the lower road, and
/// driving in on each stretch.
fn crossing_commands(terrain: &Terrain, seed: u64, deck: &crate::world::structures::Structure) {
    let Some(under) = terrain.structures().underpasses().next() else {
        return;
    };
    let mid = &deck.sections[deck.sections.len() / 2];
    let soffit = Vec3::new(mid.pos.x, mid.height - 2.0, mid.pos.y);
    // The lower road, a little way out from under the deck.
    let n = under.sections.len();
    let (out, centre) = (&under.sections[n / 2 - 18], &under.sections[n / 2]);
    let eye = Vec3::new(out.pos.x, out.height + 1.8, out.pos.y);
    println!("    from below: --seed {seed} {}", look_from(eye, soffit));
    // On the lower road just short of the deck, looking on under it: the
    // road beside the lower one may be in a cutting, so stay on it.
    let (near, beyond) = (&under.sections[n / 2 - 4], &under.sections[n / 2 + 14]);
    let eye = Vec3::new(near.pos.x, centre.height + 1.5, near.pos.y);
    println!(
        "    under the deck: --seed {seed} {}",
        look_from(
            eye,
            Vec3::new(beyond.pos.x, centre.height + 3.0, beyond.pos.y)
        )
    );
    let ahead = &under.sections[n / 2 + 10];
    let eye = Vec3::new(
        under.sections[0].pos.x,
        under.sections[0].height + 3.0,
        under.sections[0].pos.y,
    );
    println!(
        "    drive in below: --seed {seed} {}",
        look_from(eye, Vec3::new(ahead.pos.x, ahead.height + 1.0, ahead.pos.y))
    );
}
