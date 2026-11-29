//! Progress of the world being generated on the loading thread, for the
//! loading screen to show. Generation reports which stage it has reached
//! with [`stage`]; the screen reads it back with [`current`].

use std::sync::Mutex;

/// The stages of building a world, in order, and roughly what share of the
/// time each takes - measured, so the bar moves at an even pace.
const STAGES: &[(&str, f32)] = &[
    ("Raising mountains and carving rivers", 0.30),
    ("Painting the biomes", 0.08),
    ("Surveying the road network", 0.15),
    ("Laying out the race circuit", 0.20),
    ("Grading the roads", 0.12),
    ("Building the towns", 0.03),
    ("Joining the side roads", 0.01),
    ("Planning the race", 0.03),
    ("Building the landscape", 0.12),
];

static PROGRESS: Mutex<(usize, f32)> = Mutex::new((0, 0.0));

/// Marks the start of the stage named `name` (one of [`STAGES`]).
pub fn stage(name: &str) {
    if let Some(index) = STAGES.iter().position(|(n, _)| *n == name) {
        if let Ok(mut p) = PROGRESS.lock() {
            *p = (index, 0.0);
        }
    }
}

/// How far through the current stage generation is, 0 to 1.
pub fn within(fraction: f32) {
    if let Ok(mut p) = PROGRESS.lock() {
        p.1 = fraction.clamp(0.0, 1.0);
    }
}

/// Resets to the first stage, before a new world starts.
pub fn reset() {
    if let Ok(mut p) = PROGRESS.lock() {
        *p = (0, 0.0);
    }
}

/// The current stage's label and the overall fraction done.
pub fn current() -> (&'static str, f32) {
    let (index, within) = PROGRESS.lock().map(|p| *p).unwrap_or((0, 0.0));
    let total: f32 = STAGES.iter().map(|(_, w)| w).sum();
    let before: f32 = STAGES[..index].iter().map(|(_, w)| w).sum();
    let (label, weight) = STAGES[index.min(STAGES.len() - 1)];
    (label, ((before + weight * within) / total).clamp(0.0, 1.0))
}

pub const TERRAIN: &str = "Raising mountains and carving rivers";
pub const BIOMES: &str = "Painting the biomes";
pub const NETWORK: &str = "Surveying the road network";
pub const CIRCUIT: &str = "Laying out the race circuit";
pub const GRADING: &str = "Grading the roads";
pub const TOWNS: &str = "Building the towns";
pub const FORKS: &str = "Joining the side roads";
pub const COURSE: &str = "Planning the race";
pub const MESHING: &str = "Building the landscape";
