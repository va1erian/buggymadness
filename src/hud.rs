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
use crate::course::Mode;
use crate::records::format_time;

const PANEL: Color = Color::new(0.05, 0.06, 0.09, 0.55);
const INK: Color = Color::new(0.96, 0.97, 1.0, 1.0);
const DIM: Color = Color::new(0.70, 0.75, 0.82, 1.0);
const ACCENT: Color = Color::new(1.0, 0.82, 0.20, 1.0);
const GOOD: Color = Color::new(0.45, 0.92, 0.55, 1.0);

/// Draws with the display font when one loaded, falling back to macroquad's
/// built-in font otherwise - so a machine with neither Impact nor any of the
/// fallbacks installed still gets a working HUD, just not the styled one.
fn text(s: &str, x: f32, y: f32, size: f32, colour: Color, font: Option<&Font>) {
    draw_text_ex(
        s,
        x,
        y,
        TextParams {
            font,
            font_size: size as u16,
            font_scale: 1.0,
            color: colour,
            ..Default::default()
        },
    );
}

fn text_width(s: &str, size: f32, font: Option<&Font>) -> f32 {
    measure_text(s, font, size as u16, 1.0).width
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
    /// What a flag is called in the current mode, for the distance readout.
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
    pub paused: bool,
    /// The display font, when one could be loaded from the system.
    pub font: Option<&'a Font>,
}

pub fn draw_race_hud(info: &HudInfo) {
    let width = screen_width();
    let height = screen_height();
    let font = info.font;

    if let Some(target) = info.target {
        draw_target_marker(info, target);
    }

    // --- Clock, top left ----------------------------------------------------
    draw_panel(16.0, 16.0, 250.0, 92.0);
    text(&format_time(info.clock), 28.0, 62.0, 48.0, INK, font);
    let best = match info.best {
        Some(best) => format!("BEST {}", format_time(best)),
        None => "BEST  --:--".to_string(),
    };
    text(&best, 30.0, 90.0, 22.0, DIM, font);

    // --- Position, under the clock -----------------------------------------
    if let Some((place, field)) = info.position {
        draw_panel(16.0, 116.0, 250.0, 64.0);
        let colour = if place == 1 { GOOD } else { INK };
        text(&ordinal(place), 28.0, 162.0, 44.0, colour, font);
        text(&format!("of {field}"), 130.0, 160.0, 26.0, DIM, font);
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
        font,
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
            font,
        );
    } else {
        text("course complete", panel_x + 16.0, 90.0, 22.0, GOOD, font);
    }

    // --- Speed and boost, bottom left ---------------------------------------
    draw_panel(16.0, height - 104.0, 226.0, 88.0);
    text(
        &format!("{:.0}", info.speed_kmh),
        28.0,
        height - 48.0,
        54.0,
        INK,
        font,
    );
    text("km/h", 130.0, height - 50.0, 26.0, DIM, font);
    draw_boost_bar(
        28.0,
        height - 36.0,
        202.0,
        12.0,
        info.boost,
        info.boosting,
        font,
    );

    // --- Seed and camera, bottom right --------------------------------------
    let footer = format!(
        "SEED {}   [{}]   {:.0} fps",
        info.seed, info.camera_label, info.fps
    );
    let width_px = text_width(&footer, 20.0, font);
    text(
        &footer,
        width - width_px - 24.0,
        height - 26.0,
        20.0,
        DIM,
        font,
    );

    // --- Airtime ------------------------------------------------------------
    if info.airtime > 0.35 {
        let label = format!("AIR {:.1}s", info.airtime);
        let width_px = text_width(&label, 32.0, font);
        text(
            &label,
            (width - width_px) * 0.5,
            height * 0.30,
            32.0,
            ACCENT,
            font,
        );
    }

    // --- Transient banner ---------------------------------------------------
    if let Some((label, remaining)) = &info.message {
        // Fade out over the last half second so messages do not just vanish.
        let alpha = (remaining / 0.5).clamp(0.0, 1.0);
        let width_px = text_width(label, 56.0, font);
        let colour = Color::new(ACCENT.r, ACCENT.g, ACCENT.b, alpha);
        text(
            label,
            (width - width_px) * 0.5,
            height * 0.22,
            56.0,
            colour,
            font,
        );
    }

    if let Some(debug) = &info.debug {
        draw_debug(debug, font);
    }

    if info.paused {
        draw_overlay();
        centred_text("PAUSED", height * 0.44, 72.0, INK, font);
        centred_text(
            "[ESC] resume    [R] restart    [M] menu",
            height * 0.52,
            26.0,
            DIM,
            font,
        );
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

// ---------------------------------------------------------------------------
// Menus
// ---------------------------------------------------------------------------

/// Title screen with the seed being typed in.
pub fn draw_title(
    mode: Mode,
    seed_input: &str,
    best: Option<f32>,
    blink: bool,
    font: Option<&Font>,
) {
    let height = screen_height();
    draw_overlay();

    centred_text("BUGGY MADNESS", height * 0.22, 84.0, ACCENT, font);
    centred_text(mode.tagline(), height * 0.29, 26.0, DIM, font);
    centred_text(
        &format!("< {} >", mode.label()),
        height * 0.37,
        36.0,
        ACCENT,
        font,
    );

    let cursor = if blink { "_" } else { " " };
    centred_text(
        &format!("SEED  {seed_input}{cursor}"),
        height * 0.45,
        48.0,
        INK,
        font,
    );
    match best {
        Some(best) => centred_text(
            &format!("best on this seed  {}", format_time(best)),
            height * 0.51,
            26.0,
            GOOD,
            font,
        ),
        None => centred_text("no record on this seed yet", height * 0.51, 26.0, DIM, font),
    }

    centred_text(
        "[ENTER] drive    [M] mode    [0-9 / BACKSPACE] edit seed    [TAB] random",
        height * 0.64,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "W / S  throttle and brake        A / D  steer",
        height * 0.72,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "SHIFT  boost (recharges)         SPACE  handbrake",
        height * 0.76,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "airborne: W / S pitch, A / D roll",
        height * 0.80,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "R  respawn     C  camera     F1  input debug     F3  noclip     F12  free mouse     ESC  pause",
        height * 0.84,
        24.0,
        DIM,
        font,
    );
    centred_text(
        "AZERTY: Z Q S D and the arrow keys also work",
        height * 0.88,
        22.0,
        DIM,
        font,
    );
}

/// Rasterises every printable ASCII glyph at every size the HUD draws text
/// at, up front. macroquad otherwise does it the first time each glyph
/// appears at each size - the first "CHECKPOINT 7" banner, say - and the
/// atlas update that comes with it stalled that frame for 20 ms.
pub fn warm_font(font: Option<&Font>) {
    // Every size passed to `text`/`centred_text`/`text_width` in this file;
    // a new size added there belongs here too.
    const SIZES: &[u16] = &[
        16, 18, 20, 22, 24, 26, 28, 30, 32, 36, 40, 44, 48, 54, 56, 62, 72, 84, 88,
    ];
    let glyphs: Vec<char> = (' '..='~').collect();
    let font = font.cloned().unwrap_or_else(get_default_font);
    for &size in SIZES {
        font.populate_font_cache(&glyphs, size);
    }
}

/// The loading screen, while a world is generated: what is happening, and
/// a bar for how far along it is.
pub fn draw_loading(seed: u64, stage: &str, fraction: f32, time: f32, font: Option<&Font>) {
    clear_background(Color::new(0.05, 0.06, 0.08, 1.0));
    let (width, height) = (screen_width(), screen_height());
    centred_text("BUGGY MADNESS", height * 0.34, 72.0, ACCENT, font);
    centred_text(
        &format!("generating seed {seed}"),
        height * 0.42,
        28.0,
        DIM,
        font,
    );
    let dots = ".".repeat(1 + (time * 2.5) as usize % 3);
    centred_text(&format!("{stage}{dots:<3}"), height * 0.55, 30.0, INK, font);

    let bar_w = (width * 0.4).clamp(240.0, 640.0);
    let (x, y, h) = ((width - bar_w) * 0.5, height * 0.6, 10.0);
    draw_rectangle(x, y, bar_w, h, Color::new(1.0, 1.0, 1.0, 0.12));
    draw_rectangle(x, y, bar_w * fraction.clamp(0.0, 1.0), h, ACCENT);
}

/// Results screen shown once the last flag is taken.
/// "1st", "2nd", "3rd", "4th"...
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

pub fn draw_results(
    position: Option<(usize, usize)>,
    time: f32,
    best: Option<f32>,
    record: bool,
    splits: &[f32],
    font: Option<&Font>,
) {
    let height = screen_height();
    draw_overlay();

    let headline = match position {
        Some((1, _)) => "YOU WIN!".to_string(),
        Some((place, field)) => format!("FINISHED {} OF {field}", ordinal(place).to_uppercase()),
        None => "COURSE COMPLETE".to_string(),
    };
    let colour = if matches!(position, Some((1, _))) {
        GOOD
    } else {
        INK
    };
    centred_text(&headline, height * 0.16, 62.0, colour, font);
    centred_text(&format_time(time), height * 0.29, 88.0, ACCENT, font);

    if record {
        centred_text("NEW RECORD", height * 0.36, 40.0, GOOD, font);
    } else if let Some(best) = best {
        centred_text(
            &format!("best {}   (+{:.2}s)", format_time(best), time - best),
            height * 0.36,
            28.0,
            DIM,
            font,
        );
    }

    // Splits, laid out in columns so a long course still fits on one screen.
    let columns = 4;
    let start_y = height * 0.46;
    for (index, split) in splits.iter().enumerate() {
        let column = index % columns;
        let row = index / columns;
        let x = screen_width() * 0.5 - 380.0 + column as f32 * 200.0;
        let y = start_y + row as f32 * 30.0;
        text(
            &format!("{:>2}  {}", index + 1, format_time(*split)),
            x,
            y,
            24.0,
            DIM,
            font,
        );
    }

    centred_text(
        "[ENTER] same seed    [TAB] new seed    [M] menu",
        height * 0.86,
        26.0,
        DIM,
        font,
    );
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
fn draw_debug(debug: &DebugInfo, font: Option<&Font>) {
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
            font,
        );
    }
}

/// Boost tank, drawn as a bar that brightens while the boost is lit.
fn draw_boost_bar(x: f32, y: f32, w: f32, h: f32, charge: f32, lit: bool, font: Option<&Font>) {
    draw_rectangle(x, y, w, h, Color::new(0.0, 0.0, 0.0, 0.45));
    let fill = if lit {
        Color::new(1.0, 0.55, 0.15, 1.0)
    } else {
        Color::new(0.35, 0.72, 1.0, 0.9)
    };
    draw_rectangle(x, y, w * charge.clamp(0.0, 1.0), h, fill);
    draw_rectangle_lines(x, y, w, h, 2.0, Color::new(1.0, 1.0, 1.0, 0.35));
    text("BOOST", x + w + 8.0, y + h, 16.0, DIM, font);
}

fn draw_panel(x: f32, y: f32, w: f32, h: f32) {
    draw_rectangle(x, y, w, h, PANEL);
}

/// HUD for the F4 field inspector: which layer is showing and how to move
/// between them. Deliberately plain - this is a debugging tool, not something
/// a player driving the course is meant to see.
pub fn draw_field_view_hud(layer_label: &str, font: Option<&Font>) {
    let width = screen_width();
    let height = screen_height();

    draw_panel(0.0, 0.0, width, 56.0);
    centred_text(
        &format!("FIELD VIEW - {layer_label}"),
        38.0,
        30.0,
        ACCENT,
        font,
    );

    draw_panel(0.0, height - 40.0, width, 40.0);
    text(
        "F4 close field view    Tab next layer",
        16.0,
        height - 14.0,
        18.0,
        DIM,
        font,
    );
}

fn centred_text(s: &str, y: f32, size: f32, colour: Color, font: Option<&Font>) {
    let width_px = text_width(s, size, font);
    text(s, (screen_width() - width_px) * 0.5, y, size, colour, font);
}

// ---------------------------------------------------------------------------
// Sun flare
// ---------------------------------------------------------------------------

/// A basic screen-space lens flare: a bright core over the sun's projected
/// position, a soft corona around it, and a handful of ghost circles strung
/// out along the line to the screen centre - the classic look of light
/// bouncing around inside a camera lens.
///
/// There is no occlusion test against the terrain or the buggy, so the flare
/// stays visible even when the sun itself is behind a hill. That is the
/// "basic" in the name: a proper flare would sample visibility the way the
/// shadow map does, but that is a lot of machinery for a cosmetic glint that
/// is on screen for a couple of seconds either side of a strong bank.
pub fn draw_sun_flare(camera: &Camera3D, sun_direction: Vec3, sun_color: Vec3) {
    // Far enough that the flare's own position never matters, only its
    // direction from the camera - the point of a sun.
    let far_point = camera.position + sun_direction * 900.0;
    let Some((nx, ny)) = project(camera, far_point) else {
        return;
    };
    // A little slack past the edges: a flare half off-screen still throws
    // ghosts across the visible half, so clipping it at the frame edge would
    // cut the effect off just as it starts to matter.
    if !(-0.2..1.2).contains(&nx) || !(-0.2..1.2).contains(&ny) {
        return;
    }

    let width = screen_width();
    let height = screen_height();
    let sun = Vec2::new(nx * width, ny * height);
    let centre = Vec2::new(width * 0.5, height * 0.5);
    let colour = Color::new(
        sun_color.x.min(2.0) / 2.0,
        sun_color.y.min(2.0) / 2.0,
        sun_color.z.min(2.0) / 2.0,
        1.0,
    );

    // Fades out as the sun nears the screen edge, so it does not pop in and
    // out as the camera pans past its projected position.
    let edge = ((nx - 0.5).abs() * 2.0).max((ny - 0.5).abs() * 2.0);
    let visibility = 1.0 - smoothstep(0.75, 1.15, edge);
    if visibility <= 0.0 {
        return;
    }

    // Corona, widest and dimmest first so the layers blend instead of
    // stacking into a hard-edged blob.
    for (radius, alpha) in [(140.0, 0.05), (70.0, 0.10), (34.0, 0.22)] {
        draw_circle(
            sun.x,
            sun.y,
            radius,
            Color::new(colour.r, colour.g, colour.b, alpha * visibility),
        );
    }
    // Bright core.
    draw_circle(
        sun.x,
        sun.y,
        11.0,
        Color::new(1.0, 0.98, 0.92, 0.9 * visibility),
    );

    // Ghost circles: ordinary lens flare artefacts, strung out along the line
    // through the screen centre at fractions of the sun's own offset from it.
    let to_centre = centre - sun;
    for (t, radius, alpha) in [
        (0.35, 18.0, 0.16),
        (0.55, 10.0, 0.14),
        (0.80, 26.0, 0.10),
        (1.15, 14.0, 0.12),
    ] {
        let pos = sun + to_centre * t;
        draw_circle(
            pos.x,
            pos.y,
            radius,
            Color::new(colour.r, colour.g, colour.b, alpha * visibility),
        );
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The minimap: the circuit scaled into a `size` square panel at `(x, y)`,
/// north up, with a dot for every car - the player's larger and ringed - and
/// the gate being hunted.
pub fn draw_minimap(map: &Minimap, x: f32, y: f32, size: f32) {
    if map.line.len() < 2 {
        return;
    }
    draw_panel(x, y, size, size);
    let (mut lo, mut hi) = (map.line[0], map.line[0]);
    for p in map.line {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let pad = 14.0;
    let span = (hi - lo).max_element().max(1.0);
    let scale = (size - pad * 2.0) / span;
    let offset = Vec2::new(
        x + pad + ((size - pad * 2.0) - (hi.x - lo.x) * scale) * 0.5,
        y + pad + ((size - pad * 2.0) - (hi.y - lo.y) * scale) * 0.5,
    );
    let to_screen = |p: Vec2| offset + (p - lo) * scale;
    let track = Color::new(0.85, 0.87, 0.92, 0.85);
    for pair in map.line.windows(2) {
        let (a, b) = (to_screen(pair[0]), to_screen(pair[1]));
        draw_line(a.x, a.y, b.x, b.y, 3.0, track);
    }
    let (a, b) = (
        to_screen(map.line[map.line.len() - 1]),
        to_screen(map.line[0]),
    );
    draw_line(a.x, a.y, b.x, b.y, 3.0, track);
    if let Some(target) = map.target {
        let t = to_screen(target);
        draw_circle(t.x, t.y, 5.0, ACCENT);
    }
    for &(p, colour) in &map.rivals {
        let q = to_screen(p);
        draw_circle(q.x, q.y, 4.0, colour);
    }
    let me = to_screen(map.player);
    draw_circle(me.x, me.y, 6.5, Color::new(0.05, 0.05, 0.08, 1.0));
    draw_circle(me.x, me.y, 5.0, WHITE);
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
