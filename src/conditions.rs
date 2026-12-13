//! The conditions a race can be run in: the presets the time screen offers, each an hour of the day.
//!
//! A preset is applied to the [`Tuning`] when the player confirms it, and
//! its index is saved (`Tuning::conditions`) so it is offered first next
//! time. Weather belongs here too when it comes: give [`Conditions`] its
//! fields (fog, rain...), set them in [`Conditions::apply`], and every preset
//! in [`PRESETS`] says what it wants - the screen, the save and the flow
//! need no change. Presets are listed in the order the screen shows them.

use crate::tuning::Tuning;

/// One way to run a race.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conditions {
    /// The name the screen shows, in capitals.
    pub name: &'static str,
    /// A line on what it looks like.
    pub blurb: &'static str,
    /// The hour of the day, `0..24`, as `Tuning::time_of_day` takes it.
    pub hour: f32,
}

impl Conditions {
    /// Sets the tuning to these conditions.
    pub fn apply(&self, tuning: &mut Tuning) {
        tuning.time_of_day = self.hour;
    }
}

/// Every preset, in the order the screen offers them - through the day.
/// The hours suit `gfx::daylight`: at dawn and sunset the sun stands about
/// five degrees up, low enough to redden the sky and still light the road.
pub const PRESETS: &[Conditions] = &[
    Conditions {
        name: "DAWN",
        blurb: "first light, pink skies and long cool shadows",
        hour: 5.5,
    },
    Conditions {
        name: "MORNING",
        blurb: "a fresh sun climbing out of the east",
        hour: 8.5,
    },
    Conditions {
        name: "NOON",
        blurb: "the sun overhead and nowhere to hide",
        hour: 12.0,
    },
    Conditions {
        name: "AFTERNOON",
        blurb: "warm light from the west, the classic",
        hour: 15.75,
    },
    Conditions {
        name: "SUNSET",
        blurb: "a low gold sun straight in the eyes",
        hour: 18.5,
    },
    Conditions {
        name: "NIGHT",
        blurb: "a full moon, street lamps and headlights",
        hour: 23.0,
    },
];

/// The preset a fresh install starts on - the afternoon the game always
/// had, `Tuning::default().time_of_day`.
pub const DEFAULT: usize = 3;

/// The preset `index` (as saved, so a float) names, wrapped into range.
pub fn saved(index: f32) -> usize {
    (index.round().max(0.0) as usize) % PRESETS.len()
}

/// The preset whose hour is nearest `hour`, round the clock.
pub fn nearest(hour: f32) -> usize {
    let distance = |p: &Conditions| {
        let d = (p.hour - hour).rem_euclid(24.0);
        d.min(24.0 - d)
    };
    (0..PRESETS.len())
        .min_by(|&a, &b| distance(&PRESETS[a]).total_cmp(&distance(&PRESETS[b])))
        .unwrap_or(DEFAULT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::daylight;

    #[test]
    fn the_default_preset_is_the_default_hour() {
        let tuning = Tuning::default();
        assert_eq!(PRESETS[DEFAULT].hour, tuning.time_of_day);
        assert_eq!(saved(tuning.conditions), DEFAULT);
    }

    #[test]
    fn presets_run_through_the_day_and_each_is_lit() {
        assert!(PRESETS.len() >= 2);
        for pair in PRESETS.windows(2) {
            assert!(
                pair[0].hour < pair[1].hour,
                "{} before {}",
                pair[0].name,
                pair[1].name
            );
        }
        for preset in PRESETS {
            assert!((0.0..24.0).contains(&preset.hour));
            assert!(!preset.name.is_empty() && !preset.blurb.is_empty());
            assert_eq!(preset.name, preset.name.to_uppercase());
            // Something lights the world - the sun, or the moon - so the
            // screen never shows a black car.
            let light = daylight(preset.hour, 0.0);
            assert!(
                light.palette.sun_color.max_element() > 0.05,
                "{}",
                preset.name
            );
            assert!(light.light.y > 0.0, "{}", preset.name);
        }
        let night = PRESETS.last().map(|p| daylight(p.hour, 0.0).palette);
        assert!(
            night.is_some_and(|n| n.lamps_on > 0.99),
            "the last is night"
        );
    }

    #[test]
    fn applying_a_preset_sets_its_hour() {
        let mut tuning = Tuning::default();
        PRESETS[0].apply(&mut tuning);
        assert_eq!(tuning.time_of_day, PRESETS[0].hour);
    }

    #[test]
    fn the_nearest_preset_wraps_round_midnight() {
        for (index, preset) in PRESETS.iter().enumerate() {
            assert_eq!(nearest(preset.hour), index);
        }
        let last = PRESETS.len() - 1;
        assert_eq!(nearest(PRESETS[last].hour + 0.3), last);
        assert_eq!(saved(-3.0), 0);
        assert_eq!(saved(PRESETS.len() as f32), 0);
    }
}
