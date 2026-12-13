//! Saving the tuning to disk and loading it back, and the defaults a platform starts from.

use std::fs;
use std::path::PathBuf;

use super::Tuning;

const FILE_NAME: &str = "tuning.txt";
/// The first lines a saved file has had, oldest first, each with the fields
/// whose defaults changed with it for a reason an older file's saved value
/// must not override: a file keeps its value for a field only if no later
/// version retuned it.
const VERSIONS: &[(&str, &[&str])] = &[
    // The world grew to mountain scale: a 400 m fog hid every massif, and
    // the seam bias was too small for their slopes.
    (
        "# buggymadness tuning v2",
        &["fog_near", "fog_far", "far_height_bias_steep"],
    ),
    // The terrain rings stopped overlapping, so the far ring no longer has
    // to sit metres under the near one - and what is left of that bias is
    // how far the ground sinks as the near ring morphs into the far.
    (
        "# buggymadness tuning v3",
        &["far_height_bias", "far_height_bias_steep"],
    ),
    // The car was made heavier and planted, and lost its air control: every
    // value that sets how it drives was retuned together, so an older file's
    // lighter springs and dampers must not be paired with the new mass.
    (
        "# buggymadness tuning v4",
        &[
            "mass",
            "inertia_scale",
            "drag",
            "angular_damping_air",
            "angular_damping_ground",
            "suspension_stiffness",
            "suspension_damp_bump",
            "suspension_damp_rebound",
            "bump_stop_stiffness",
            "anti_roll",
            "engine_force",
            "reverse_force",
            "brake_force",
            "rolling_resistance",
            "steer_rate",
            "steer_speed_falloff",
            "body_collision_stiffness",
            "body_collision_damping",
            "water_drag_linear",
            "water_drag_quadratic",
            "water_heave_damping",
            "landing_assist",
            "air_self_right",
        ],
    ),
];
/// First line of a file saved now.
const HEADER: &str = VERSIONS[VERSIONS.len() - 1].0;

impl Tuning {
    /// The defaults for this quality tier. A handheld's GPU pays for every pass, so
    /// there far fewer tiles are drawn, scenery stops sooner and the shadow
    /// volume is tighter. Saved settings and the panel's reset both use these.
    pub(super) fn platform_default() -> Self {
        let mut tuning = Self::default();
        if crate::gfx::tier().is_handheld() {
            tuning.handheld();
        }
        tuning
    }

    /// The draw distances a handheld gets - see [`Self::platform_default`].
    pub(super) fn handheld(&mut self) {
        self.near_view_radius = 4.0;
        self.scenery_view_radius = 230.0;
        self.far_view_radius = 8.0;
        self.far_tree_radius = 0.0;
        self.shadow_distance = 55.0;
    }

    /// Loads a saved set, falling back to the defaults for anything missing so
    /// a file written by an older build still works.
    pub fn load() -> Self {
        let mut tuning = Self::platform_default();
        if let Ok(text) = fs::read_to_string(path()) {
            tuning.apply_saved(&text);
        }
        if let Some(hour) = crate::gfx::time_override() {
            tuning.time_of_day = hour;
        }
        tuning
    }

    /// Takes the values a saved file holds, bar any retuned since it was
    /// written.
    pub(super) fn apply_saved(&mut self, text: &str) {
        let saved: Vec<(String, f32)> = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let (name, value) = (parts.next()?, parts.next()?);
                Some((name.to_string(), value.parse().ok()?))
            })
            .collect();

        // An older file holds the old defaults for whatever has been
        // retuned since, and would pin them there for good. Its values for
        // those are dropped, once; the next save writes the current header,
        // so later edits stick.
        let first_line = text.lines().next();
        let version = VERSIONS
            .iter()
            .position(|(header, _)| Some(*header) == first_line)
            .map_or(0, |index| index + 1);
        let retuned_since = |name: &str| {
            VERSIONS[version..]
                .iter()
                .any(|(_, fields)| fields.contains(&name))
        };
        for field in self.fields() {
            if retuned_since(field.name) {
                continue;
            }
            if let Some((_, value)) = saved.iter().find(|(name, _)| name == field.name) {
                if value.is_finite() {
                    *field.value = *value;
                }
            }
        }
    }

    pub(crate) fn save(&mut self) {
        let mut text = format!("{HEADER}\n");
        for field in self.fields() {
            text.push_str(&format!("{} {}\n", field.name, field.value));
        }
        if let Err(error) = fs::write(path(), text) {
            eprintln!("could not write {}: {error}", path().display());
        }
    }
}

fn path() -> PathBuf {
    crate::storage::data_path(FILE_NAME)
}
