//! Touchscreen input: the on-screen driving pad and tappable buttons.
//!
//! Buttons are laid out by pure functions of the screen size, shared by the
//! update that hit-tests them and the HUD that draws them, so the two can
//! never disagree about where a button is.

use macroquad::input::{touches, Touch as Point, TouchPhase};
use macroquad::math::{Circle, Rect, Vec2};

use super::{Action, MenuAction};
use crate::vehicle::Controls;

/// What tapping a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tap {
    /// The same as the menu action's key or pad button.
    Menu(MenuAction),
    /// The same as the gameplay action's binding.
    Game(Action),
    /// Types a digit on the end of the title screen's seed.
    Digit(char),
    /// Erases the seed's last digit.
    Erase,
    /// Picks entry `n` of a menu list outright.
    Item(usize),
}

/// A tappable button.
pub(crate) struct TouchButton {
    pub(crate) rect: Rect,
    pub(crate) label: String,
    pub(crate) tap: Tap,
    /// Drawn brighter: the thing most people want to press.
    pub(crate) primary: bool,
}

impl TouchButton {
    pub(crate) fn new(rect: Rect, label: impl Into<String>, tap: Tap) -> Self {
        Self {
            rect,
            label: label.into(),
            tap,
            primary: false,
        }
    }
}

/// Where the driving pad's controls sit on a screen of a given size.
pub(crate) struct RaceLayout {
    pub(crate) gas: Circle,
    pub(crate) brake: Circle,
    pub(crate) boost: Circle,
    pub(crate) drift: Circle,
    /// Touches that start in here grab the steering stick.
    pub(crate) stick_zone: Rect,
    /// Where the stick is drawn while nobody is holding it.
    pub(crate) stick_rest: Vec2,
    /// How far the thumb travels for full lock.
    pub(crate) stick_radius: f32,
    /// Camera, pause and respawn, along the top.
    pub(crate) buttons: Vec<TouchButton>,
}

/// Scale for touch targets: sized for a 720-pixel-tall screen, and never
/// shrunk below that, so a thumb can still find them on a small window.
pub(crate) fn ui_scale(height: f32) -> f32 {
    (height / 720.0).max(1.0)
}

pub(crate) fn race_layout(width: f32, height: f32) -> RaceLayout {
    let u = ui_scale(height);
    let circle = |x: f32, y: f32, r: f32| Circle::new(x, y, r);
    let top = |offset: f32, w: f32| Rect::new(width * 0.5 + offset * u, 16.0 * u, w * u, 60.0 * u);
    RaceLayout {
        // A 2x2 block low enough to stay clear of the road race's minimap.
        gas: circle(width - 120.0 * u, height - 150.0 * u, 70.0 * u),
        brake: circle(width - 290.0 * u, height - 130.0 * u, 58.0 * u),
        boost: circle(width - 120.0 * u, height - 300.0 * u, 50.0 * u),
        drift: circle(width - 290.0 * u, height - 280.0 * u, 50.0 * u),
        stick_zone: Rect::new(0.0, height * 0.2, width * 0.45, height * 0.8),
        stick_rest: Vec2::new(210.0 * u, height - 250.0 * u),
        stick_radius: 90.0 * u,
        buttons: vec![
            TouchButton::new(top(-195.0, 125.0), "CAMERA", Tap::Game(Action::Camera)),
            TouchButton::new(top(-55.0, 110.0), "PAUSE", Tap::Game(Action::Pause)),
            TouchButton::new(top(70.0, 125.0), "RESET", Tap::Game(Action::Respawn)),
        ],
    }
}

/// A row of equal buttons centred across the screen at height `y`; the first
/// is the primary one.
pub(crate) fn button_row(
    width: f32,
    y: f32,
    size: Vec2,
    gap: f32,
    items: Vec<(String, Tap)>,
) -> Vec<TouchButton> {
    let count = items.len() as f32;
    let total = size.x * count + gap * (count - 1.0);
    let left = (width - total) * 0.5;
    items
        .into_iter()
        .enumerate()
        .map(|(i, (label, tap))| {
            let x = left + i as f32 * (size.x + gap);
            TouchButton::new(Rect::new(x, y, size.x, size.y), label, tap)
        })
        .collect()
}

/// The thumb on the steering stick.
#[derive(Clone, Copy)]
struct Stick {
    id: u64,
    origin: Vec2,
    at: Vec2,
}

/// Fingers on the screen this frame.
#[derive(Default)]
pub(crate) struct Touch {
    points: Vec<Point>,
    /// Fingers that came down this frame.
    fresh: Vec<Point>,
    stick: Option<Stick>,
    /// Where each finger on the glass came down.
    starts: Vec<(u64, Vec2)>,
    /// A sideways swipe finished this frame - see [`swipe_of`].
    swipe: Option<i32>,
}

/// A swipe this far sideways, in 720-line pixels (see [`ui_scale`]), pages.
const SWIPE_MIN: f32 = 90.0;

/// Whether a finger that came down at `from` and lifted at `to` swiped
/// sideways: at least `min` across and mostly across rather than down.
/// 1 for a finger moving left - on to what lies to the right - -1 for right.
pub(crate) fn swipe_of(from: Vec2, to: Vec2, min: f32) -> Option<i32> {
    let d = to - from;
    (d.x.abs() >= min && d.x.abs() > d.y.abs() * 2.0).then_some(if d.x < 0.0 { 1 } else { -1 })
}

/// Whether a touch is still on the glass.
fn is_down(touch: &Point) -> bool {
    !matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled)
}

/// The touches in `now` that were not down in `before`. macroquad keeps only
/// a touch's latest phase, so a tap that lands and lifts (or lands and moves)
/// inside one frame never reads as `Started`; a finger is new if it was not
/// down last frame.
fn new_touches(before: &[Point], now: &[Point]) -> Vec<Point> {
    now.iter()
        .filter(|t| {
            t.phase == TouchPhase::Started
                || !before.iter().any(|old| old.id == t.id && is_down(old))
        })
        .cloned()
        .collect()
}

impl Touch {
    /// Reads this frame's touches.
    pub(crate) fn poll(&mut self) {
        let points = touches();
        self.fresh = new_touches(&self.points, &points);
        self.points = points;
        for t in &self.fresh {
            self.starts.retain(|(id, _)| *id != t.id);
            self.starts.push((t.id, t.position));
        }
        let min = SWIPE_MIN * ui_scale(macroquad::window::screen_height());
        self.swipe = None;
        let points = &self.points;
        let mut swipe = None;
        self.starts
            .retain(|&(id, from)| match points.iter().find(|t| t.id == id) {
                Some(t) if is_down(t) => true,
                Some(t) => {
                    swipe = swipe.or(swipe_of(from, t.position, min));
                    false
                }
                None => false,
            });
        self.swipe = swipe;
        if let Some(stick) = &mut self.stick {
            match self.points.iter().find(|t| t.id == stick.id) {
                Some(t) if is_down(t) => stick.at = t.position,
                _ => self.stick = None,
            }
        }
    }

    /// The sideways swipe that ended this frame, if one did.
    pub(crate) fn swipe(&self) -> Option<i32> {
        self.swipe
    }

    /// Whether any finger came down this frame - the cue to show the touch
    /// controls again after a pad or keyboard had them hidden.
    pub(crate) fn active(&self) -> bool {
        !self.fresh.is_empty()
    }

    /// What the buttons a finger came down on this frame do.
    pub(crate) fn tapped(&self, buttons: &[TouchButton]) -> Vec<Tap> {
        buttons
            .iter()
            .filter(|b| self.fresh.iter().any(|t| b.rect.contains(t.position)))
            .map(|b| b.tap)
            .collect()
    }

    pub(crate) fn is_held(&self, circle: &Circle) -> bool {
        self.points
            .iter()
            .any(|t| is_down(t) && circle.contains(&t.position))
    }

    /// The driving pad's controls this frame, grabbing the stick for a new
    /// finger in its zone.
    pub(crate) fn drive(&mut self, layout: &RaceLayout) -> Controls {
        if self.stick.is_none() {
            let over_button = |p: Vec2| layout.buttons.iter().any(|b| b.rect.contains(p));
            self.stick = self
                .fresh
                .iter()
                .find(|t| {
                    is_down(t) && layout.stick_zone.contains(t.position) && !over_button(t.position)
                })
                .map(|t| Stick {
                    id: t.id,
                    origin: t.position,
                    at: t.position,
                });
        }
        let steer = self.stick.map_or(0.0, |s| {
            stick_steer(s.at.x - s.origin.x, layout.stick_radius)
        });
        let pedal = |circle: &Circle| if self.is_held(circle) { 1.0 } else { 0.0 };
        let throttle = pedal(&layout.gas) - pedal(&layout.brake);
        Controls {
            throttle,
            steer,
            handbrake: self.is_held(&layout.drift),
            boost: self.is_held(&layout.boost),
            air_pitch: throttle,
        }
    }

    /// The stick's origin and the thumb, while one is on it.
    pub(crate) fn stick(&self) -> Option<(Vec2, Vec2)> {
        self.stick.map(|s| (s.origin, s.at))
    }

    /// Lets go of the stick, so a finger left down from a menu tap does not
    /// start the race steering.
    pub(crate) fn release_stick(&mut self) {
        self.stick = None;
    }
}

/// Steering from the thumb's sideways travel: a small dead band so resting a
/// thumb does not wander, then linear to full lock at `radius`.
fn stick_steer(dx: f32, radius: f32) -> f32 {
    let dead = radius * 0.08;
    if dx.abs() < dead {
        return 0.0;
    }
    ((dx.abs() - dead) / (radius - dead)).min(1.0) * dx.signum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(id: u64, phase: TouchPhase) -> Point {
        Point {
            id,
            phase,
            position: Vec2::ZERO,
        }
    }

    #[test]
    fn a_tap_inside_one_frame_still_counts_as_new() {
        // Down and up between two frames: macroquad shows only `Ended`.
        let fresh = new_touches(&[], &[point(0, TouchPhase::Ended)]);
        assert_eq!(fresh.len(), 1);
        // A finger that was already down is not new, whatever it does now.
        let held = [point(0, TouchPhase::Moved)];
        assert!(new_touches(&held, &[point(0, TouchPhase::Ended)]).is_empty());
        // ...but the same id coming back down after lifting is.
        let lifted = [point(0, TouchPhase::Ended)];
        assert_eq!(
            new_touches(&lifted, &[point(0, TouchPhase::Moved)]).len(),
            1
        );
    }

    #[test]
    fn a_long_sideways_drag_is_a_swipe_and_a_tap_is_not() {
        let at = |x: f32, y: f32| Vec2::new(x, y);
        assert_eq!(swipe_of(at(500.0, 300.0), at(300.0, 320.0), 90.0), Some(1));
        assert_eq!(swipe_of(at(300.0, 300.0), at(500.0, 280.0), 90.0), Some(-1));
        assert_eq!(swipe_of(at(300.0, 300.0), at(305.0, 302.0), 90.0), None);
        // Mostly down is a scroll, not a page.
        assert_eq!(swipe_of(at(300.0, 300.0), at(400.0, 500.0), 90.0), None);
    }

    #[test]
    fn steering_has_a_dead_band_then_reaches_full_lock() {
        assert_eq!(stick_steer(3.0, 100.0), 0.0);
        assert!((stick_steer(54.0, 100.0) - 0.5).abs() < 1e-5);
        assert_eq!(stick_steer(-400.0, 100.0), -1.0);
    }

    #[test]
    fn race_controls_stay_on_screen_and_apart() {
        for (w, h) in [(1280.0, 720.0), (2400.0, 1080.0), (1600.0, 720.0)] {
            let layout = race_layout(w, h);
            let pads = [layout.gas, layout.brake, layout.boost, layout.drift];
            for (i, a) in pads.iter().enumerate() {
                assert!(a.x - a.r >= 0.0 && a.x + a.r <= w && a.y + a.r <= h);
                for b in &pads[i + 1..] {
                    let apart = Vec2::new(a.x - b.x, a.y - b.y).length();
                    assert!(apart > a.r + b.r, "{w}x{h}: touch pads overlap");
                }
                assert!(!layout.stick_zone.contains(Vec2::new(a.x, a.y)));
            }
            for (i, a) in layout.buttons.iter().enumerate() {
                for b in &layout.buttons[i + 1..] {
                    assert!(a.rect.intersect(b.rect).is_none(), "top buttons overlap");
                }
            }
        }
    }

    #[test]
    fn a_button_row_is_centred() {
        let row = button_row(
            1000.0,
            0.0,
            Vec2::new(100.0, 50.0),
            20.0,
            vec![
                ("A".into(), Tap::Erase),
                ("B".into(), Tap::Menu(MenuAction::Back)),
            ],
        );
        assert_eq!(row[0].rect.x, 390.0);
        assert_eq!(row[1].rect.right(), 610.0);
    }
}
