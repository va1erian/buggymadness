//! `--picker-shot`: screenshots of the title screen's track picker filling in, then after paging.

use std::time::Instant;

use macroquad::prelude::*;

use super::save_screenshot;
use crate::game::Game;

/// Give up on a page after this long, in seconds.
const PATIENCE: f32 = 300.0;

/// Runs the title screen on `game`, saving a screenshot while the first page
/// fills and once it is full, then pages on and does the same again,
/// printing how long each page took to fill, shoots the custom generation
/// screen, then races the selected tile and times it to the fly-over. `PICKER_TOUCH=1` shows the
/// touchscreen's layout.
pub(crate) async fn picker_shot(mut game: Game) {
    if std::env::var("PICKER_TOUCH").is_ok_and(|v| v != "0") {
        game.assume_touch();
    }
    let shot = |label: &str| save_screenshot(label, Vec3::ZERO, Vec3::Z);
    for page in 0..2 {
        let started = Instant::now();
        let mut mid_taken = false;
        loop {
            let dt = get_frame_time().min(0.1);
            game.update(dt);
            game.draw();
            let waited = started.elapsed().as_secs_f32();
            if !mid_taken && waited > 2.5 {
                shot(&format!("picker_page{page}_filling"));
                mid_taken = true;
            }
            if let Some(seconds) = game.picker_fill_seconds().filter(|_| waited > 0.5) {
                println!("picker page {page}: all 9 tiles filled in {seconds:.1} s");
                shot(&format!("picker_page{page}_full"));
                break;
            }
            if waited > PATIENCE {
                println!("picker page {page}: not filled after {PATIENCE} s");
                shot(&format!("picker_page{page}_timeout"));
                break;
            }
            next_frame().await;
        }
        next_frame().await;
        if page == 0 {
            game.picker_page(1);
        }
    }
    // The custom generation screen, and back.
    game.show_generation(true);
    for _ in 0..3 {
        game.draw();
        next_frame().await;
    }
    game.draw();
    shot("picker_custom");
    game.show_generation(false);
    // Race the selected tile, and time it to the fly-over.
    let started = Instant::now();
    let held = game.picker_race();
    while !game.in_preview() && started.elapsed().as_secs_f32() < PATIENCE {
        game.update(get_frame_time().min(0.1));
        game.draw();
        next_frame().await;
    }
    for _ in 0..30 {
        game.update(get_frame_time().min(0.1));
        game.draw();
        next_frame().await;
    }
    game.draw();
    shot("picker_race_preview");
    println!(
        "picker race: fly-over after {:.1} s, the world {}",
        started.elapsed().as_secs_f32(),
        if held { "held" } else { "grown again" }
    );
}
