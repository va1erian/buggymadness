//! Live-tunable physics values, and the panel that edits them.
//!
//! Everything the buggy *feels* like lives in [`Tuning`] rather than in a
//! constant, so it can be dialled in while driving. Finding a good spring rate
//! by editing a constant, rebuilding and re-driving to the same hill is a slow
//! way to answer a question you can answer in ten seconds with a slider.
//!
//! The [`tuning!`] macro is the single source of truth: one line per value
//! declares the struct field, its default, its slider range and its label, and
//! generates the struct, the [`Default`] impl and the [`Tuning::fields`]
//! accessor that drives the panel *and* the save file. Adding a knob is one
//! line, and there is no second list to forget to update.
//!
//! World geometry (chunk sizes, the water level, the chassis dimensions) stays
//! in [`crate::config`]: those are baked into cached meshes or into the course
//! layout, so changing them mid-run would only produce an inconsistent world.

use std::fs;
use std::path::PathBuf;

use macroquad::hash;
use macroquad::math::vec2;
use macroquad::ui::{root_ui, widgets};

const FILE_NAME: &str = "tuning.txt";

/// One editable value: everything the panel and the save file need.
pub struct TuningField<'a> {
    /// Section heading in the panel.
    pub group: &'static str,
    /// Human-readable name on the slider.
    pub label: &'static str,
    /// Stable identifier used in the save file. Never shown.
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub value: &'a mut f32,
}

macro_rules! tuning {
    ($(
        $group:literal {
            $(
                $(#[$attr:meta])*
                $field:ident = $default:expr, $min:expr, $max:expr, $label:literal;
            )*
        }
    )*) => {
        /// Physics values that can be changed while the game is running.
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub struct Tuning {
            $($( $(#[$attr])* pub $field: f32, )*)*
        }

        impl Default for Tuning {
            fn default() -> Self {
                Self { $($( $field: $default, )*)* }
            }
        }

        impl Tuning {
            /// Every tunable, in panel order. Borrows each field mutably, which
            /// is what lets one list drive the sliders and the save file alike.
            pub fn fields(&mut self) -> Vec<TuningField<'_>> {
                vec![$($(
                    TuningField {
                        group: $group,
                        label: $label,
                        name: stringify!($field),
                        min: $min,
                        max: $max,
                        value: &mut self.$field,
                    },
                )*)*]
            }
        }
    };
}

tuning! {
    "Chassis" {
        /// Deliberately stronger than Earth: the classic arcade trick for
        /// keeping jumps snappy without making the car float.
        gravity = 19.0, 9.0, 30.0, "gravity";
        mass = 800.0, 400.0, 1600.0, "mass kg";
        /// Resistance to being spun about any axis, over the bare box figure.
        /// The failure it prevents is tripping over the nose on a landing.
        inertia_scale = 1.75, 0.8, 3.5, "inertia";
        /// Quadratic aerodynamic drag, `F = -drag * v * |v|`.
        drag = 0.75, 0.0, 3.0, "aero drag";
        angular_damping_ground = 2.2, 0.0, 8.0, "damp: ground";
        angular_damping_air = 0.9, 0.0, 4.0, "damp: air";
    }

    "Suspension" {
        /// Mount to wheel centre at full extension.
        suspension_rest = 0.60, 0.30, 0.90, "rest len m";
        /// Travel is bounded by ground clearance: the tyre has to reach further
        /// down than the floor pan does, or the buggy beaches itself.
        suspension_travel = 0.40, 0.15, 0.60, "travel m";
        suspension_stiffness = 46_000.0, 10_000.0, 120_000.0, "spring N/m";
        /// Under-damped on purpose - this is where the bounce comes from.
        suspension_damp_bump = 2_800.0, 200.0, 12_000.0, "bump";
        /// Higher than bump, so the wheels do not fly off crests.
        suspension_damp_rebound = 4_100.0, 200.0, 14_000.0, "rebound";
        bump_stop_stiffness = 260_000.0, 50_000.0, 600_000.0, "bump stop";
        /// Couples the wheels on an axle. Without it a soft spring rate lets
        /// the body flop over in corners.
        anti_roll = 13_000.0, 0.0, 40_000.0, "anti-roll";
    }

    "Tyres" {
        /// Peak friction coefficient. Grip is this against the wheel's live
        /// suspension load, so weight transfer follows for free.
        tyre_grip = 1.20, 0.4, 2.5, "grip (mu)";
        /// How hard the tyre fights sideways slip before the friction circle
        /// clips it. Below 1 the response is soft, which kills low-speed jitter.
        lateral_stiffness = 0.75, 0.2, 1.5, "lat. stiff";
        water_grip_scale = 0.35, 0.05, 1.0, "grip: water";
    }

    "Drivetrain" {
        /// Per driven wheel, at zero speed. Sized against the strong gravity:
        /// too little and hills become dead ends.
        engine_force = 7_600.0, 1_000.0, 20_000.0, "engine N";
        top_speed = 46.0, 15.0, 90.0, "top speed";
        reverse_force = 1_200.0, 200.0, 6_000.0, "reverse N";
        brake_force = 6_500.0, 1_000.0, 20_000.0, "brake N";
        rolling_resistance = 220.0, 0.0, 1_500.0, "roll. resist";
    }

    "Boost" {
        boost_force_scale = 2.2, 1.0, 5.0, "force x";
        boost_speed_scale = 1.35, 1.0, 2.5, "speed x";
        boost_drain = 0.32, 0.05, 1.5, "drain /s";
        boost_recharge = 0.17, 0.02, 1.0, "recharge /s";
        boost_recharge_delay = 0.8, 0.0, 5.0, "delay s";
        /// Will not light below this, so it cannot stutter on empty.
        boost_minimum = 0.10, 0.0, 0.5, "min charge";
    }

    "Steering" {
        max_steer = 0.62, 0.15, 1.2, "max lock";
        /// Fraction of full lock still available at top speed. Full lock at
        /// 40 m/s would be an instant spin.
        steer_speed_falloff = 0.32, 0.05, 1.0, "lock at Vmax";
        /// Radians per second the rack can move. This is steering weight.
        steer_rate = 3.6, 0.5, 12.0, "rack rate";
    }

    "Airborne" {
        /// Generous on purpose: a jump you cannot correct is a jump you crash.
        air_pitch = 11.0, 0.0, 30.0, "pitch auth";
        air_roll = 12.0, 0.0, 30.0, "roll auth";
        air_yaw = 3.2, 0.0, 15.0, "yaw auth";
        /// Passive righting towards level with no input at all.
        air_self_right = 3.4, 0.0, 12.0, "self-right";
        /// Self-righting is scaled to this while the driver is on the controls,
        /// so it assists rather than fights them.
        air_self_right_with_input = 0.30, 0.0, 1.0, "sr w/ input";
        /// Aims the chassis at the slope it is about to land on.
        landing_assist = 7.0, 0.0, 20.0, "land assist";
        landing_assist_height = 12.0, 0.0, 40.0, "assist range";
        /// Stops an input winding up a spin that outlives it.
        air_input_damping = 2.6, 0.0, 10.0, "input damp";
    }

    "Body contact" {
        body_collision_stiffness = 220_000.0, 50_000.0, 600_000.0, "penalty k";
        body_collision_damping = 9_000.0, 0.0, 30_000.0, "penalty c";
        /// Low on purpose: a high value plants the nose on touchdown and levers
        /// the whole car over it.
        body_collision_friction = 0.26, 0.0, 1.5, "scrape mu";
    }

    "Water" {
        /// Above 1, so a submerged buggy rises and floats where it can still be
        /// driven. Below 1 it sinks and stays there.
        water_buoyancy = 1.45, 0.5, 3.0, "buoyancy x";
        water_drag_linear = 260.0, 0.0, 3_000.0, "drag linear";
        water_drag_quadratic = 45.0, 0.0, 400.0, "drag quad";
        /// Vertical only. Buoyancy is a stiff spring, and without this the
        /// buggy bobs like a cork for the best part of a minute.
        water_heave_damping = 4_500.0, 0.0, 20_000.0, "heave damp";
    }
}

impl Tuning {
    /// Loads a saved set, falling back to the defaults for anything missing so
    /// a file written by an older build still works.
    pub fn load() -> Self {
        let mut tuning = Self::default();
        let Ok(text) = fs::read_to_string(path()) else {
            return tuning;
        };

        let saved: Vec<(String, f32)> = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let (name, value) = (parts.next()?, parts.next()?);
                Some((name.to_string(), value.parse().ok()?))
            })
            .collect();

        for field in tuning.fields() {
            if let Some((_, value)) = saved.iter().find(|(name, _)| name == field.name) {
                *field.value = *value;
            }
        }
        tuning
    }

    fn save(&mut self) {
        let mut text = String::from("# buggymadness tuning\n");
        for field in self.fields() {
            text.push_str(&format!("{} {}\n", field.name, field.value));
        }
        if let Err(error) = fs::write(path(), text) {
            eprintln!("could not write {}: {error}", path().display());
        }
    }
}

fn path() -> PathBuf {
    PathBuf::from(FILE_NAME)
}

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
            ui.label(None, "changes apply immediately");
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
                ui.slider(hash!(field.name), field.label, field.min..field.max, field.value);
            }
        });

    if save {
        tuning.save();
    }
    if reload {
        *tuning = Tuning::load();
    }
    if reset {
        *tuning = Tuning::default();
    }
}
