//! Progress of a world being generated, reported through a sink passed into
//! generation ([`Progress`]). The loading screen's sink, [`Screen`], writes to
//! the one display the screen reads back with [`current`]; a world built in
//! the background (a track-picker's sketch) passes [`Silent`], so several can
//! run at once on different threads without touching each other.

use std::sync::Mutex;

/// Where generation reports how far it has got. Generation calls [`Self::stage`]
/// as it starts each named stage (one of the constants below) and
/// [`Self::within`] as it gets through a long one.
pub trait Progress: Sync {
    /// Marks the start of the stage named `name`.
    fn stage(&self, name: &'static str);
    /// How far through the current stage generation is, 0 to 1.
    fn within(&self, _fraction: f32) {}
}

/// A sink that reports nowhere.
pub struct Silent;

impl Progress for Silent {
    fn stage(&self, _name: &'static str) {}
}

/// The loading screen's sink: reports to the display [`current`] reads.
pub struct Screen;

impl Progress for Screen {
    fn stage(&self, name: &'static str) {
        if let Some(index) = STAGES.iter().position(|(n, _)| *n == name) {
            if let Ok(mut p) = PROGRESS.lock() {
                *p = (index, 0.0);
            }
        }
    }

    fn within(&self, fraction: f32) {
        if let Ok(mut p) = PROGRESS.lock() {
            p.1 = fraction.clamp(0.0, 1.0);
        }
    }
}

/// The stages of building a world, in order, and roughly what share of the
/// time each takes - measured with `--pregen-bench`, so the bar moves at an
/// even pace.
const STAGES: &[(&str, f32)] = &[
    (SCOUTING, 0.01),
    (TERRAIN, 0.18),
    (BIOMES, 0.05),
    (RIVERS, 0.01),
    (CIRCUIT, 0.02),
    (SET_PIECES, 0.03),
    (PROFILE, 0.01),
    (NETWORK, 0.05),
    (GRADING, 0.48),
    (TOWNS, 0.01),
    (FORKS, 0.02),
    (COURSE, 0.03),
    (MESHING, 0.12),
];

/// The loading screen's display: the stage reached and how far through it.
static PROGRESS: Mutex<(usize, f32)> = Mutex::new((0, 0.0));

/// Resets the loading screen to the first stage, before a new world starts.
pub fn reset() {
    if let Ok(mut p) = PROGRESS.lock() {
        *p = (0, 0.0);
    }
}

/// The loading screen's current stage label and the overall fraction done.
pub fn current() -> (&'static str, f32) {
    let (index, within) = PROGRESS.lock().map(|p| *p).unwrap_or((0, 0.0));
    let total: f32 = STAGES.iter().map(|(_, w)| w).sum();
    let before: f32 = STAGES[..index].iter().map(|(_, w)| w).sum();
    let (label, weight) = STAGES[index.min(STAGES.len() - 1)];
    (label, ((before + weight * within) / total).clamp(0.0, 1.0))
}

pub const SCOUTING: &str = "Choosing the circuit's country";
pub const TERRAIN: &str = "Raising mountains and carving rivers";
pub const BIOMES: &str = "Painting the biomes";
pub const RIVERS: &str = "Filling the rivers";
pub const CIRCUIT: &str = "Laying out the race circuit";
pub const SET_PIECES: &str = "Shaping the set pieces";
pub const PROFILE: &str = "Planning the bridges and tunnels";
pub const NETWORK: &str = "Surveying the road network";
pub const GRADING: &str = "Grading the roads";
pub const TOWNS: &str = "Building the towns";
pub const FORKS: &str = "Joining the side roads";
pub const COURSE: &str = "Planning the race";
pub const MESHING: &str = "Building the landscape";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_has_a_weight() {
        for name in [
            SCOUTING, TERRAIN, BIOMES, RIVERS, CIRCUIT, SET_PIECES, PROFILE, NETWORK, GRADING,
            TOWNS, FORKS, COURSE, MESHING,
        ] {
            assert!(STAGES.iter().any(|(n, _)| *n == name), "{name}");
        }
    }
}
