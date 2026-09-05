//! Course layout and race timing.
//!
//! A course is a ring of flags laid out from the world seed, so the same seed
//! always gives the same circuit on the same terrain. Flags must be taken in
//! order; each one lights up a beacon you can see from a long way off.

use macroquad::math::{Vec2, Vec3};

use crate::config::{FLAG_PICKUP_HEIGHT, FLAG_PICKUP_RADIUS, WATER_LEVEL};
use crate::noise::Rng;
use crate::terrain::Terrain;

pub struct Flag {
    /// Base of the flagpole, sitting on the ground.
    pub pos: Vec3,
    /// Time on the clock when this flag was taken, if it has been.
    pub split: Option<f32>,
}

pub struct Course {
    pub flags: Vec<Flag>,
    /// Index of the flag currently being hunted.
    pub next: usize,
    /// Where the buggy starts, and which way it faces.
    pub start: Vec3,
    pub start_heading: f32,
}

/// What happened to the race this frame.
#[derive(Clone, Copy, PartialEq)]
pub enum Progress {
    None,
    FlagTaken,
    Finished,
}

impl Course {
    /// Lays out a circuit for `seed` on `terrain`.
    ///
    /// Flags are spaced around a jittered ring so the route always comes back to
    /// where it started, then each one is nudged to a spot that is out of the
    /// water and not on a cliff face - a flag you cannot stop at is no fun.
    pub fn generate(seed: u64, terrain: &Terrain) -> Self {
        let mut rng = Rng::new(seed ^ 0x00C0_1152);
        let count = 8 + (rng.next_u64() % 5) as usize;
        let mean_radius = rng.range(150.0, 240.0);
        let phase = rng.range(0.0, std::f32::consts::TAU);

        let mut flags = Vec::with_capacity(count);
        for i in 0..count {
            let even = i as f32 / count as f32 * std::f32::consts::TAU;
            // Jitter stays inside half a segment so the ring never doubles back
            // on itself and the route reads as a loop.
            let angle = phase + even + rng.range(-0.4, 0.4) * std::f32::consts::TAU / count as f32;
            let radius = mean_radius * rng.range(0.72, 1.3);
            let ideal = Vec2::new(angle.sin() * radius, angle.cos() * radius);
            flags.push(Flag {
                pos: place_flag(terrain, ideal, &mut rng),
                split: None,
            });
        }

        // Start just short of the first flag, facing it, on drivable ground.
        let first = flags[0].pos;
        let inward = -Vec2::new(first.x, first.z).normalize_or_zero();
        let start_xz = Vec2::new(first.x, first.z) + inward * 45.0;
        let start = place_start(terrain, start_xz, &mut rng);
        let to_first = Vec2::new(first.x - start.x, first.z - start.z);

        Self {
            flags,
            next: 0,
            start: start + Vec3::Y * 1.1,
            start_heading: crate::vehicle::heading_towards(to_first.x, to_first.y),
        }
    }

    pub fn finished(&self) -> bool {
        self.next >= self.flags.len()
    }

    /// The flag being hunted, or `None` once the course is complete.
    pub fn target(&self) -> Option<&Flag> {
        self.flags.get(self.next)
    }

    /// Tests the buggy against the active flag and advances the course.
    pub fn update(&mut self, buggy: Vec3, clock: f32) -> Progress {
        let Some(flag) = self.flags.get_mut(self.next) else {
            return Progress::None;
        };

        let horizontal = Vec2::new(buggy.x - flag.pos.x, buggy.z - flag.pos.z).length();
        let vertical = (buggy.y - flag.pos.y).abs();
        if horizontal > FLAG_PICKUP_RADIUS || vertical > FLAG_PICKUP_HEIGHT {
            return Progress::None;
        }

        flag.split = Some(clock);
        self.next += 1;
        if self.finished() {
            Progress::Finished
        } else {
            Progress::FlagTaken
        }
    }
}

/// What a candidate site has to satisfy.
struct Siting {
    /// Minimum height above the water plane, in metres.
    clearance: f32,
    /// Steepness at or below which the search stops looking.
    good_enough: f32,
    attempts: u32,
    /// How far the search wanders per attempt.
    spread: f32,
}

/// Somewhere to plant a flag: dry, and flat enough to stop at.
fn place_flag(terrain: &Terrain, ideal: Vec2, rng: &mut Rng) -> Vec3 {
    place(
        terrain,
        ideal,
        rng,
        Siting {
            clearance: 2.5,
            good_enough: 0.30,
            attempts: 48,
            spread: 2.2,
        },
    )
}

/// Somewhere to start: much stricter than a flag.
///
/// The buggy is dropped here and left to settle through a three second
/// countdown with the controls locked. On a slope it simply slides, and on a
/// lake shore it slides *in* - so the start line demands genuinely flat ground
/// well clear of the water, and is allowed to wander further to find it.
fn place_start(terrain: &Terrain, ideal: Vec2, rng: &mut Rng) -> Vec3 {
    place(
        terrain,
        ideal,
        rng,
        Siting {
            clearance: 7.0,
            good_enough: 0.10,
            attempts: 90,
            spread: 3.4,
        },
    )
}

/// Finds a spot near `ideal` meeting `siting` as closely as it can.
///
/// Candidates are scored rather than filtered, so the search always returns
/// something: if the whole area is a lake or a cliff it still picks the least
/// bad option instead of dropping the buggy underwater.
fn place(terrain: &Terrain, ideal: Vec2, rng: &mut Rng, siting: Siting) -> Vec3 {
    /// How much worse a wet site counts as, in units of steepness. Well above
    /// the 0..1 steepness range, so dry land always wins.
    const WATER_PENALTY: f32 = 10.0;

    let score = |p: Vec2| {
        let mut score = terrain.steepness(p.x, p.y);
        let clearance = terrain.height(p.x, p.y) - WATER_LEVEL;
        if clearance < siting.clearance {
            // Ramp the penalty with depth so the search walks uphill out of a
            // lake rather than picking arbitrarily among wet candidates.
            score += WATER_PENALTY - clearance.min(siting.clearance);
        }
        score
    };

    let mut best = ideal;
    let mut best_score = score(ideal);

    for attempt in 1..siting.attempts {
        // Search outwards: progressively wider offsets from the ideal spot.
        let spread = attempt as f32 * siting.spread;
        let candidate = ideal + Vec2::new(rng.range(-spread, spread), rng.range(-spread, spread));
        let candidate_score = score(candidate);
        if candidate_score < best_score {
            best_score = candidate_score;
            best = candidate;
        }
        if best_score < siting.good_enough {
            break;
        }
    }

    Vec3::new(best.x, terrain.height(best.x, best.y), best.y)
}
