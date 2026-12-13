//! Heads-up display and menu screens.
//!
//! All 2D, drawn after the world with the default camera. The HUD is given a
//! plain snapshot of what it needs rather than a reference to the game state, so
//! it stays a pure function of the frame and can be reasoned about on its own.

use macroquad::camera::Camera3D;
use macroquad::math::Vec3;
use macroquad::prelude::*;
use macroquad::text::Font;

use crate::camera::project;
use crate::records::format_time;

mod flare;
mod menus;
mod minimap;
mod options;
mod picker;
mod showroom;
mod touch;

pub use flare::draw_sun_flare;
pub use menus::{
    draw_banner, draw_field_view_hud, draw_loading, draw_results, ordinal, warm_font, PauseView,
};
use minimap::draw_minimap;
pub use options::{draw_options, OptionsRow, OptionsView};
pub use picker::{draw_picker, PickerTile, PickerView, TileStatus};
pub use showroom::{
    draw_select, draw_track, select_layout, SelectItem, SelectLayout, SelectView, TrackFacts,
    TrackMap, TrackName, TrackView,
};
pub use touch::{draw_drive_pad, draw_touch_buttons, DrivePad};

const PANEL: Color = Color::new(0.05, 0.06, 0.09, 0.55);
const INK: Color = Color::new(0.96, 0.97, 1.0, 1.0);
const DIM: Color = Color::new(0.70, 0.75, 0.82, 1.0);
const ACCENT: Color = Color::new(1.0, 0.82, 0.20, 1.0);
const GOOD: Color = Color::new(0.45, 0.92, 0.55, 1.0);

/// The interface's two typefaces: a heavy display face (Impact) for titles,
/// banners and the big numbers, and a plain body face (Arial) for help text,
/// labels and readouts, which Impact turns into a smudge at small sizes.
/// Either may be missing on a given machine; each falls back to the other,
/// and with neither the HUD still works on macroquad's built-in font.
#[derive(Clone, Default)]
pub struct Fonts {
    pub display: Option<Font>,
    pub body: Option<Font>,
}

/// Text this size and up is a headline and gets the display face.
const DISPLAY_SIZE: f32 = 32.0;

impl Fonts {
    pub fn display(&self) -> Option<&Font> {
        self.display.as_ref().or(self.body.as_ref())
    }

    pub fn body(&self) -> Option<&Font> {
        self.body.as_ref().or(self.display.as_ref())
    }

    /// The face for text drawn at `size`: headlines in the display face,
    /// everything smaller in the body face.
    fn for_size(&self, size: f32) -> Option<&Font> {
        if size >= DISPLAY_SIZE {
            self.display()
        } else {
            self.body()
        }
    }
}

/// Draws in whichever of [`Fonts`] suits `size`.
fn text(s: &str, x: f32, y: f32, size: f32, colour: Color, fonts: &Fonts) {
    draw_text_ex(
        s,
        x,
        y,
        TextParams {
            font: fonts.for_size(size),
            font_size: size as u16,
            font_scale: 1.0,
            color: colour,
            ..Default::default()
        },
    );
}

fn text_width(s: &str, size: f32, fonts: &Fonts) -> f32 {
    measure_text(s, fonts.for_size(size), size as u16, 1.0).width
}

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
/// The road race's map: the route, where everyone is, the gate to make for.
pub struct Minimap<'a> {
    pub line: &'a [Vec2],
    /// Where the lap passes over itself: the upper stretch, drawn over the
    /// rest so it reads on top.
    pub over: &'a [Vec<Vec2>],
    pub player: Vec2,
    pub rivals: Vec<(Vec2, Color)>,
    pub target: Option<Vec2>,
}

pub struct HudInfo<'a> {
    pub minimap: Option<Minimap<'a>>,
    /// The player's place and the field size, in a road race with rivals.
    pub position: Option<(usize, usize)>,
    pub clock: f32,
    pub speed_kmh: f32,
    pub flags_taken: usize,
    pub flags_total: usize,
    /// What a checkpoint is called, for the distance readout.
    pub target_noun: &'a str,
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
    /// The pause menu, while the race is paused.
    pub pause: Option<PauseView>,
    /// The display fonts, when one could be loaded from the system.
    pub fonts: &'a Fonts,
}

pub fn draw_race_hud(info: &HudInfo) {
    let width = screen_width();
    let height = screen_height();
    let fonts = info.fonts;

    if let Some(target) = info.target {
        draw_target_marker(info, target);
    }

    // --- Clock, top left ----------------------------------------------------
    draw_panel(16.0, 16.0, 250.0, 92.0);
    text(&format_time(info.clock), 28.0, 62.0, 48.0, INK, fonts);
    let best = match info.best {
        Some(best) => format!("BEST {}", format_time(best)),
        None => "BEST  --:--".to_string(),
    };
    text(&best, 30.0, 90.0, 22.0, DIM, fonts);

    // --- Position, under the clock -----------------------------------------
    if let Some((place, field)) = info.position {
        draw_panel(16.0, 116.0, 250.0, 64.0);
        let colour = if place == 1 { GOOD } else { INK };
        text(&ordinal(place), 28.0, 162.0, 44.0, colour, fonts);
        text(&format!("of {field}"), 130.0, 160.0, 26.0, DIM, fonts);
    }

    if let Some(map) = &info.minimap {
        draw_minimap(map, width - 236.0, 124.0, 220.0);
    }

    // --- Flags, top right ---------------------------------------------------
    let panel_x = width - 236.0;
    draw_panel(panel_x, 16.0, 220.0, 92.0);
    text(
        &format!("{} / {}", info.flags_taken, info.flags_total),
        panel_x + 14.0,
        62.0,
        44.0,
        ACCENT,
        fonts,
    );
    if let Some(target) = info.target {
        let distance = (Vec3::new(target.x, 0.0, target.z)
            - Vec3::new(info.buggy.x, 0.0, info.buggy.z))
        .length();
        text(
            &format!("{distance:.0} m to {}", info.target_noun),
            panel_x + 16.0,
            90.0,
            22.0,
            DIM,
            fonts,
        );
    } else {
        text("course complete", panel_x + 16.0, 90.0, 22.0, GOOD, fonts);
    }

    // --- Speed and boost, bottom left ---------------------------------------
    draw_panel(16.0, height - 104.0, 226.0, 88.0);
    text(
        &format!("{:.0}", info.speed_kmh),
        28.0,
        height - 48.0,
        54.0,
        INK,
        fonts,
    );
    text("km/h", 130.0, height - 50.0, 26.0, DIM, fonts);
    draw_boost_bar(
        28.0,
        height - 36.0,
        202.0,
        12.0,
        info.boost,
        info.boosting,
        fonts,
    );

    // --- Seed and camera, bottom right --------------------------------------
    let footer = format!(
        "SEED {}   [{}]   {:.0} fps",
        info.seed, info.camera_label, info.fps
    );
    let width_px = text_width(&footer, 20.0, fonts);
    text(
        &footer,
        width - width_px - 24.0,
        height - 26.0,
        20.0,
        DIM,
        fonts,
    );

    // --- Airtime ------------------------------------------------------------
    if info.airtime > 0.35 {
        let label = format!("AIR {:.1}s", info.airtime);
        let width_px = text_width(&label, 32.0, fonts);
        text(
            &label,
            (width - width_px) * 0.5,
            height * 0.30,
            32.0,
            ACCENT,
            fonts,
        );
    }

    // --- Transient banner ---------------------------------------------------
    if let Some((label, remaining)) = &info.message {
        // Fade out over the last half second so messages do not just vanish.
        let alpha = (remaining / 0.5).clamp(0.0, 1.0);
        let width_px = text_width(label, 56.0, fonts);
        let colour = Color::new(ACCENT.r, ACCENT.g, ACCENT.b, alpha);
        text(
            label,
            (width - width_px) * 0.5,
            height * 0.22,
            56.0,
            colour,
            fonts,
        );
    }

    if let Some(debug) = &info.debug {
        draw_debug(debug, fonts);
    }

    if let Some(pause) = &info.pause {
        menus::draw_pause(pause, fonts);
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
        draw_triangle(
            arrow(22.0, 0.0),
            arrow(20.0, 2.4),
            arrow(20.0, -2.4),
            ACCENT,
        );
    } else {
        draw_circle_lines(x, y, 18.0, 3.0, ACCENT);
        draw_circle(x, y, 5.0, ACCENT);
    }
}

/// Full-screen dim, so menu text stays readable over the world behind it.
fn draw_overlay() {
    draw_rectangle(
        0.0,
        0.0,
        screen_width(),
        screen_height(),
        Color::new(0.03, 0.04, 0.07, 0.72),
    );
}

/// The F1 diagnostic panel.
fn draw_debug(debug: &DebugInfo, fonts: &Fonts) {
    let (x, y) = (16.0, 124.0);
    draw_panel(x, y, 300.0, 150.0);

    let lines = [
        format!("throttle  {:+.2}", debug.throttle),
        format!("steer     {:+.2}", debug.steer),
        format!(
            "boost     {}  ({:.0}%)",
            debug.boost,
            debug.boost_charge * 100.0
        ),
        format!("handbrake {}", debug.handbrake),
        format!("wheels    {} / 4 grounded", debug.grounded),
        format!(
            "at        {:.0}, {:.0}, {:.0}",
            debug.position.x, debug.position.y, debug.position.z
        ),
    ];
    for (index, line) in lines.iter().enumerate() {
        text(
            line,
            x + 14.0,
            y + 28.0 + index as f32 * 21.0,
            20.0,
            INK,
            fonts,
        );
    }
}

/// Boost tank, drawn as a bar that brightens while the boost is lit.
fn draw_boost_bar(x: f32, y: f32, w: f32, h: f32, charge: f32, lit: bool, fonts: &Fonts) {
    draw_rectangle(x, y, w, h, Color::new(0.0, 0.0, 0.0, 0.45));
    let fill = if lit {
        Color::new(1.0, 0.55, 0.15, 1.0)
    } else {
        Color::new(0.35, 0.72, 1.0, 0.9)
    };
    draw_rectangle(x, y, w * charge.clamp(0.0, 1.0), h, fill);
    draw_rectangle_lines(x, y, w, h, 2.0, Color::new(1.0, 1.0, 1.0, 0.35));
    text("BOOST", x + w + 8.0, y + h, 16.0, DIM, fonts);
}

fn draw_panel(x: f32, y: f32, w: f32, h: f32) {
    draw_rectangle(x, y, w, h, PANEL);
}

fn centred_text(s: &str, y: f32, size: f32, colour: Color, fonts: &Fonts) {
    let width_px = text_width(s, size, fonts);
    text(s, (screen_width() - width_px) * 0.5, y, size, colour, fonts);
}

#[cfg(test)]
mod ordinal_tests {
    use super::ordinal;

    #[test]
    fn places_read_as_english_ordinals() {
        let read: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101].map(ordinal).to_vec();
        assert_eq!(
            read,
            ["1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st"]
        );
    }
}
