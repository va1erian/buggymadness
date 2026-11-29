//! Headless handling benchmark.
//!
//! Runs a fleet of autopilot buggies on different seeds, in parallel, with no
//! window, and reports how much of the time they spend the right way up.
//!
//! "The buggy crashes too easily" is a real complaint but a hard one to act on:
//! any single run is dominated by whichever hill you happened to hit. This turns
//! it into a number. The simulation is deterministic and independent of frame
//! rate, so the same fleet on the same seeds always produces the same figures,
//! and a tuning change can be judged by whether they move.

use std::thread;

use crate::config::PHYSICS_DT;
use crate::course::Course;
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::vehicle::Vehicle;

/// Attitude at which the buggy counts as having crashed, as `up.y`. Roughly
/// 60 degrees of lean - past the point of recovering on the throttle.
const CRASH_ATTITUDE: f32 = 0.5;
/// Attitude it has to regain to count as recovered, hysteresis so a single
/// wobble across the threshold is not counted as several crashes.
const RECOVERED_ATTITUDE: f32 = 0.85;

struct Outcome {
    seed: u64,
    crashes: u32,
    /// Automatic recoveries: rolled onto the roof, wedged, or drowned.
    recoveries: u32,
    /// Longest unbroken stretch the right way up, in seconds.
    longest_clean: f32,
    /// Fraction of the run spent upright.
    upright: f32,
    flags: usize,
    /// Ground covered, in metres.
    distance: f32,
    /// Fraction of the run spent significantly underwater - the thing the
    /// autopilot's water avoidance is meant to drive towards zero.
    wet: f32,
}

/// Runs `count` buggies for `seconds` of simulated time each and prints the
/// results. Seeds are consecutive from `first_seed` so a run is reproducible.
pub fn run(first_seed: u64, count: usize, seconds: f32) {
    println!(
        "fleet of {count} buggies, {seconds:.0}s each, seeds {first_seed}..{}",
        first_seed + count as u64 - 1
    );

    let tuning = Tuning::load();
    let outcomes: Vec<Outcome> = thread::scope(|scope| {
        let handles: Vec<_> = (0..count)
            .map(|index| {
                let tuning = &tuning;
                scope.spawn(move || drive(first_seed + index as u64, seconds, tuning))
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });

    println!();
    println!("  seed   crashes  recover  longest   upright   flags   distance     wet");
    for outcome in &outcomes {
        println!(
            "  {:<6} {:>7} {:>8} {:>7.1}s {:>8.1}% {:>7} {:>9.0}m {:>6.1}%",
            outcome.seed,
            outcome.crashes,
            outcome.recoveries,
            outcome.longest_clean,
            outcome.upright * 100.0,
            outcome.flags,
            outcome.distance,
            outcome.wet * 100.0,
        );
    }

    let fleet = outcomes.len().max(1) as f32;
    let crashes: u32 = outcomes.iter().map(|o| o.crashes).sum();
    let mean_upright = outcomes.iter().map(|o| o.upright).sum::<f32>() / fleet;
    let mean_longest = outcomes.iter().map(|o| o.longest_clean).sum::<f32>() / fleet;
    let distance: f32 = outcomes.iter().map(|o| o.distance).sum();
    let mean_wet = outcomes.iter().map(|o| o.wet).sum::<f32>() / fleet;

    // Mean time between crashes over the whole fleet, which is the single
    // number worth watching: how long a buggy lasts before it goes over.
    let total_time = seconds * fleet;
    let between = if crashes > 0 {
        total_time / crashes as f32
    } else {
        total_time
    };

    println!();
    println!("  mean time between crashes  {between:>7.1}s");
    println!("  mean longest clean run     {mean_longest:>7.1}s");
    println!(
        "  mean time upright          {:>7.1}%",
        mean_upright * 100.0
    );
    println!("  crashes across the fleet   {crashes:>7}");
    println!("  mean time in water         {:>7.1}%", mean_wet * 100.0);
    println!("  distance across the fleet  {distance:>7.0}m");
}

/// Drives one buggy for `seconds` and reports how it got on.
fn drive(seed: u64, seconds: f32, tuning: &Tuning) -> Outcome {
    let terrain = Terrain::new(seed);
    let mut course = Course::generate(&terrain);
    let mut vehicle = Vehicle::new(course.start, course.start_heading);

    let mut crashed = false;
    let mut crashes = 0;
    let mut recoveries = 0;
    let mut upright_time = 0.0;
    let mut longest_clean: f32 = 0.0;
    let mut clean_since = 0.0;
    let mut distance = 0.0;
    let mut wet_time = 0.0;
    let mut previous = vehicle.pos;

    let steps = (seconds / PHYSICS_DT) as u32;
    for step in 0..steps {
        let elapsed = step as f32 * PHYSICS_DT;
        let controls = crate::autopilot(&vehicle, &course, &terrain);
        vehicle.step(&terrain, tuning, controls, PHYSICS_DT);

        distance += (vehicle.pos - previous).length();
        previous = vehicle.pos;

        if vehicle.recovered {
            recoveries += 1;
        }
        if vehicle.submersion > 0.5 {
            wet_time += PHYSICS_DT;
        }

        let attitude = vehicle.up().y;
        if !crashed && attitude < CRASH_ATTITUDE {
            crashed = true;
            crashes += 1;
            longest_clean = longest_clean.max(elapsed - clean_since);
        } else if crashed && attitude > RECOVERED_ATTITUDE {
            crashed = false;
            clean_since = elapsed;
        }
        if !crashed {
            upright_time += PHYSICS_DT;
        }

        // Keep the course moving, so the autopilot has somewhere to aim rather
        // than circling a checkpoint it has already reached: a finished lap
        // starts again from the line it just crossed.
        course.update(vehicle.pos, elapsed);
        if course.finished() {
            course = Course::generate(&terrain);
        }
    }

    longest_clean = longest_clean.max(seconds - clean_since);

    Outcome {
        seed,
        crashes,
        recoveries,
        longest_clean,
        upright: upright_time / seconds,
        flags: course.next,
        distance,
        wet: wet_time / seconds,
    }
}
