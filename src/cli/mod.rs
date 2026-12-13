//! Command line option parsing.

use crate::world::{GenParams, WorldScale};

/// Command line options.
pub(crate) struct Options {
    pub(crate) seed: Option<u64>,
    /// Print a summary of the seed's world and exit without opening a window.
    pub(crate) inspect: bool,
    /// Skip the title screen and let the autopilot drive the course.
    pub(crate) demo: bool,
    /// Run the headless handling benchmark instead of opening a window.
    pub(crate) bench: Option<usize>,
    /// Seconds each benchmark buggy drives for.
    pub(crate) bench_seconds: f32,
    /// Time pregeneration phases and print them, instead of opening a window.
    pub(crate) pregen_bench: bool,
    /// Print chunk mesh geometry stats (vertices, indices, largest mesh) for
    /// the primed radius and exit, instead of opening a window.
    pub(crate) geom_stats: bool,
    /// Fly a scripted camera path over the course, timing steady-state frame
    /// times at each stop and saving a screenshot, then exit.
    pub(crate) render_bench: bool,
    /// Fly to each biome archetype's most representative point and save a
    /// screenshot of each, then exit.
    pub(crate) biome_tour: bool,
    /// Screenshot the player's buggy close up from all round, then exit.
    pub(crate) buggy_tour: bool,
    /// Fly to a handful of representative road spots (a tight curve, the
    /// steepest grade, the road nearest the origin) and save an oblique and
    /// a driver-height screenshot of each, then exit.
    pub(crate) road_tour: bool,
    /// Fly a camera along the longest road at driving speed, streaming
    /// chunks as it goes, and report frame-time percentiles - the
    /// hitching a standing benchmark cannot see.
    pub(crate) road_flight: bool,
    /// Draw roads with the old grid-based corridor tessellation instead of
    /// the dedicated ribbon mesh (`ribbon`), for A/B comparison.
    pub(crate) no_ribbon: bool,
    /// Print the routed road network's site and edge stats for both cost
    /// profiles and exit, instead of opening a window.
    pub(crate) road_stats: bool,
    /// Print every town grown along the race circuit - kind, span, building
    /// counts - and exit, instead of opening a window.
    pub(crate) settlement_stats: bool,
    /// Print the tunnels, bridges and forks along the circuit of this many
    /// seeds from `seed`, with `--spawn-at` commands for each, and exit.
    pub(crate) structure_stats: Option<u64>,
    /// Skip the title screen and start straight in noclip at this eye
    /// position and look orientation - `x,y,z,yaw,pitch`, the exact fields
    /// a screenshot filename already carries (see `save_screenshot`), so
    /// one can be pasted straight back in without re-deriving anything.
    pub(crate) spawn_at: Option<[f32; 5]>,
    /// With `--spawn-at`: prime the chunks, save one screenshot from there
    /// and exit, so a reported spot can be re-shot without a keypress.
    pub(crate) shot: bool,
    /// Screenshot the title screen's track picker filling in and after
    /// paging, print how long each page took, then exit.
    pub(crate) picker_shot: bool,
    /// Screenshot the car and time screens - opening, mid-slide, every
    /// time of day - without saving a choice, then exit.
    pub(crate) menu_tour: bool,
    /// Save a top-down PNG map of the world and course, then exit.
    pub(crate) map: bool,
    /// Drive the road race headless with the autopilot on this many seeds.
    pub(crate) race_sim: Option<u64>,
    /// Screenshot the road race from a driver's eye all round the lap.
    pub(crate) race_tour: bool,
    /// Save the baked detail textures as PNGs and exit.
    pub(crate) textures: bool,
    /// Feature scale for every world this run generates, from `--world
    /// <preset>` and/or `--world-scale key=value,...`, overriding the
    /// tuning panel's "World" group. `None` leaves the panel in charge.
    pub(crate) world_scale: Option<WorldScale>,
    /// Generation params for every world this run generates, from `--gen
    /// <preset>` and/or `--gen-params key=value,...`, overriding the saved
    /// ones. `None` leaves the custom generation screen in charge.
    pub(crate) gen_params: Option<GenParams>,
    /// The car to drive, by model name (`--car stratos`), over the saved
    /// choice.
    pub(crate) car: Option<String>,
    /// The graphics quality tier, by name (`--tier ultra|high|handheld`),
    /// over the platform's own.
    pub(crate) tier: Option<String>,
    /// The hour every world starts at (`--time 21:30`), over the tuning's.
    pub(crate) time: Option<String>,
}

pub(crate) fn parse_args() -> Options {
    let mut options = Options {
        seed: None,
        inspect: false,
        demo: false,
        bench: None,
        bench_seconds: 60.0,
        pregen_bench: false,
        geom_stats: false,
        render_bench: false,
        biome_tour: false,
        buggy_tour: false,
        road_tour: false,
        road_flight: false,
        no_ribbon: false,
        road_stats: false,
        settlement_stats: false,
        structure_stats: None,
        spawn_at: None,
        shot: false,
        picker_shot: false,
        menu_tour: false,
        map: false,
        race_sim: None,
        race_tour: false,
        textures: false,
        world_scale: None,
        gen_params: None,
        car: None,
        tier: None,
        time: None,
    };
    let mut args = std::env::args().skip(1).peekable();
    let mut world_preset: Option<WorldScale> = None;
    let mut world_overrides: Vec<String> = Vec::new();
    let mut gen_preset: Option<GenParams> = None;
    let mut gen_overrides: Vec<String> = Vec::new();
    // Holds an argument consumed while probing for an optional value.
    let mut leftover: Option<String> = None;

    while let Some(arg) = leftover.take().or_else(|| args.next()) {
        match arg.as_str() {
            "--seed" => options.seed = args.next().and_then(|value| value.parse().ok()),
            "--inspect" => options.inspect = true,
            "--demo" => options.demo = true,
            // The road race is the only race now; the flag that picked it is
            // still accepted so old scripts keep working.
            "--road-race" => {}
            "--pregen-bench" => options.pregen_bench = true,
            "--geom-stats" => options.geom_stats = true,
            "--render-bench" => options.render_bench = true,
            "--biome-tour" => options.biome_tour = true,
            "--buggy-tour" => options.buggy_tour = true,
            "--road-tour" => options.road_tour = true,
            "--road-flight" => options.road_flight = true,
            "--no-ribbon" => options.no_ribbon = true,
            "--shot" => options.shot = true,
            "--picker-shot" => options.picker_shot = true,
            "--menu-tour" => options.menu_tour = true,
            "--map" => options.map = true,
            "--race-tour" => options.race_tour = true,
            "--textures" => options.textures = true,
            "--car" => options.car = Some(args.next().unwrap_or_default()),
            "--tier" => options.tier = Some(args.next().unwrap_or_default()),
            "--time" => options.time = Some(args.next().unwrap_or_default()),
            "--race-sim" => {
                options.race_sim = Some(args.next().and_then(|v| v.parse().ok()).unwrap_or(10));
            }
            "--road-stats" => options.road_stats = true,
            "--settlement-stats" => options.settlement_stats = true,
            "--structure-stats" => {
                let count = args.peek().and_then(|v| v.parse().ok());
                if count.is_some() {
                    args.next();
                }
                options.structure_stats = Some(count.unwrap_or(1));
            }
            "--spawn-at" => {
                options.spawn_at = args.next().and_then(|value| parse_spawn_at(&value));
            }
            // Fleet size is optional; 16 matches a typical core count.
            "--bench" => {
                options.bench = Some(16);
                if let Some(count) = args.next() {
                    match count.parse() {
                        Ok(count) => options.bench = Some(count),
                        // Not a number: it belongs to the next flag, not to us.
                        Err(_) => leftover = Some(count),
                    }
                }
            }
            "--world" => {
                let name = args.next().unwrap_or_default();
                match WorldScale::preset(&name) {
                    Some(preset) => world_preset = Some(preset),
                    None => eprintln!(
                        "--world: unknown preset `{name}`, expected one of {}",
                        preset_names()
                    ),
                }
            }
            // Collected and applied after the preset, so the two combine in
            // either order on the command line.
            "--world-scale" => world_overrides.push(args.next().unwrap_or_default()),
            "--gen" => {
                let name = args.next().unwrap_or_default();
                match GenParams::preset(&name) {
                    Some(preset) => gen_preset = Some(preset),
                    None => eprintln!(
                        "--gen: unknown preset `{name}`, expected one of {}",
                        gen_preset_names()
                    ),
                }
            }
            // Like `--world-scale`: applied after the preset, in any order.
            "--gen-params" => gen_overrides.push(args.next().unwrap_or_default()),
            "--seconds" => {
                options.bench_seconds = args.next().and_then(|v| v.parse().ok()).unwrap_or(60.0);
            }
            other => {
                if let Some(value) = other.strip_prefix("--seed=") {
                    options.seed = value.parse().ok();
                }
            }
        }
    }
    if world_preset.is_some() || !world_overrides.is_empty() {
        let mut scale = world_preset.unwrap_or_default();
        for spec in &world_overrides {
            match scale.apply_overrides(spec) {
                Ok(applied) => scale = applied,
                Err(error) => eprintln!("--world-scale: {error}"),
            }
        }
        options.world_scale = Some(scale);
    }
    if gen_preset.is_some() || !gen_overrides.is_empty() {
        let mut params = gen_preset.unwrap_or_default();
        for spec in &gen_overrides {
            match params.apply_overrides(spec) {
                Ok(applied) => params = applied,
                Err(error) => eprintln!("--gen-params: {error}"),
            }
        }
        options.gen_params = Some(params);
    }
    options
}

/// The `--gen` presets' names, for an error message.
fn gen_preset_names() -> String {
    GenParams::PRESETS
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `--world` presets' names, for an error message.
fn preset_names() -> String {
    WorldScale::PRESETS
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parses `--spawn-at`'s `x,y,z,yaw,pitch` argument, `None` on anything that
/// isn't exactly 5 comma-separated numbers - silently falling back to the
/// title screen on a malformed value is friendlier than panicking over a
/// typo in a value that's almost always pasted from a screenshot filename.
fn parse_spawn_at(value: &str) -> Option<[f32; 5]> {
    let parts: Vec<f32> = value
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    parts.try_into().ok()
}

#[cfg(test)]
mod spawn_at_tests;
