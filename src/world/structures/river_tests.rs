//! Tests for where the circuit crosses a river: always a bridge or a jump.

use macroquad::math::Vec3;

use super::*;
use crate::config::PHYSICS_DT;

use crate::tuning::Tuning;
use crate::vehicle::{heading_towards, Controls, Vehicle};

/// Seeds whose circuits cross rivers, both ways: seed 2 jumps one.
const SEEDS: [u64; 4] = [2, 12, 13, 19];

/// Every point of the circuit over a river's water is on a bridge or a jump:
/// a fill there would dam the river.
#[test]
fn every_river_crossing_is_a_bridge_or_a_jump() {
    for seed in SEEDS {
        let terrain = Terrain::new(seed);
        let circuit = terrain.race_circuit().expect("a circuit");
        let mut crossings = 0;
        for pair in circuit.windows(2) {
            for k in 0..4 {
                let p = pair[0].lerp(pair[1], k as f32 / 4.0);
                let Some(river) = terrain.watercourses().at(p, 0.0) else {
                    continue;
                };
                if terrain.natural_height(p.x, p.y) > river.surface - 0.2 {
                    continue;
                }
                crossings += 1;
                let carried = terrain.structures().list.iter().any(|s| {
                    s.locate(p)
                        .is_some_and(|at| at.s >= -1.0 && at.s <= s.length() + 1.0)
                });
                assert!(carried, "seed {seed}: the circuit fills the river at {p:?}");
            }
        }
        assert!(crossings > 0, "seed {seed} crosses no river");
    }
}

/// A jump leaves its gap open: the ground under it is the river's, with
/// the water still over it, while the lip stands over the road leading up.
#[test]
fn a_jump_leaves_the_river_open() {
    let terrain = Terrain::new(2);
    let jump = terrain
        .structures()
        .jumps()
        .next()
        .expect("seed 2 has a jump");
    let mid = &jump.sections[jump.sections.len() / 2];
    let ground = terrain.height(mid.pos.x, mid.pos.y);
    assert!(
        (ground - terrain.natural_height(mid.pos.x, mid.pos.y)).abs() < 0.01,
        "the gap is stamped"
    );
    assert!(
        terrain.is_underwater(mid.pos.x, mid.pos.y),
        "the river under the gap is dry"
    );
    let lip = &jump.sections[0];
    let before = &jump.approaches[0][jump.approaches[0].len() - 1];
    assert!(
        lip.height > before.height + 0.8,
        "the lip at {:.2} hardly rises over the road at {:.2}",
        lip.height,
        before.height
    );
}

/// Drives the first jump of `seed`'s circuit from `back` metres of road
/// before its lip, starting at `speed`, flat out and steered along the road
/// for `seconds`: whether it flew over the gap, whether it got wet, and
/// whether it came down on its wheels and drove on.
fn drive_at_jump(seed: u64, back: f32, speed: f32, seconds: f32) -> (bool, bool, bool) {
    let terrain = Terrain::new(seed);
    let jump = terrain.structures().jumps().next().expect("a jump");
    let lip = &jump.sections[0];
    let stations = terrain.race_circuit().expect("a circuit");
    let n = stations.len() - 1;
    let nearest = |p: Vec2| {
        (0..n)
            .min_by(|&a, &b| stations[a].distance(p).total_cmp(&stations[b].distance(p)))
            .unwrap_or(0)
    };
    let mut start = nearest(lip.pos);
    let mut run = 0.0;
    while run < back {
        let prev = (start + n - 1) % n;
        run += stations[start].distance(stations[prev]);
        start = prev;
    }
    let from = stations[start];
    let along = (stations[(start + 1) % n] - from).normalize();
    let tuning = Tuning::default();
    let mut vehicle = Vehicle::new(
        Vec3::new(from.x, terrain.height(from.x, from.y) + 0.8, from.y),
        heading_towards(along.x, along.y),
    );
    vehicle.vel = Vec3::new(along.x, 0.0, along.y) * speed;
    let (mut flew, mut wet, mut landed) = (false, false, false);
    for _ in 0..(seconds / PHYSICS_DT) as usize {
        let p = Vec2::new(vehicle.pos.x, vehicle.pos.z);
        // Aim at the road a few stations ahead, as the autopilot would.
        let target = stations[(nearest(p) + 4) % n];
        let facing = Vec2::new(vehicle.forward().x, vehicle.forward().z);
        let desired = (target - p).normalize_or_zero();
        let error = (facing.x * desired.y - facing.y * desired.x)
            .atan2(facing.x * desired.x + facing.y * desired.y);
        let controls = Controls {
            throttle: 1.0,
            steer: (error * 2.0).clamp(-1.0, 1.0),
            ..Controls::default()
        };
        vehicle.step(&terrain, &tuning, controls, PHYSICS_DT);
        let p = Vec2::new(vehicle.pos.x, vehicle.pos.z);
        if jump.footprint(p).is_some() && vehicle.airborne() {
            flew = true;
        }
        wet |= vehicle.submersion > 0.0 || vehicle.wheels.iter().any(|w| w.in_water);
        // On its wheels on the far side, still driving.
        landed |= !wet
            && vehicle.grounded_wheels() >= 3
            && vehicle.speed() > 8.0
            && jump
                .locate(p)
                .is_some_and(|at| at.s > jump.length() + 4.0 && at.lateral.abs() < HALF_WIDTH);
    }
    (flew, wet, landed)
}

/// Driven down the circuit at the jump at racing pace, flat out and steered
/// along the road, a buggy flies its gap and lands on the far ramp without
/// touching the water.
#[test]
fn a_buggy_at_speed_clears_a_jump() {
    let (flew, wet, landed) = drive_at_jump(2, 60.0, 24.0, 4.0);
    assert!(flew, "the buggy never left the ground over the gap");
    assert!(!wet, "the buggy landed in the river");
    assert!(landed, "the buggy did not drive on from the landing");
}

/// Not an assertion: how slow a car can arrive and still clear each jump.
/// `cargo test --release jump_speed_sweep -- --ignored --nocapture`
#[test]
#[ignore]
fn jump_speed_sweep() {
    for seed in [2, 12, 13] {
        for speed in [8.0, 12.0, 14.0, 16.0, 18.0, 20.0] {
            println!(
                "seed {seed} at {speed} m/s from 40 m: {:?}",
                drive_at_jump(seed, 40.0, speed, 5.0)
            );
        }
        for back in [20.0, 30.0, 45.0, 60.0, 80.0] {
            println!(
                "seed {seed} standing {back} m back: {:?}",
                drive_at_jump(seed, back, 0.0, 9.0)
            );
        }
    }
}

/// A buggy dropped mid-stream in a seed's widest river, driven at its bank,
/// ends up out of the water - driving out, or fished out onto dry ground,
/// never put back in.
#[test]
fn a_buggy_in_a_river_gets_out() {
    let terrain = Terrain::new(35);
    let rivers = &terrain.watercourses().rivers;
    let (point, flow) = rivers
        .iter()
        .flat_map(|r| r.points.windows(2))
        .filter(|w| w[0].surface > crate::config::WATER_LEVEL + 1.0)
        .max_by(|a, b| a[0].half_width.total_cmp(&b[0].half_width))
        .map(|w| (w[0], (w[1].pos - w[0].pos).normalize()))
        .expect("a river");
    assert!(point.half_width > 6.0, "only a brook: {point:?}");
    let bank = Vec2::new(-flow.y, flow.x);
    let mut vehicle = Vehicle::new(
        Vec3::new(point.pos.x, point.surface + 0.5, point.pos.y),
        heading_towards(bank.x, bank.y),
    );
    let tuning = Tuning::default();
    let throttle = Controls {
        throttle: 1.0,
        ..Controls::default()
    };
    for _ in 0..(20.0 / PHYSICS_DT) as usize {
        vehicle.step(&terrain, &tuning, throttle, PHYSICS_DT);
    }
    let p = Vec2::new(vehicle.pos.x, vehicle.pos.z);
    assert!(
        terrain.watercourses().at(p, 0.0).is_none() && vehicle.submersion == 0.0,
        "still in the river at {p:?}, {:.1} m from where it went in",
        p.distance(point.pos)
    );
}

/// A car that falls short of a jump is put back on the road far enough
/// before its lip to clear it from a standing start, and no checkpoint
/// stands over the jump for a flying car to miss.
#[test]
fn a_car_short_of_a_jump_is_put_back_with_room_to_clear_it() {
    let terrain = Terrain::new(2);
    let course = crate::course::Course::generate(&terrain);
    let jump = terrain
        .structures()
        .jumps()
        .next()
        .expect("seed 2 has a jump");
    let lip = jump.sections[0].pos;
    let gap = jump.sections[jump.sections.len() / 2].pos;
    let s_lip = course.route.nearest(lip, 0.0, course.route.length());
    let next = course
        .flags
        .iter()
        .position(|f| f.route_s > s_lip)
        .expect("a checkpoint after the jump");
    let (spot, _) = course.track_spot(gap, next).expect("a spot");
    let s_spot = course.route.nearest(spot, s_lip - 200.0, s_lip + 50.0);
    assert!(
        s_lip - s_spot >= crate::config::JUMP_RUN_UP - 1.0,
        "put back {:.1} m before the lip",
        s_lip - s_spot
    );
    for flag in &course.flags {
        let at = Vec2::new(flag.pos.x, flag.pos.z);
        assert!(
            jump.locate(at)
                .is_none_or(|at| at.s < -16.0 || at.s > jump.length() + 10.0),
            "a checkpoint over the jump"
        );
    }
}

/// Not run by default (it builds 24 worlds): the river crossing invariants
/// over seeds 1-24. `cargo test --release river_crossings_on_many_seeds --
/// --ignored --nocapture`
#[test]
#[ignore]
fn river_crossings_on_many_seeds() {
    let mut problems = Vec::new();
    for seed in 1..=24u64 {
        let terrain = Terrain::new(seed);
        let structures = terrain.structures();
        for s in &structures.list {
            if s.start < 150.0 {
                problems.push(format!(
                    "seed {seed}: {:?} on the grid at {:.0} m",
                    s.kind, s.start
                ));
            }
            if s.is_bridge() {
                for section in &s.sections {
                    let Some(river) = terrain.watercourses().at(section.pos, 0.0) else {
                        continue;
                    };
                    let clear = section.height - DECK_DEPTH - river.surface;
                    if clear < 0.5 {
                        problems.push(format!(
                            "seed {seed}: a deck {clear:.2} m over a river at {:?}",
                            section.pos
                        ));
                        break;
                    }
                }
            }
        }
        for town in terrain.towns() {
            for building in &town.buildings {
                if terrain.near_river(building.centre, building.half.x.min(building.half.y)) {
                    problems.push(format!(
                        "seed {seed}: a building on a river at {:?}",
                        building.centre
                    ));
                }
            }
        }
        let Some(circuit) = terrain.race_circuit() else {
            continue;
        };
        for p in circuit {
            let Some(river) = terrain.watercourses().at(*p, 0.0) else {
                continue;
            };
            if terrain.natural_height(p.x, p.y) > river.surface - 0.2 {
                continue;
            }
            let carried = structures.list.iter().any(|s| {
                s.locate(*p)
                    .is_some_and(|at| at.s >= -1.0 && at.s <= s.length() + 1.0)
            });
            if !carried {
                problems.push(format!("seed {seed}: the circuit fills a river at {p:?}"));
            }
        }
    }
    for p in &problems {
        println!("{p}");
    }
    assert!(problems.is_empty(), "{} problems", problems.len());
}

/// The whole run-up to a jump counts as before it, not just the last few
/// metres near the gap, and road well before it does not.
#[test]
fn the_run_up_to_a_jump_is_known_all_the_way_back() {
    let terrain = Terrain::new(2);
    let structures = terrain.structures();
    let jump = structures.jumps().next().expect("seed 2 has a jump");
    let stations = terrain.race_circuit().expect("a circuit");
    let n = stations.len() - 1;
    let lip = jump.sections[0].pos;
    let mut k = (0..n)
        .min_by(|&a, &b| {
            stations[a]
                .distance(lip)
                .total_cmp(&stations[b].distance(lip))
        })
        .unwrap();
    let mut back = 0.0;
    let mut seen = Vec::new();
    while back < 90.0 {
        let prev = (k + n - 1) % n;
        back += stations[k].distance(stations[prev]);
        k = prev;
        seen.push((back, structures.before_jump(stations[k], 60.0)));
    }
    for (back, before) in seen {
        if back < 55.0 {
            assert!(before, "{back:.0} m before the lip is not on the run-up");
        } else if back > 75.0 {
            assert!(!before, "{back:.0} m before the lip is on the run-up");
        }
    }
}
