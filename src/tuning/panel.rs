//! The tuning panel: sliders for every value, with save, reload and reset.

use macroquad::hash;
use macroquad::math::vec2;
use macroquad::ui::{root_ui, widgets};

use super::Tuning;

/// Fields that count something rather than measure it, so a fractional value
/// on the slider would be meaningless. Snapped to whole numbers as they are
/// dragged rather than left to land wherever the mouse does.
const INTEGER_FIELDS: &[&str] = &[
    "cpu_driver_count",
    "car",
    "near_view_radius",
    "far_view_radius",
];

/// Draws the tuning panel, editing `tuning` in place.
///
/// macroquad renders `root_ui` at the very end of the frame, so this can be
/// called at any point and still lands on top of the world and the HUD.
pub fn draw_panel(tuning: &mut Tuning) {
    let mut save = false;
    let mut reload = false;
    let mut reset = false;

    widgets::Window::new(hash!(), vec2(20.0, 130.0), vec2(430.0, 560.0))
        .label("Tuning  [F2]")
        .titlebar(true)
        .ui(&mut root_ui(), |ui| {
            // The slider knob is only eight pixels wide and clicking the track
            // does nothing, which is easy to mistake for a panel that is not
            // wired up. The value box beside it is the reliable way in.
            ui.label(None, "type a value in the box, or drag");
            ui.label(None, "the small square on the slider");
            ui.separator();

            if ui.button(None, "Save") {
                save = true;
            }
            ui.same_line(0.0);
            if ui.button(None, "Reload") {
                reload = true;
            }
            ui.same_line(0.0);
            if ui.button(None, "Defaults") {
                reset = true;
            }
            ui.separator();

            // Fields arrive grouped, so a heading is emitted whenever the group
            // name changes rather than by walking a separate list of sections.
            let mut current = "";
            for field in tuning.fields() {
                if field.group != current {
                    current = field.group;
                    ui.separator();
                    ui.label(None, current);
                }
                ui.slider(
                    hash!(field.name),
                    field.label,
                    field.min..field.max,
                    field.value,
                );
                if INTEGER_FIELDS.contains(&field.name) {
                    *field.value = field.value.round();
                }
            }
        });

    if save {
        tuning.save();
    }
    if reload {
        *tuning = Tuning::load();
    }
    if reset {
        *tuning = Tuning::platform_default();
    }
}
