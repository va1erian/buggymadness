//! `--menu-tour`: screenshots of the track, car and time screens - opening, settled, mid-slide, a seed generating, every time of day - for judging them by eye.

use macroquad::prelude::*;

use super::save_screenshot;
use crate::conditions::PRESETS;
use crate::game::{Game, Press};

/// The tour's frame: fixed, so every run animates alike however fast the
/// machine draws.
const FRAME: f32 = 1.0 / 60.0;

thread_local! {
    /// How long each frame took on the CPU, update and draw, in seconds.
    static TIMES: std::cell::RefCell<Vec<f64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs `game` for `seconds` of screen time.
async fn run(game: &mut Game, seconds: f32) {
    let frames = (seconds / FRAME).round().max(1.0) as usize;
    for _ in 0..frames {
        let start = get_time();
        game.update(FRAME);
        game.draw();
        next_frame().await;
        TIMES.with(|t| t.borrow_mut().push(get_time() - start));
    }
}

/// Prints the frames timed so far - with `VSYNC=0` for a real number -
/// and starts again.
fn report_times(what: &str) {
    let times = TIMES.with(|t| std::mem::take(&mut *t.borrow_mut()));
    let mean = times.iter().sum::<f64>() / times.len().max(1) as f64;
    let worst = times.iter().copied().fold(0.0, f64::max);
    println!(
        "menu-tour: {what}: {} frames, avg {:.2} ms, worst {:.2} ms",
        times.len(),
        mean * 1000.0,
        worst * 1000.0
    );
}

/// Draws one more frame and saves it as `menu_<label>`.
fn shoot(game: &mut Game, label: &str) {
    game.update(FRAME);
    game.draw();
    let size = format!("{}x{}", screen_width() as u32, screen_height() as u32);
    save_screenshot(&format!("menu_{size}_{label}"), Vec3::ZERO, Vec3::Z);
}

/// The track screen: its entrance, settled, the next seed going out, the
/// wait while it grows, and coming in - then on to the car screen.
async fn track_tour(game: &mut Game) {
    let first = game.tour_seed();
    game.tour_track(first);
    run(game, 0.12).await;
    shoot(game, "track_1_opening");
    next_frame().await;
    run(game, 0.6).await;
    shoot(game, "track_2_drawing");
    next_frame().await;
    run(game, 2.5).await;
    shoot(game, "track_3_settled");
    next_frame().await;
    report_times("track screen");
    game.tour_press(Press::Right);
    run(game, 0.12).await;
    shoot(game, "track_4_leaving");
    next_frame().await;
    run(game, 0.5).await;
    if game.tour_generating() {
        shoot(game, "track_5_generating");
        next_frame().await;
    }
    // World generation runs on the clock, not the tour's frames: wait on
    // it, a minute at most.
    let mut waited = 0.0;
    while game.tour_generating() && waited < 60.0 {
        run(game, 0.1).await;
        waited += 0.1;
    }
    report_times("track screen, generating the next seed");
    run(game, 0.2).await;
    shoot(game, "track_6_arriving");
    next_frame().await;
    run(game, 2.5).await;
    shoot(game, "track_7_settled");
    next_frame().await;
    report_times("track screen, the next seed");
    // Back to the title, and the first seed again from it: a world not
    // loaded, as every tile but one is, so the screen opens waiting on it.
    game.tour_press(Press::Back);
    run(game, 0.1).await;
    game.tour_track(first);
    run(game, 0.3).await;
    shoot(game, "track_first_1_waiting");
    next_frame().await;
    let mut waited = 0.0;
    while game.tour_generating() && waited < 60.0 {
        run(game, 0.1).await;
        waited += 0.1;
    }
    run(game, 0.15).await;
    shoot(game, "track_first_2_arrived");
    next_frame().await;
    run(game, 2.5).await;
    report_times("track screen, opened on a world not loaded");
    game.tour_press(Press::Confirm);
    run(game, 0.15).await;
    shoot(game, "track_9_confirm");
    next_frame().await;
    run(game, 0.3).await;
}

/// Opens the track screen on `game` and walks it, then the car and time
/// screens, through a script, saving screenshots, then races at night to
/// see the race start in the hour chosen - without saving any choice.
/// `MENU_TOUCH=1` lays them out for a touchscreen.
pub(crate) async fn menu_tour(mut game: Game) {
    if std::env::var("MENU_TOUCH").is_ok_and(|v| v != "0") {
        game.assume_touch();
    }
    // The title screen first, a moment, as the player would come from it.
    run(&mut game, 0.2).await;
    report_times("title screen");
    track_tour(&mut game).await;
    run(&mut game, 0.15).await;
    shoot(&mut game, "car_1_opening");
    next_frame().await;
    run(&mut game, 2.5).await;
    shoot(&mut game, "car_2_settled");
    next_frame().await;
    game.tour_press(Press::Right);
    run(&mut game, 0.12).await;
    shoot(&mut game, "car_3_sliding");
    next_frame().await;
    run(&mut game, 2.0).await;
    shoot(&mut game, "car_4_next");
    next_frame().await;
    game.tour_press(Press::Left);
    run(&mut game, 1.5).await;
    // Back to the track screen, and on again.
    game.tour_press(Press::Back);
    run(&mut game, 0.15).await;
    shoot(&mut game, "track_8_back");
    next_frame().await;
    run(&mut game, 1.0).await;
    game.tour_press(Press::Confirm);
    run(&mut game, 1.0).await;
    game.tour_press(Press::Confirm);
    run(&mut game, 0.05).await;
    shoot(&mut game, "car_5_confirm");
    next_frame().await;
    run(&mut game, 0.4).await;
    shoot(&mut game, "time_0_opening");
    next_frame().await;
    for index in 0..PRESETS.len() {
        // Long enough for the eye to adapt to the dark.
        run(&mut game, 4.0).await;
        let name = game.tour_choice().to_lowercase();
        shoot(&mut game, &format!("time_{}_{name}", index + 1));
        next_frame().await;
        game.tour_press(Press::Right);
        if index == 0 {
            run(&mut game, 0.2).await;
            shoot(&mut game, "time_sweeping");
            next_frame().await;
        }
    }
    report_times("car and time screens");
    // Back round to night, and race: the world the track screen loaded,
    // relit rather than grown again.
    while game.tour_choice() != "NIGHT" {
        game.tour_press(Press::Right);
        run(&mut game, 0.4).await;
    }
    run(&mut game, 1.0).await;
    game.tour_press(Press::Confirm);
    run(&mut game, 0.5).await;
    for (seconds, label) in [(0.5, "race_1s"), (3.0, "race_4s"), (8.0, "race_12s")] {
        run(&mut game, seconds).await;
        shoot(&mut game, label);
        next_frame().await;
    }
    report_times("race");
    println!("menu-tour: done");
}
