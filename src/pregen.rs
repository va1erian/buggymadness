//! `--pregen-bench`: timing for whatever runs before the world is playable.
//!
//! A world is generated in two steps (see [`crate::terrain::Sketch`]): the
//! sketch, which knows the race track exactly, and the finish, which builds
//! everything else round it. Each reports the stages it goes through to a
//! [`Progress`] sink; this one notes the time at each, so every stage is
//! timed on its own, and the sketch and the finish as wholes. `GEN_THREADS`
//! caps the threads generation fans out over (see
//! [`crate::world::generation_threads`]), to time a sketch as a phone's spare
//! core or two would build it.

use std::sync::Mutex;
use std::time::Instant;

use crate::loading::Progress;
use crate::terrain::Terrain;
use crate::world::WorldScale;

/// The ceiling a representative seed's pregeneration should stay under on a
/// developer's own machine - what `--pregen-bench` warns about.
const BUDGET_SECONDS: f64 = 2.0;

/// A progress sink that notes when each stage started.
struct StageClock {
    marks: Mutex<Vec<(&'static str, Instant)>>,
}

impl StageClock {
    fn new() -> Self {
        Self {
            marks: Mutex::new(Vec::new()),
        }
    }

    /// Each stage noted since the last call and how long it ran, up to `end`.
    fn take(&self, end: Instant) -> Vec<(&'static str, f64)> {
        let marks = std::mem::take(&mut *self.marks.lock().unwrap());
        marks
            .iter()
            .enumerate()
            .map(|(i, &(name, start))| {
                let next = marks.get(i + 1).map_or(end, |m| m.1);
                (name, (next - start).as_secs_f64())
            })
            .collect()
    }
}

impl Progress for StageClock {
    fn stage(&self, name: &'static str) {
        if let Ok(mut marks) = self.marks.lock() {
            marks.push((name, Instant::now()));
        }
    }
}

/// One line on what a sketch says the track will be.
fn summarise(sketch: &crate::terrain::Sketch) -> String {
    if !sketch.has_circuit() {
        return "no circuit".to_owned();
    }
    let towns: Vec<&str> = sketch.towns().iter().map(|k| k.label()).collect();
    let pieces: Vec<&str> = sketch.set_pieces().iter().map(|k| k.label()).collect();
    let structures: Vec<String> = sketch
        .structures()
        .iter()
        .map(|s| {
            let kind = match s.kind {
                crate::world::structures::Kind::Tunnel => "tunnel",
                crate::world::structures::Kind::Bridge { .. } => "bridge",
                crate::world::structures::Kind::Jump => "jump",
                crate::world::structures::Kind::Overpass => "crossing",
                crate::world::structures::Kind::Underpass => "underpass",
            };
            format!("{kind} {:.0}-{:.0} m", s.start, s.end)
        })
        .collect();
    format!(
        "lap {:.0} m, climbing {:.0} m; towns [{}]; set pieces [{}]; structures [{}]",
        sketch.length(),
        sketch.climb(),
        towns.join(", "),
        pieces.join(", "),
        structures.join(", ")
    )
}

/// Times each pregeneration stage for `seed` and prints a per-stage report,
/// with the sketch and the finish timed separately.
pub fn run(seed: u64) {
    println!(
        "pregen timing for seed {seed} ({} generation threads)",
        crate::world::generation_threads()
    );
    println!();

    let clock = StageClock::new();
    let start = Instant::now();
    let sketch = Terrain::sketch_with(seed, WorldScale::active(), &clock);
    let sketched = Instant::now();
    let sketch_stages = clock.take(sketched);
    let (lo, hi) = sketch.bounds();
    let summary = summarise(&sketch);
    let terrain = sketch.finish_with(&clock);
    let finished = Instant::now();
    let finish_stages = clock.take(finished);

    let report = |label: &str, stages: &[(&'static str, f64)], seconds: f64| {
        println!("  {label:<44}  {:>9.1} ms", seconds * 1000.0);
        for (name, seconds) in stages {
            println!("    {name:<42}  {:>9.1} ms", seconds * 1000.0);
        }
    };
    report("sketch", &sketch_stages, (sketched - start).as_secs_f64());
    report(
        "finish",
        &finish_stages,
        (finished - sketched).as_secs_f64(),
    );
    let total = (finished - start).as_secs_f64();
    println!("  {:<44}  {:>9.1} ms", "total", total * 1000.0);
    if total > BUDGET_SECONDS {
        println!("  WARNING: pregen took {total:.3}s, over the {BUDGET_SECONDS:.1}s budget");
    }

    let field = terrain.field();
    println!();
    println!("  {summary}");
    println!(
        "  baked area {:.0} x {:.0} m centred on ({:.0}, {:.0})",
        hi.x - lo.x,
        hi.y - lo.y,
        (lo.x + hi.x) * 0.5,
        (lo.y + hi.y) * 0.5
    );
    println!(
        "  field grids {:.1} MB, overlay {} cells ({:.1} MB)",
        field.grid_bytes() as f64 / 1e6,
        field.overlay().len(),
        field.overlay().bytes() as f64 / 1e6
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ceiling this test actually enforces: [`BUDGET_SECONDS`] with real
    /// headroom for slower or shared CI hardware.
    ///
    /// Erosion and biome generation together measured around 0.75 s on a
    /// developer machine while this was being written, comfortably under
    /// [`BUDGET_SECONDS`] - but the very first CI run to exercise this test
    /// (after both passes and this test landed together) measured 2.107 s on
    /// the project's own shared runner, failing a same-machine-speed
    /// assumption this test did not know it was making. A wall-clock
    /// assertion that only reflects one machine's speed is not a useful CI
    /// gate; this number still catches a genuine order-of-magnitude
    /// regression (a future pass making pregen take 10+ seconds) without
    /// being fragile to normal CI variance.
    const CI_BUDGET_SECONDS: f64 = 8.0;

    /// Budget guard: pregeneration for a representative seed must stay under
    /// [`CI_BUDGET_SECONDS`]. Run `--pregen-bench` directly to check against
    /// the tighter, aspirational [`BUDGET_SECONDS`] instead.
    #[test]
    fn pregen_stays_under_its_time_budget() {
        let start = Instant::now();
        let terrain = Terrain::new(424_242);
        let elapsed = start.elapsed().as_secs_f64();
        assert!(
            elapsed < CI_BUDGET_SECONDS,
            "Terrain::new took {elapsed:.3}s, over the {CI_BUDGET_SECONDS:.1}s CI pregen budget"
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
            vec![
                "macroquad = \"0.4.16\"",
                "[target.'cfg(not(target_os = \"android\"))'.dependencies]",
                "gilrs = \"0.11\"",
                "[dependencies.miniz_oxide]",
                "version = \"0.8\"",
                "[build-dependencies]",
                "miniz_oxide = \"0.8\"",
            ],
            "a dependency was added - re-check it does not embed image or data assets \
             before assuming this project's \"no assets anywhere\" rule still holds"
        );
    }
}
