//! `--pregen-bench`: per-phase timing for whatever runs before the world is
//! playable.
//!
//! Today that is just [`Terrain::new`] building an empty `WorldField` -
//! trivial, and over almost instantly. It will not stay that way: erosion,
//! biome provinces and road generation (issues #29 onward) are each a
//! pre-generation pass over the same seed, and each one is a candidate for
//! turning "the world takes a moment to load" into an actual regression
//! nobody notices until a course feels laggy to start. This exists so each
//! pass's cost is visible on its own from the day it lands, rather than
//! folded into one vague "world generation" number - a future pass just adds
//! its own `phase(...)` call in [`run`]; nothing else here has to change.

use std::time::Instant;

use crate::terrain::Terrain;

/// One timed phase of pregeneration, in the order it ran.
struct Phase {
    name: &'static str,
    seconds: f64,
}

/// The ceiling a representative seed's pregeneration must stay under. See
/// also the `pregen_stays_under_budget` test in `world::mod`, which is the
/// automated form of the same check.
const BUDGET_SECONDS: f64 = 2.0;

/// Times each pregeneration phase for `seed` and prints a per-phase and total
/// report.
///
/// A separate entry point from `--inspect` (which also prints a total pregen
/// time, for a quick look) because this is meant to be run repeatedly while
/// profiling a generation pass, not read once alongside a course layout.
pub fn run(seed: u64) {
    println!("pregen timing for seed {seed}");
    println!();

    let mut phases: Vec<Phase> = Vec::new();

    let terrain = phase(&mut phases, "Terrain::new (empty WorldField)", || {
        Terrain::new(seed)
    });

    // Future generation passes each add one more `phase(...)` call here, in
    // the order Terrain::new (or a follow-up pregen step) actually runs them:
    //
    //   let mut terrain = terrain;
    //   phase(&mut phases, "erosion", || erosion::run(&mut terrain));       // #29
    //   phase(&mut phases, "biome provinces", || biomes::run(&mut terrain)); // #30
    //   phase(&mut phases, "road network", || roads::run(&mut terrain));    // #31/#32
    //
    // Nothing else in this function needs to change to add one.

    let total: f64 = phases.iter().map(|p| p.seconds).sum();
    let name_width = phases
        .iter()
        .map(|p| p.name.len())
        .max()
        .unwrap_or(0)
        .max(5);

    for phase in &phases {
        println!(
            "  {:<width$}  {:>9.3} ms",
            phase.name,
            phase.seconds * 1000.0,
            width = name_width
        );
    }
    println!(
        "  {:<width$}  {:>9.3} ms",
        "total",
        total * 1000.0,
        width = name_width
    );

    if total > BUDGET_SECONDS {
        println!("  WARNING: pregen took {total:.3}s, over the {BUDGET_SECONDS:.1}s budget");
    }

    // Keep `terrain` around for the duration of the report - a future phase
    // reads and writes it, and dropping it early here would be the first
    // thing that trips someone up wiring one in.
    let _ = terrain;
}

/// Times `f` and records it as a phase, returning `f`'s result.
fn phase<T>(phases: &mut Vec<Phase>, name: &'static str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = f();
    phases.push(Phase {
        name,
        seconds: start.elapsed().as_secs_f64(),
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Budget guard: pregeneration for a representative seed must stay
    /// comfortably under the 2 second ceiling `--pregen-bench` warns about.
    /// Only `Terrain::new` runs today, so this is nowhere near the limit yet -
    /// the point is that it starts failing the moment a future pass (erosion,
    /// biomes, roads, ...) makes pregen slow enough to matter, rather than
    /// that being discovered by someone waiting at a title screen.
    #[test]
    fn pregen_stays_under_its_time_budget() {
        let start = Instant::now();
        let terrain = Terrain::new(424_242);
        let elapsed = start.elapsed().as_secs_f64();
        assert!(
            elapsed < BUDGET_SECONDS,
            "Terrain::new took {elapsed:.3}s, over the {BUDGET_SECONDS:.1}s pregen budget"
        );
        let _ = terrain;
    }

    /// The project ships no image or data assets, and nothing in
    /// `Cargo.toml` should be pulling any in behind our backs - see the
    /// README ("There are no image assets anywhere in the project") and the
    /// module doc above. There is no crate that inventories a dependency
    /// tree's embedded resources to check this against automatically, so
    /// this is the documented, human-checkable version: it fails loudly if
    /// anyone ever adds a second dependency, which is the moment this
    /// assumption needs re-examining by hand rather than silently going
    /// stale.
    #[test]
    fn cargo_toml_declares_no_asset_bearing_dependencies() {
        let manifest = include_str!("../Cargo.toml");
        let dependencies = manifest
            .split("[dependencies]")
            .nth(1)
            .and_then(|rest| rest.split("[profile").next())
            .unwrap_or_default();
        let declared: Vec<&str> = dependencies
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        assert_eq!(
            declared,
            vec!["macroquad = \"0.4.16\""],
            "a dependency was added - re-check it does not embed image or data assets \
             before assuming this project's \"no assets anywhere\" rule still holds"
        );
    }
}
