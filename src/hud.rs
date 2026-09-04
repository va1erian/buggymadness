//! Heads-up display and menu screens.
//!
//! All 2D, drawn after the world with the default camera. The HUD is given a
//! plain snapshot of what it needs rather than a reference to the game state, so
//! it stays a pure function of the frame and can be reasoned about on its own.

use macroquad::camera::Camera3D;
use macroquad::math::Vec3;
use macroquad::prelude::*;

use crate::camera::project;
use crate::records::format_time;

const PANEL: Color = Color::new(0.05, 0.06, 0.09, 0.55);
const INK: Color = Color::new(0.96, 0.97, 1.0, 1.0);
const DIM: Color = Color::new(0.70, 0.75, 0.82, 1.0);
const ACCENT: Color = Color::new(1.0, 0.82, 0.20, 1.0);
const GOOD: Color = Color::new(0.45, 0.92, 0.55, 1.0);

/// Live input and vehicle state, shown by the F1 overlay.
///
/// Its real job is answering "are my key presses arriving at all?", which is
/// otherwise impossible to tell apart from a physics problem.
pub struct DebugInfo {
    pub throttle: f32,
    pub steer: f32,
    pub boost: bool,
    pub handbrake: bool,
    pub grounded: usize,
    pub boost_charge: f32,
    pub position: Vec3,
}

/// Everything the race HUD draws, snapshotted for one frame.
pub struct HudInfo<'a> {
    pub clock: f32,
    pub speed_kmh: f32,
    pub flags_taken: usize,
    pub flags_total: usize,
    pub seed: u64,
    pub best: Option<f32>,
    /// World position of the flag currently being hunted.
    pub target: Option<Vec3>,
    pub buggy: Vec3,
    pub camera: &'a Camera3D,
    pub camera_label: &'a str,
    pub fps: f32,
    /// Present while the F1 diagnostic overlay is showing.
    pub debug: Option<DebugInfo>,
    /// Transient banner text and how long it has left, in seconds.
    pub message: Option<(String, f32)>,
    /// Seconds the buggy has been in the air, for the airtime readout.
    pub airtime: f32,
    /// Boost charge remaining, 0 to 1, and whether it is currently lit.
    pub boost: f32,
    pub boosting: bool,
    pub paused: bool,
}

pub fn draw_race_hud(info: &HudInfo) {
    let width = screen_width();
    let height = screen_height();

    if let Some(target) = info.target {
        draw_target_marker(info, target);
    }

    // --- Clock, top left ----------------------------------------------------
    draw_panel(16.0, 16.0, 250.0, 92.0);
    draw_text(format_time(info.clock), 28.0, 62.0, 48.0, INK);
    let best = match info.best {
        Some(best) => format!("BEST {}", format_time(best)),
        None => "BEST  --:--".to_string(),
    };
    draw_text(&best, 30.0, 90.0, 22.0, DIM);

    // --- Flags, top right ---------------------------------------------------
    let panel_x = width - 236.0;
    draw_panel(panel_x, 16.0, 220.0, 92.0);
    draw_text(
        format!("{} / {}", info.flags_taken, info.flags_total),
        panel_x + 14.0,
        62.0,
        44.0,
        ACCENT,
    );
    if let Some(target) = info.target {
        let distance = (Vec3::new(target.x, 0.0, target.z) - Vec3::new(info.buggy.x, 0.0, info.buggy.z)).length();
        draw_text(format!("{distance:.0} m to flag"), panel_x + 16.0, 90.0, 22.0, DIM);
    } else {
        draw_text("course complete", panel_x + 16.0, 90.0, 22.0, GOOD);
    }

    // --- Speed and boost, bottom left ---------------------------------------
    draw_panel(16.0, height - 104.0, 226.0, 88.0);
    draw_text(format!("{:.0}", info.speed_kmh), 28.0, height - 48.0, 54.0, INK);
    draw_text("km/h", 130.0, height - 50.0, 26.0, DIM);
    draw_boost_bar(28.0, height - 36.0, 202.0, 12.0, info.boost, info.boosting);

    // --- Seed and camera, bottom right --------------------------------------
    let footer = format!("SEED {}   [{}]   {:.0} fps", info.seed, info.camera_label, info.fps);
    let size = measure_text(&footer, None, 20, 1.0);
    draw_text(&footer, width - size.width - 24.0, height - 26.0, 20.0, DIM);

    // --- Airtime ------------------------------------------------------------
    if info.airtime > 0.35 {
        let text = format!("AIR {:.1}s", info.airtime);
        let size = measure_text(&text, None, 32, 1.0);
        draw_text(&text, (width - size.width) * 0.5, height * 0.30, 32.0, ACCENT);
    }

    // --- Transient banner ---------------------------------------------------
    if let Some((text, remaining)) = &info.message {
        // Fade out over the last half second so messages do not just vanish.
        let alpha = (remaining / 0.5).clamp(0.0, 1.0);
        let size = measure_text(text, None, 56, 1.0);
        let colour = Color::new(ACCENT.r, ACCENT.g, ACCENT.b, alpha);
        draw_text(text, (width - size.width) * 0.5, height * 0.22, 56.0, colour);
    }

    if let Some(debug) = &info.debug {
        draw_debug(debug);
    }

    if info.paused {
        draw_overlay();
        centred_text("PAUSED", height * 0.44, 72.0, INK);
        centred_text("[ESC] resume    [R] restart    [M] menu", height * 0.52, 26.0, DIM);
    }
}

/// Draws a marker over the active flag, pinned to the screen edge when the flag
/// is off-camera so it always tells you which way to point the buggy.
fn draw_target_marker(info: &HudInfo, target: Vec3) {
    let width = screen_width();
    let height = screen_height();
    let margin = 60.0;

    // Aim at the top of the flagpole, which is what you can actually see.
    let head = target + Vec3::Y * 5.2;
    let projected = project(info.camera, head);

    let (x, y, offscreen) = match projected {
        Some((nx, ny)) if (0.02..0.98).contains(&nx) && (0.02..0.98).contains(&ny) => {
            (nx * width, ny * height, false)
        }
        Some((nx, ny)) => (
            (nx * width).clamp(margin, width - margin),
            (ny * height).clamp(margin, height - margin),
            true,
        ),
        None => {
            // Behind the camera: work out which side to nail it to from the
            // flag's bearing relative to where we are looking.
            let forward = info.camera.target - info.camera.position;
            let to_flag = head - info.camera.position;
            let side = forward.cross(Vec3::Y).dot(to_flag);
            let x = if side > 0.0 { margin } else { width - margin };
            (x, height * 0.5, true)
        }
    };

    if offscreen {
        // Chevron pointing from the screen centre towards the flag.
        let angle = (y - height * 0.5).atan2(x - width * 0.5);
        let arrow = |radius: f32, offset: f32| {
            let a = angle + offset;
            Vec2::new(x + a.cos() * radius, y + a.sin() * radius)
        };
        draw_triangle(arrow(22.0, 0.0), arrow(20.0, 2.4), arrow(20.0, -2.4), ACCENT);
    } else {
        draw_circle_lines(x, y, 18.0, 3.0, ACCENT);
        draw_circle(x, y, 5.0, ACCENT);
    }
}

// ---------------------------------------------------------------------------
// Menus
// ---------------------------------------------------------------------------

/// Title screen with the seed being typed in.
pub fn draw_title(seed_input: &str, best: Option<f32>, blink: bool) {
    let height = screen_height();
    draw_overlay();

    centred_text("BUGGY MADNESS", height * 0.22, 84.0, ACCENT);
    centred_text("collect every flag, in order, as fast as you can", height * 0.29, 26.0, DIM);

    let cursor = if blink { "_" } else { " " };
    centred_text(&format!("SEED  {seed_input}{cursor}"), height * 0.45, 48.0, INK);
    match best {
        Some(best) => centred_text(&format!("best on this seed  {}", format_time(best)), height * 0.51, 26.0, GOOD),
        None => centred_text("no record on this seed yet", height * 0.51, 26.0, DIM),
    }

    centred_text("[ENTER] drive    [0-9 / BACKSPACE] edit seed    [TAB] random", height * 0.64, 24.0, DIM);
    centred_text("W / S  throttle and brake        A / D  steer", height * 0.72, 24.0, DIM);
    centred_text("SHIFT  boost (recharges)         SPACE  handbrake", height * 0.76, 24.0, DIM);
    centred_text("airborne: W / S pitch, A / D roll", height * 0.80, 24.0, DIM);
    centred_text("R  respawn     C  camera     F1  input debug     ESC  pause", height * 0.84, 24.0, DIM);
    centred_text("AZERTY: Z Q S D and the arrow keys also work", height * 0.88, 22.0, DIM);
}

/// Results screen shown once the last flag is taken.
pub fn draw_results(time: f32, best: Option<f32>, record: bool, splits: &[f32]) {
    let height = screen_height();
    draw_overlay();

    centred_text("COURSE COMPLETE", height * 0.16, 62.0, INK);
    centred_text(&format_time(time), height * 0.29, 88.0, ACCENT);

    if record {
        centred_text("NEW RECORD", height * 0.36, 40.0, GOOD);
    } else if let Some(best) = best {
        centred_text(&format!("best {}   (+{:.2}s)", format_time(best), time - best), height * 0.36, 28.0, DIM);
    }

    // Splits, laid out in columns so a long course still fits on one screen.
    let columns = 4;
    let start_y = height * 0.46;
    for (index, split) in splits.iter().enumerate() {
        let column = index % columns;
        let row = index / columns;
        let x = screen_width() * 0.5 - 380.0 + column as f32 * 200.0;
        let y = start_y + row as f32 * 30.0;
        draw_text(format!("{:>2}  {}", index + 1, format_time(*split)), x, y, 24.0, DIM);
    }

    centred_text("[ENTER] same seed    [TAB] new seed    [M] menu", height * 0.86, 26.0, DIM);
}

/// Full-screen dim, so menu text stays readable over the world behind it.
fn draw_overlay() {
    draw_rectangle(0.0, 0.0, screen_width(), screen_height(), Color::new(0.03, 0.04, 0.07, 0.72));
}

/// The F1 diagnostic panel.
fn draw_debug(debug: &DebugInfo) {
    let (x, y) = (16.0, 124.0);
    draw_panel(x, y, 300.0, 150.0);

    let lines = [
        format!("throttle  {:+.2}", debug.throttle),
        format!("steer     {:+.2}", debug.steer),
        format!("boost     {}  ({:.0}%)", debug.boost, debug.boost_charge * 100.0),
        format!("handbrake {}", debug.handbrake),
        format!("wheels    {} / 4 grounded", debug.grounded),
        format!("at        {:.0}, {:.0}, {:.0}", debug.position.x, debug.position.y, debug.position.z),
    ];
    for (index, line) in lines.iter().enumerate() {
        draw_text(line, x + 14.0, y + 28.0 + index as f32 * 21.0, 20.0, INK);
    }
}

/// Boost tank, drawn as a bar that brightens while the boost is lit.
fn draw_boost_bar(x: f32, y: f32, w: f32, h: f32, charge: f32, lit: bool) {
    draw_rectangle(x, y, w, h, Color::new(0.0, 0.0, 0.0, 0.45));
    let fill = if lit { Color::new(1.0, 0.55, 0.15, 1.0) } else { Color::new(0.35, 0.72, 1.0, 0.9) };
    draw_rectangle(x, y, w * charge.clamp(0.0, 1.0), h, fill);
    draw_rectangle_lines(x, y, w, h, 2.0, Color::new(1.0, 1.0, 1.0, 0.35));
    draw_text("BOOST", x + w + 8.0, y + h, 16.0, DIM);
}

fn draw_panel(x: f32, y: f32, w: f32, h: f32) {
    draw_rectangle(x, y, w, h, PANEL);
}

fn centred_text(text: &str, y: f32, size: f32, colour: Color) {
    let measured = measure_text(text, None, size as u16, 1.0);
    draw_text(text, (screen_width() - measured.width) * 0.5, y, size, colour);
}
