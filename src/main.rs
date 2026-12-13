//! Buggy Madness - a seeded road race through procedurally grown country.
//!
//! Drive a physically simulated buggy over procedurally generated hills and take
//! the flags in order - or, in road race mode, take checkpoints along the
//! generated road network. The world comes entirely from a 64-bit seed, so a
//! course can be shared, replayed and raced against your own best time.
//!
//! Module map:
//!
//! - [`noise`], [`terrain`] - the seeded heightfield everything else sits on.
//! - [`vehicle`] - the rigid body, suspension and tyre model.
//! - [`chunks`], [`render`], [`effects`], [`camera`] - turning that into a view.
//! - [`course`], [`route`], [`records`], [`hud`] - the race itself.

mod ai;
mod bench;
mod camera;
mod carmodel;
mod chunks;
mod civil;
mod cli;
mod clip;
mod conditions;
mod config;
mod course;
mod debugview;
mod devprops;
mod effects;
mod embedded;
mod game;
mod gfx;
mod gpu;
mod hud;
mod input;
mod lightgrid;
mod lights;
mod loading;
mod map;
mod mesh;
mod noise;
mod perf;
mod picker;
mod pregen;
mod props;
mod racesim;
mod records;
mod render;
mod ribbon;
mod route;
mod second_screen;
mod shaders;
mod storage;
mod terrain;
mod texgen;
mod tools;
mod townscape;
mod trackside;
mod tuning;
mod vehicle;
mod world;

#[cfg(test)]
mod road_race_tests;

use macroquad::prelude::*;
use macroquad::window::gl_set_drawcall_buffer_capacity;

use crate::noise::Rng;
use crate::tuning::Tuning;
use cli::parse_args;
use game::{load_fonts, ring_caches, spawn_world, Game};
use tools::{
    biome_tour, buggy_tour, geom_stats, inspect, menu_tour, picker_shot, race_tour, render_bench,
    road_flight, road_stats, road_tour, save_screenshot, settlement_stats, structure_stats,
};

pub use ai::{autopilot, autopilot_towards, collide_cars, cool_down, cpu_pace, Pace};

/// Seconds of "3, 2, 1, GO" before the clock starts.
pub const COUNTDOWN: f32 = 3.0;
/// Longest frame the simulation will try to catch up with in one go.
const MAX_FRAME_TIME: f32 = 0.1;

/// Size of macroquad's geometry batch. Must exceed the largest single mesh the
/// game draws, which is the water grid: 128 cells square, so 16k vertices and
/// 98k indices.
const MAX_BATCH_VERTICES: usize = 32_768;
const MAX_BATCH_INDICES: usize = 131_072;

/// The batch a handheld gets once the world is drawn from GPU buffers of its
/// own (`Game::draws_retained`) and macroquad is left the sky dome, the sun
/// flare and the interface.
///
/// macroquad gives every draw call a vertex and an index buffer of the full
/// batch size and rewrites the start of each with `glBufferSubData`. The
/// buffer is still in use by the frame before, so the Duo's driver allocates
/// a fresh one and copies the whole of the old one across - 1.5 MB at the
/// size above, for every draw call, however few vertices it holds. That was
/// 60 percent of the game thread's time there. At this size it is a tenth
/// of that per call; the field inspector's mesh (F4) no longer fits, which
/// a handheld has no key for.
const HANDHELD_BATCH_VERTICES: usize = 3_072;
const HANDHELD_BATCH_INDICES: usize = 6_144;

fn window_conf() -> Conf {
    // `WINDOW=WIDTHxHEIGHT` opens the window at another size - for measuring
    // what a big screen costs.
    let (width, height) = std::env::var("WINDOW")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((1280, 720));
    Conf {
        window_title: "Buggy Madness".to_owned(),
        window_width: width,
        window_height: height,
        window_resizable: true,
        // A phone has no window to size; take the whole screen.
        fullscreen: cfg!(target_os = "android"),
        // miniquad hands this to EGL as `EGL_SAMPLES`, and no Android config
        // has exactly one sample - they offer 0 or 4 - so the default of 1
        // finds no config at all there.
        sample_count: if cfg!(target_os = "android") { 0 } else { 1 },
        // `VSYNC=0` lets frames run as fast as they can, so a benchmark
        // measures the work rather than the display's refresh.
        platform: miniquad::conf::Platform {
            swap_interval: std::env::var("VSYNC").ok().and_then(|v| v.parse().ok()),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The Android entry point: miniquad's activity calls this once the native
/// library has loaded (see `android/`).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn quad_main() {
    main();
}

#[macroquad::main(window_conf)]
async fn main() {
    let options = parse_args();
    // Before anything sizes a render target or compiles a shader. Android
    // has no command line: `adb shell setprop debug.bm.tier high`.
    if let Some(name) = options.tier.clone().or_else(|| devprops::get("tier")) {
        let Some(tier) = gfx::Tier::parse(&name) else {
            let names: Vec<&str> = gfx::Tier::ALL.iter().map(|t| t.name()).collect();
            // Logged rather than printed: Android's goes to logcat.
            macroquad::miniquad::error!(
                "--tier: no tier called `{}` (try {})",
                name,
                names.join(", ")
            );
            return;
        };
        gfx::set_tier(tier);
    }
    if let Some(text) = &options.time {
        let Some(hour) = gfx::parse_time(text) else {
            macroquad::miniquad::error!("--time: `{}` is not an hour (21:30, 6.5)", text);
            return;
        };
        gfx::set_time_override(hour);
    }
    if let Some(name) = &options.car {
        if name.is_empty() || !carmodel::Car::choose(name) {
            let names: Vec<&str> = carmodel::Car::ALL.iter().map(|c| c.name()).collect();
            eprintln!("--car: no car called `{name}` (try {})", names.join(", "));
            return;
        }
    }
    if let Some(scale) = options.world_scale {
        world::WorldScale::set_override(scale);
    }
    if let Some(params) = options.gen_params {
        world::GenParams::set_override(params);
    }
    // Android has no command line, so a profiling build fixes the seed at
    // compile time: `BM_SEED=1000 android/build.sh`.
    let built_in_seed = option_env!("BM_SEED")
        .map(str::to_owned)
        .or_else(|| devprops::get("seed"))
        .and_then(|v| v.parse().ok());
    let seed = options
        .seed
        .or(built_in_seed)
        .unwrap_or_else(|| Rng::from_clock().next_u64() % 1_000_000_000);

    if options.inspect {
        inspect(seed);
        return;
    }

    if options.textures {
        texgen::export();
        return;
    }

    if let Some(count) = options.race_sim {
        if let Some(cpus) = std::env::var("FIELD").ok().and_then(|v| v.parse().ok()) {
            let first = options.seed.unwrap_or(1);
            for seed in first..first + count {
                racesim::field(seed, cpus);
            }
        } else {
            racesim::run(options.seed.unwrap_or(1), count);
        }
        return;
    }

    if options.map {
        map::run(seed);
        return;
    }

    if options.pregen_bench {
        pregen::run(seed);
        return;
    }

    ribbon::set_enabled(!options.no_ribbon);
    if options.shot && options.spawn_at.is_none() {
        eprintln!("--shot needs --spawn-at x,y,z,yaw,pitch");
        return;
    }

    if options.geom_stats {
        geom_stats(seed);
        return;
    }

    if options.render_bench {
        render_bench(seed).await;
        return;
    }

    if options.biome_tour {
        biome_tour(seed).await;
        return;
    }

    if options.buggy_tour {
        buggy_tour(seed).await;
        return;
    }

    if options.race_tour {
        race_tour(seed).await;
        return;
    }

    if options.road_tour {
        road_tour(seed).await;
        return;
    }

    if options.road_flight {
        road_flight(seed).await;
        return;
    }

    if options.road_stats {
        road_stats(seed);
        return;
    }

    if options.settlement_stats {
        settlement_stats(seed);
        return;
    }

    if let Some(count) = options.structure_stats {
        structure_stats(seed, count);
        return;
    }

    if let Some(count) = options.bench {
        // A benchmark whose seeds move is not a benchmark, so this ignores the
        // random default and starts from a fixed point unless a seed was asked
        // for explicitly.
        bench::run(options.seed.unwrap_or(1000), count, options.bench_seconds);
        return;
    }

    // macroquad batches geometry through a fixed buffer that defaults to 5000
    // indices - well under the ~6000 a single terrain chunk needs, which
    // silently truncates every chunk. Size it for the largest mesh we submit.
    gl_set_drawcall_buffer_capacity(MAX_BATCH_VERTICES, MAX_BATCH_INDICES);

    let fonts = load_fonts().await;
    // The first world is generated on a thread of its own like any other,
    // so the window opens straight away onto the loading screen.
    let tuning = Tuning::load();
    let (near, far) = ring_caches(&tuning, seed);
    let sun = gfx::daylight(tuning.time_of_day, tuning.sun_heading).light;
    let loading = spawn_world(seed, tuning.world_spec(), near, far, sun);
    hud::warm_font(&fonts);
    while !loading.handle.is_finished() {
        let (stage, fraction) = loading::current();
        hud::draw_loading(seed, stage, fraction, get_time() as f32, &fonts);
        next_frame().await;
    }
    let world = loading.handle.join().expect("world generation panicked");
    let mut game = Game::from_world(world, tuning, fonts);
    if cfg!(target_os = "android") && game.draws_retained() {
        gl_set_drawcall_buffer_capacity(HANDHELD_BATCH_VERTICES, HANDHELD_BATCH_INDICES);
    }
    if options.picker_shot {
        picker_shot(game).await;
        return;
    }
    if options.menu_tour {
        menu_tour(game).await;
        return;
    }
    if options.demo || option_env!("BM_DEMO").is_some() || devprops::flag("demo") {
        game.demo = true;
        game.start_race(seed, false);
    }
    if let Some([x, y, z, yaw_deg, pitch_deg]) = options.spawn_at {
        game.start_race(seed, false);
        game.noclip = true;
        game.free_cam.position = Vec3::new(x, y, z);
        // Same yaw/pitch -> direction convention `FreeCamera::forward` and
        // `save_screenshot` both use, inverted: `look_towards` takes a
        // target point, not an angle, so the parsed degrees are turned into
        // one before handing it off.
        let (yaw, pitch) = (yaw_deg.to_radians(), pitch_deg.to_radians());
        let forward = Vec3::new(
            yaw.cos() * pitch.cos(),
            pitch.sin(),
            yaw.sin() * pitch.cos(),
        );
        game.free_cam.look_towards(game.free_cam.position + forward);
        if options.shot {
            game.chunks
                .prime(&game.terrain, game.free_cam.position, game.sun());
            for frame in 0..30 {
                let dt = get_frame_time().min(MAX_FRAME_TIME);
                game.update(dt);
                game.draw();
                if frame == 29 {
                    save_screenshot("shot", game.free_cam.position, game.free_cam.forward());
                }
                next_frame().await;
            }
            return;
        }
        set_cursor_grab(true);
        show_mouse(false);
    }

    // A development aid for watching an unattended `--demo` run: with
    // `DEMO_SHOTS=<seconds>` set, save a screenshot that often and exit after
    // `DEMO_SECONDS` (default 120).
    let shot_every: Option<f32> = std::env::var("DEMO_SHOTS")
        .ok()
        .and_then(|v| v.parse().ok());
    let demo_seconds: f32 = std::env::var("DEMO_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(120.0);
    let (mut elapsed, mut next_shot) = (0.0f32, 0.0f32);
    loop {
        let dt = get_frame_time().min(MAX_FRAME_TIME);
        perf::time("update", || game.update(dt));
        perf::time("draw", || game.draw());
        if let Some(every) = shot_every {
            elapsed += dt;
            if elapsed >= next_shot {
                next_shot += every;
                let camera3d = game.camera3d();
                let forward = (camera3d.target - camera3d.position).normalize_or(Vec3::Z);
                save_screenshot("demo", camera3d.position, forward);
            }
            if elapsed > demo_seconds {
                return;
            }
        }
        if game.want_screenshot() {
            let camera3d = game.camera3d();
            let forward = (camera3d.target - camera3d.position).normalize_or(Vec3::Z);
            save_screenshot("manual", camera3d.position, forward);
        }
        next_frame().await;
        perf::frame();
    }
}
