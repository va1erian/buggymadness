//! The time of day: where the sun and the moon stand at an hour, and which of them lights the world.

use std::sync::atomic::{AtomicU32, Ordering};

use macroquad::prelude::Vec3;

use super::lighting::{sky_palette, sun_direction, SkyPalette};

/// Where on Earth the course is, as far as the sky is concerned: a
/// mid-latitude northern summer, noon sun 60 degrees up, a long evening.
const LATITUDE_DEG: f32 = 45.0;
/// The sun's declination, `+15` for late spring. The moon is always full
/// and stands opposite: across the sky by hour and declination alike, so it
/// rises as the sun sets.
const DECLINATION_DEG: f32 = 15.0;

/// Below this sun elevation the moon is the light instead. The sun has
/// stopped lighting anything by then and the moon has not started, so the
/// switch of direction cannot be seen.
const MOON_TAKES_OVER_DEG: f32 = -3.0;
/// Moonlight, blue and faint: the night's exposure (`SkyPalette::exposure`)
/// is what brings it up to a landscape.
const MOONLIGHT: Vec3 = Vec3::new(0.20, 0.24, 0.34);

/// Elevation and azimuth, in degrees, of a body at `declination_deg` at
/// `hour` local solar time. Azimuth is a compass bearing, from north
/// through east; the caller turns it to the world with its heading.
fn position(hour: f32, declination_deg: f32) -> (f32, f32) {
    let (lat, dec) = (LATITUDE_DEG.to_radians(), declination_deg.to_radians());
    let hour_angle = (15.0 * (hour - 12.0)).to_radians();
    let elevation = (lat.sin() * dec.sin() + lat.cos() * dec.cos() * hour_angle.cos()).asin();
    let azimuth = hour_angle
        .sin()
        .atan2(hour_angle.cos() * lat.sin() - dec.tan() * lat.cos());
    (elevation.to_degrees(), azimuth.to_degrees() + 180.0)
}

/// The light at one hour of the day.
#[derive(Clone, Copy, Debug)]
pub struct Daylight {
    /// Direction towards whatever lights the world: the sun, or the moon
    /// once the sun is down. Everything lit by "the sun" - shadows, baked
    /// terrain shadow, highlights, the disc in the sky - follows this.
    pub light: Vec3,
    pub palette: SkyPalette,
}

/// The light at `hour` (`0..24`), with the sun's path turned `heading_deg`
/// round the world from a compass bearing.
pub fn daylight(hour: f32, heading_deg: f32) -> Daylight {
    let (elevation, azimuth) = position(hour, DECLINATION_DEG);
    let mut palette = sky_palette(elevation);
    if elevation >= MOON_TAKES_OVER_DEG {
        return Daylight {
            light: sun_direction(elevation, azimuth + heading_deg),
            palette,
        };
    }
    let (moon_elevation, moon_azimuth) = position(hour + 12.0, -DECLINATION_DEG);
    let rise = |from: f32, to: f32, x: f32| {
        let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    palette.sun_color =
        MOONLIGHT * rise(MOON_TAKES_OVER_DEG, -10.0, elevation) * rise(0.0, 8.0, moon_elevation);
    Daylight {
        light: sun_direction(moon_elevation, moon_azimuth + heading_deg),
        palette,
    }
}

/// `hour` moved on by `dt` seconds, in a day that lasts `day_minutes` real
/// minutes; `0` stops the clock.
pub fn advance_clock(hour: f32, dt: f32, day_minutes: f32) -> f32 {
    if day_minutes <= 0.0 {
        return hour;
    }
    (hour + dt * 24.0 / (day_minutes * 60.0)).rem_euclid(24.0)
}

/// `--time`'s hour, over the tuning's, as `f32` bits; `NONE` for none.
static TIME_OVERRIDE: AtomicU32 = AtomicU32::new(NONE);
const NONE: u32 = u32::MAX;

/// Starts every run at `hour`, whatever the tuning says.
pub fn set_time_override(hour: f32) {
    TIME_OVERRIDE.store(hour.rem_euclid(24.0).to_bits(), Ordering::Relaxed);
}

pub fn time_override() -> Option<f32> {
    let bits = TIME_OVERRIDE.load(Ordering::Relaxed);
    (bits != NONE).then(|| f32::from_bits(bits))
}

/// An hour from `HH:MM` or a decimal (`21:30`, `21.5`).
pub fn parse_time(text: &str) -> Option<f32> {
    let hour = match text.split_once(':') {
        Some((h, m)) => {
            let minutes: f32 = m.parse().ok()?;
            if !(0.0..60.0).contains(&minutes) {
                return None;
            }
            h.parse::<f32>().ok()? + minutes / 60.0
        }
        None => text.parse().ok()?,
    };
    (0.0..=24.0).contains(&hour).then_some(hour)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tuning::Tuning;

    /// The default afternoon is the sun this game always had: 34 degrees up,
    /// at 63 round from +Z.
    #[test]
    fn the_default_hour_keeps_the_old_sun() {
        let tuning = Tuning::default();
        let light = daylight(tuning.time_of_day, tuning.sun_heading).light;
        assert!(light.dot(sun_direction(34.0, 63.0)) > 0.9995);
    }

    #[test]
    fn noon_is_high_and_midnight_is_moonlit() {
        let (noon, _) = position(12.0, DECLINATION_DEG);
        assert!((noon - 60.0).abs() < 0.01);
        let midnight = daylight(0.0, 0.0);
        assert!(midnight.light.y > 0.4, "the full moon is up");
        assert!(midnight.palette.sun_color.length() > 0.1);
        assert_eq!(midnight.palette.night, 1.0);
    }

    /// The light is never under the ground while it shines: it would light
    /// every overhang from below.
    #[test]
    fn no_light_shines_from_below_the_horizon() {
        for step in 0..2400 {
            let hour = step as f32 * 0.01;
            let day = daylight(hour, 40.0);
            if day.palette.sun_color.max_element() > 1.0e-4 {
                assert!(day.light.y > -0.02, "lit from below at {hour}");
            }
        }
    }

    #[test]
    fn the_clock_runs_and_wraps() {
        assert_eq!(advance_clock(10.0, 1.0, 0.0), 10.0);
        // A 24-minute day is an hour a real minute.
        assert!((advance_clock(23.5, 60.0, 24.0) - 0.5).abs() < 1.0e-4);
    }

    #[test]
    fn times_parse_both_ways() {
        assert_eq!(parse_time("21:30"), Some(21.5));
        assert_eq!(parse_time("6.25"), Some(6.25));
        assert_eq!(parse_time("25"), None);
        assert_eq!(parse_time("12:75"), None);
        assert_eq!(parse_time("dusk"), None);
    }
}
