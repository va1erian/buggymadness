//! Sun direction and the sky palette it drives, from deep night to high noon.

use super::*;

/// Direction *towards* the sun, from its elevation and azimuth in degrees.
///
/// Elevation is measured up from the horizon and azimuth around it from +Z, so
/// this is an ordinary horizontal-coordinate sky position: the same pair of
/// numbers an ephemeris would give for a real sun. The moon's direction comes
/// from here too - see [`super::daylight`].
pub fn sun_direction(elevation_deg: f32, azimuth_deg: f32) -> Vec3 {
    let elevation = elevation_deg.to_radians();
    let azimuth = azimuth_deg.to_radians();
    let horizontal = elevation.cos();
    Vec3::new(
        horizontal * azimuth.sin(),
        elevation.sin(),
        horizontal * azimuth.cos(),
    )
}

/// The sun's own colour with it well clear of the horizon, and just above
/// it, where the light rakes through more atmosphere and reddens.
const SUN_COLOR: Vec3 = Vec3::new(1.62, 1.44, 1.12);
const SUN_COLOR_LOW: Vec3 = Vec3::new(2.10, 1.05, 0.55);
/// The sun's colour blends from low to high over this elevation range, in
/// degrees.
const SUN_LOW_DEG: f32 = 8.0;
const SUN_HIGH_DEG: f32 = 42.0;
/// The sun stops lighting anything as its disc sinks: gone by the first
/// of these elevations, full by the second.
const SUN_SET_DEG: (f32, f32) = (-1.0, 2.0);

/// What the sky looks like with the sun at one elevation. The palette is
/// blended between neighbouring keys.
struct Key {
    elevation: f32,
    sky_ambient: Vec3,
    ground_ambient: Vec3,
    zenith: Vec3,
    haze: Vec3,
    /// How far the picture is brightened before tone mapping, the way an eye
    /// or a camera opens up as the light goes: a night lit only by the moon
    /// still reads as a landscape rather than a black screen.
    exposure: f32,
}

/// The day's palette, by the sun's elevation in degrees, lowest first:
/// astronomical night, the blue hour, sunset, a low evening sun and midday.
/// Below the first and above the last the end keys hold.
const KEYS: [Key; 5] = [
    Key {
        elevation: -18.0,
        sky_ambient: Vec3::new(0.025, 0.035, 0.065),
        ground_ambient: Vec3::new(0.010, 0.012, 0.016),
        zenith: Vec3::new(0.006, 0.010, 0.025),
        haze: Vec3::new(0.030, 0.040, 0.065),
        exposure: 3.2,
    },
    Key {
        elevation: -6.0,
        sky_ambient: Vec3::new(0.07, 0.08, 0.15),
        ground_ambient: Vec3::new(0.03, 0.03, 0.04),
        zenith: Vec3::new(0.04, 0.06, 0.16),
        haze: Vec3::new(0.22, 0.20, 0.30),
        exposure: 2.4,
    },
    Key {
        elevation: 0.0,
        sky_ambient: Vec3::new(0.22, 0.18, 0.24),
        ground_ambient: Vec3::new(0.12, 0.08, 0.07),
        zenith: Vec3::new(0.14, 0.14, 0.32),
        haze: Vec3::new(0.80, 0.45, 0.32),
        exposure: 1.5,
    },
    Key {
        elevation: SUN_LOW_DEG,
        sky_ambient: Vec3::new(0.30, 0.24, 0.30),
        ground_ambient: Vec3::new(0.17, 0.11, 0.09),
        zenith: Vec3::new(0.20, 0.20, 0.40),
        haze: Vec3::new(0.95, 0.58, 0.40),
        exposure: 1.30,
    },
    Key {
        elevation: SUN_HIGH_DEG,
        sky_ambient: Vec3::new(0.26, 0.36, 0.54),
        ground_ambient: Vec3::new(0.15, 0.13, 0.10),
        zenith: Vec3::new(0.16, 0.38, 0.92),
        haze: Vec3::new(0.66, 0.78, 0.94),
        exposure: 1.30,
    },
];

/// Sky, ambient and light colours for one frame, derived from the sun's
/// elevation so a low sun reddens the whole scene rather than just itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyPalette {
    /// The colour of the light the world is lit by: the sun's by day, the
    /// moon's by night (see [`super::daylight`]), black between.
    pub sun_color: Vec3,
    pub sky_ambient: Vec3,
    pub ground_ambient: Vec3,
    pub zenith: Vec3,
    pub haze: Vec3,
    /// `0` by day to `1` in full night: how much of the stars shows, and how
    /// much of the sun's glare the disc in the sky stops throwing.
    pub night: f32,
    /// What linear colour is multiplied by before tone mapping.
    pub exposure: f32,
    /// `0` by day to `1` once it is dark enough for lamps: street lamps,
    /// car lamps and lit windows (`mesh::light_flag`).
    pub lamps_on: f32,
}

impl SkyPalette {
    /// How bright something drawn unlit (dust) should be, `0..1`: the light
    /// of this sky over a midday one's.
    pub fn unlit(&self) -> f32 {
        let light = |palette: (Vec3, Vec3)| (palette.0 + palette.1 * 0.5).dot(Vec3::ONE) / 3.0;
        let midday = &KEYS[KEYS.len() - 1];
        (light((self.sky_ambient, self.sun_color)) / light((midday.sky_ambient, SUN_COLOR)))
            .min(1.0)
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The palette with the sun `elevation_deg` above the horizon (below it,
/// negative), the sun itself the light.
pub fn sky_palette(elevation_deg: f32) -> SkyPalette {
    let upper = KEYS
        .iter()
        .position(|key| key.elevation > elevation_deg)
        .unwrap_or(KEYS.len() - 1)
        .max(1);
    let (a, b) = (&KEYS[upper - 1], &KEYS[upper]);
    let t = smoothstep(a.elevation, b.elevation, elevation_deg);
    let sun = SUN_COLOR_LOW.lerp(
        SUN_COLOR,
        smoothstep(SUN_LOW_DEG, SUN_HIGH_DEG, elevation_deg),
    ) * smoothstep(SUN_SET_DEG.0, SUN_SET_DEG.1, elevation_deg);
    SkyPalette {
        sun_color: sun,
        sky_ambient: a.sky_ambient.lerp(b.sky_ambient, t),
        ground_ambient: a.ground_ambient.lerp(b.ground_ambient, t),
        zenith: a.zenith.lerp(b.zenith, t),
        haze: a.haze.lerp(b.haze, t),
        night: 1.0 - smoothstep(-14.0, -4.0, elevation_deg),
        exposure: a.exposure + (b.exposure - a.exposure) * t,
        lamps_on: 1.0 - smoothstep(-2.0, 5.0, elevation_deg),
    }
}

pub(super) fn to_color(v: Vec3) -> Color {
    Color::new(v.x, v.y, v.z, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a jump anywhere from deep night to overhead: a day running on
    /// its own must never pop.
    #[test]
    fn the_palette_changes_smoothly_through_the_day() {
        let mut previous = sky_palette(-40.0);
        for step in 1..=1300 {
            let elevation = -40.0 + step as f32 * 0.1;
            let palette = sky_palette(elevation);
            for (a, b) in [
                (previous.sun_color, palette.sun_color),
                (previous.sky_ambient, palette.sky_ambient),
                (previous.zenith, palette.zenith),
                (previous.haze, palette.haze),
            ] {
                // The sun's own light goes quickest, over the 3 degrees its
                // disc takes to set: about 0.1 a tenth of a degree.
                assert!((a - b).abs().max_element() < 0.12, "jump at {elevation}");
            }
            assert!((previous.exposure - palette.exposure).abs() < 0.05);
            previous = palette;
        }
    }

    #[test]
    fn the_keys_hold_at_their_own_elevations() {
        for key in &KEYS {
            let palette = sky_palette(key.elevation);
            assert!((palette.zenith - key.zenith).length() < 1.0e-4);
            assert!((palette.exposure - key.exposure).abs() < 1.0e-4);
        }
    }

    #[test]
    fn a_set_sun_lights_nothing_and_night_is_dark() {
        assert_eq!(sky_palette(-2.0).sun_color, Vec3::ZERO);
        let night = sky_palette(-30.0);
        assert_eq!(night.night, 1.0);
        assert!(night.zenith.max_element() < 0.05);
        assert_eq!(sky_palette(30.0).night, 0.0);
        assert_eq!(sky_palette(30.0).lamps_on, 0.0);
        assert_eq!(night.lamps_on, 1.0);
    }
}
