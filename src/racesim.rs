//! `--race-sim`: drives the road race with the autopilot, headless, on a run
//! of seeds, and reports how well the track drives - lap time, how much of it
//! was spent off the carriageway, how often the car had to be rescued.
//!
//! The autopilot is the stand-in for a player here: a track it cannot get
//! round cleanly is a track a person will not enjoy either.

use macroquad::prelude::*;

use crate::config::PHYSICS_DT;
use crate::course::{Course, Mode};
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
}

pub fn drive(terrain: &Terrain, seed: u64, limit: f32) -> Option<LapReport> {
    let tuning = Tuning::default();
    let mut course = Course::generate_for(Mode::Road, seed, terrain);
    if course.mode != Mode::Road {
        return None;
    }
    let route = course.route.as_ref()?;
    let length = route.length();
    let mut vehicle = Vehicle::new(course.start, course.start_heading);
    let mut s = course.start_s;
    let mut recoveries = 0;
    let mut clock = 0.0;
    let mut off = 0.0;
    let mut worst = (0.0f32, Vec2::ZERO);
    let mut speed_sum = 0.0;
    let mut steps = 0usize;
    while clock < limit && !course.finished() {
        let controls = crate::autopilot(&vehicle, &course, terrain);
        vehicle.step(terrain, &tuning, controls, PHYSICS_DT);
        if vehicle.recovered {
            recoveries += 1;
        }
        clock += PHYSICS_DT;
        course.update(vehicle.pos, clock);
        let pos = Vec2::new(vehicle.pos.x, vehicle.pos.z);
        let route = course.route.as_ref().unwrap();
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
    Some(LapReport {
        length,
        taken: course.next,
        total: course.flags.len(),
        clock,
        recoveries,
        off_road: off / clock.max(1e-3),
        worst_offset: worst.0,
        worst_offset_at: worst.1,
        average_speed: speed_sum / steps.max(1) as f32,
    })
}

pub fn run(first_seed: u64, count: u64) {
    println!("race-sim: {count} seeds from {first_seed}");
    let mut finished = 0;
    for seed in first_seed..first_seed + count {
        let terrain = Terrain::new(seed);
        match drive(&terrain, seed, 400.0) {
            None => println!("seed {seed:>6}: no road race"),
            Some(r) => {
                if r.taken == r.total {
                    finished += 1;
                }
                println!(
                    "seed {seed:>6}: {:>5.0} m  {}/{} cp  {:>5.1} s  avg {:>4.1} m/s  off-road {:>4.1}%  worst {:>5.1} m at ({:.0},{:.0})  rescues {}",
                    r.length,
                    r.taken,
                    r.total,
                    r.clock,
                    r.average_speed,
                    r.off_road * 100.0,
                    r.worst_offset,
                    r.worst_offset_at.x,
                    r.worst_offset_at.y,
                    r.recoveries
                );
            }
        }
    }
    println!("finished {finished}/{count}");
}
