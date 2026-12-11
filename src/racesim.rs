//! `--race-sim`: drives the road race with the autopilot, headless, on a run
//! of seeds, and reports how well the track drives - lap time, how much of it
//! was spent off the carriageway, how often the car had to be rescued.
//!
//! The autopilot is the stand-in for a player here: a track it cannot get
//! round cleanly is a track a person will not enjoy either.

use macroquad::prelude::*;

use crate::config::PHYSICS_DT;
use crate::course::Course;
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::vehicle::Vehicle;

/// What one autopilot lap measured.
pub struct LapReport {
    pub length: f32,
    pub taken: usize,
    pub total: usize,
    pub clock: f32,
    pub recoveries: usize,
    /// Fraction of the time spent more than the road's half-width from the
    /// centreline.
    pub off_road: f32,
    pub worst_offset: f32,
    pub worst_offset_at: Vec2,
    pub average_speed: f32,
    /// Steepest grade along the centreline over any 8 m, and where.
    pub max_grade: f32,
    pub max_grade_at: Vec2,
}

/// The steepest the stamped road climbs or falls over any `span` metres of
/// centreline, and where: what the driver actually feels, after the profile
/// has been relaxed, splined, stamped and read back through the overlay.
/// Over a jump - its gap, and the ramps' drops into it - the car is in the
/// air, so nothing there counts.
pub fn steepest(terrain: &Terrain, route: &crate::route::Route, span: f32) -> (f32, Vec2) {
    let mut worst = (0.0f32, Vec2::ZERO);
    let mut s = 0.0;
    let airborne = |p: Vec2| {
        terrain.structures().jumps().any(|j| {
            j.locate(p)
                .is_some_and(|at| at.s > -span && at.s < j.length() + span)
        })
    };
    while s < route.length() {
        let ((a, da), (b, db)) = (route.at(s), route.at(s + span));
        if airborne(a) || airborne(b) {
            s += 2.0;
            continue;
        }
        // On the stretch being driven, where the lap passes over itself.
        let grade = (terrain.road_height(b, db) - terrain.road_height(a, da)).abs()
            / a.distance(b).max(1e-3);
        if grade > worst.0 {
            worst = (grade, a);
        }
        s += 2.0;
    }
    worst
}

pub fn drive(terrain: &Terrain, limit: f32, pace: crate::Pace) -> LapReport {
    let tuning = Tuning::default();
    let mut course = Course::generate(terrain);
    let length = course.route.length();
    let mut vehicle = Vehicle::new(course.start, course.start_heading);
    let mut s = course.start_s;
    let mut recoveries = 0;
    let mut clock = 0.0;
    let mut off = 0.0;
    let mut worst = (0.0f32, Vec2::ZERO);
    let mut speed_sum = 0.0;
    let mut steps = 0usize;
    while clock < limit && !course.finished() {
        vehicle.respawn_at =
            course.track_spot(Vec2::new(vehicle.pos.x, vehicle.pos.z), course.next);
        let controls = crate::autopilot_towards(&vehicle, &course, terrain, course.next, pace, &[]);
        vehicle.step(terrain, &tuning, controls, PHYSICS_DT);
        if vehicle.recovered {
            recoveries += 1;
        }
        clock += PHYSICS_DT;
        course.update(vehicle.pos, clock);
        let pos = Vec2::new(vehicle.pos.x, vehicle.pos.z);
        let route = &course.route;
        s = route.nearest(pos, s - 20.0, s + 40.0);
        let offset = route.at(s).0.distance(pos);
        if offset > crate::world::roads::GRADED.half_width {
            off += PHYSICS_DT;
        }
        if offset > worst.0 {
            worst = (offset, pos);
        }
        speed_sum += vehicle.speed();
        steps += 1;
    }
    LapReport {
        length,
        taken: course.next,
        total: course.flags.len(),
        clock,
        recoveries,
        off_road: off / clock.max(1e-3),
        worst_offset: worst.0,
        worst_offset_at: worst.1,
        average_speed: speed_sum / steps.max(1) as f32,
        max_grade: steepest(terrain, &course.route, 8.0).0,
        max_grade_at: steepest(terrain, &course.route, 8.0).1,
    }
}

pub fn run(first_seed: u64, count: u64) {
    println!("race-sim: {count} seeds from {first_seed}");
    let mut finished = 0;
    for seed in first_seed..first_seed + count {
        let terrain = Terrain::new(seed);
        let env = |name: &str, default: f32| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        let base = crate::Pace::default();
        let pace = crate::Pace {
            corner: env("AI_CORNER", base.corner),
            braking: env("AI_BRAKING", base.braking),
            lane: env("AI_LANE", base.lane),
        };
        let r = drive(&terrain, 400.0, pace);
        if r.taken == r.total {
            finished += 1;
        }
        println!(
                    "seed {seed:>6}: {:>5.0} m  {}/{} cp  {:>5.1} s  avg {:>4.1} m/s  off-road {:>4.1}%  worst {:>5.1} m at ({:.0},{:.0})  rescues {}  grade {:.1}% at ({:.0},{:.0})",
                    r.length,
                    r.taken,
                    r.total,
                    r.clock,
                    r.average_speed,
                    r.off_road * 100.0,
                    r.worst_offset,
                    r.worst_offset_at.x,
                    r.worst_offset_at.y,
                    r.recoveries,
                    r.max_grade * 100.0,
                    r.max_grade_at.x,
                    r.max_grade_at.y
                );
    }
    println!("finished {finished}/{count}");
}

/// A whole field round one lap: the autopilot at the default pace from pole,
/// and `cpus` CPU drivers on the grid behind with their own paces, all seeing
/// each other and knocking into each other as in the game. Prints each car's
/// finishing time, rescues and time off the road.
pub fn field(seed: u64, cpus: usize) {
    let terrain = Terrain::new(seed);
    let tuning = Tuning::default();
    let course = Course::generate(&terrain);
    let route = &course.route;
    struct Car {
        vehicle: Vehicle,
        next: usize,
        pace: crate::Pace,
        finished: Option<f32>,
        rescues: usize,
        off: f32,
        s: f32,
    }
    let mut cars: Vec<Car> =
        std::iter::once((course.start, course.start_heading, crate::Pace::default()))
            .chain((0..cpus).map(|i| {
                let (pos, heading) = course.grid_slot(&terrain, i);
                (pos, heading, crate::cpu_pace(seed, i))
            }))
            .map(|(pos, heading, pace)| Car {
                vehicle: Vehicle::new(pos, heading),
                next: 0,
                pace,
                finished: None,
                rescues: 0,
                off: 0.0,
                s: course.start_s,
            })
            .collect();
    let mut clock = 0.0;
    let mut contacts = 0usize;
    let mut hardest: f32 = 0.0;
    while clock < 400.0 && cars.iter().any(|c| c.finished.is_none()) {
        let field: Vec<(Vec3, Vec3)> = cars
            .iter()
            .map(|c| (c.vehicle.pos, c.vehicle.vel))
            .collect();
        for (i, car) in cars.iter_mut().enumerate() {
            let traffic: Vec<(Vec3, Vec3)> = field
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, &f)| f)
                .collect();
            car.vehicle.respawn_at =
                course.track_spot(Vec2::new(car.vehicle.pos.x, car.vehicle.pos.z), car.next);
            let (hunting, pace) = crate::cool_down(&course, car.next, car.pace);
            let controls =
                crate::autopilot_towards(&car.vehicle, &course, &terrain, hunting, pace, &traffic);
            let before = car.vehicle.pos;
            car.vehicle.step(&terrain, &tuning, controls, PHYSICS_DT);
            if car.vehicle.recovered {
                car.rescues += 1;
                if std::env::var("RESCUE_LOG").is_ok() {
                    println!(
                        "    car {i} rescued at {clock:.1} s from ({:.0}, {:.1}, {:.0}), checkpoint {}",
                        before.x, before.y, before.z, car.next
                    );
                }
            }
            if course.reached(hunting, car.vehicle.pos) {
                car.next += 1;
                if car.next == course.flags.len() && car.finished.is_none() {
                    car.finished = Some(clock);
                }
            }
            let pos = Vec2::new(car.vehicle.pos.x, car.vehicle.pos.z);
            car.s = route.nearest(pos, car.s - 20.0, car.s + 40.0);
            if car.finished.is_none()
                && route.at(car.s).0.distance(pos) > crate::world::roads::GRADED.half_width
            {
                car.off += PHYSICS_DT;
            }
        }
        let before: Vec<Vec3> = cars.iter().map(|c| c.vehicle.vel).collect();
        let mut refs: Vec<&mut Vehicle> = cars.iter_mut().map(|c| &mut c.vehicle).collect();
        crate::collide_cars(&mut refs);
        let knock = cars
            .iter()
            .zip(&before)
            .map(|(c, v)| (c.vehicle.vel - *v).length())
            .fold(0.0, f32::max);
        if knock > 0.0 {
            contacts += 1;
            hardest = hardest.max(knock);
        }
        clock += PHYSICS_DT;
    }
    println!(
        "seed {seed}: field of {} on {:.0} m, {contacts} contact steps, hardest knock {hardest:.1} m/s",
        cars.len(),
        route.length()
    );
    for (i, car) in cars.iter().enumerate() {
        println!(
            "  car {i} (corner {:.1}, lane {:+.1}): {}  rescues {}  off-road {:.1} s",
            car.pace.corner,
            car.pace.lane,
            car.finished
                .map(|t| format!("{t:.1} s"))
                .unwrap_or_else(|| format!("DNF at checkpoint {}", car.next)),
            car.rescues,
            car.off
        );
    }
}
