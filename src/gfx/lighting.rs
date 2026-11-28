//! Sun direction and the sky palette it drives.

use super::*;

/// Direction *towards* the sun, from its elevation and azimuth in degrees.
///
/// Elevation is measured up from the horizon and azimuth around it from +Z, so
/// this is an ordinary horizontal-coordinate sky position: the same pair of
/// numbers an ephemeris would give for a real sun. Both are tunable from the
/// panel, which is what lets the sky be dialled from a low, raking evening
/// light to a high midday one without a rebuild.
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

/// The high-noon palette: what the sky, ambient light and sun disc look like
/// with the sun well clear of the horizon.
const SUN_COLOR: Vec3 = Vec3::new(1.62, 1.44, 1.12);
const SKY_AMBIENT: Vec3 = Vec3::new(0.26, 0.36, 0.54);
const GROUND_AMBIENT: Vec3 = Vec3::new(0.15, 0.13, 0.10);
const ZENITH: Vec3 = Vec3::new(0.16, 0.38, 0.92);
const HAZE: Vec3 = Vec3::new(0.66, 0.78, 0.94);

/// The low-sun palette: what the same points look like with the sun sitting
/// just above the horizon, the way real skies redden as the light rakes
/// through more atmosphere.
const SUN_COLOR_LOW: Vec3 = Vec3::new(2.10, 1.05, 0.55);
const SKY_AMBIENT_LOW: Vec3 = Vec3::new(0.30, 0.24, 0.30);
const GROUND_AMBIENT_LOW: Vec3 = Vec3::new(0.17, 0.11, 0.09);
const ZENITH_LOW: Vec3 = Vec3::new(0.20, 0.20, 0.40);
const HAZE_LOW: Vec3 = Vec3::new(0.95, 0.58, 0.40);

/// Sky, ambient and sun colours for one frame, derived from the sun's
/// elevation so a low sun reddens the whole scene rather than just itself.
pub struct SkyPalette {
    pub sun_color: Vec3,
    pub sky_ambient: Vec3,
    pub ground_ambient: Vec3,
    pub zenith: Vec3,
    pub haze: Vec3,
}

/// Blends between the low-sun and high-noon palettes over this elevation
/// range, in degrees. Below it the sky is fully the sunset palette; above it,
/// fully the midday one.
const PALETTE_LOW_DEG: f32 = 8.0;
const PALETTE_HIGH_DEG: f32 = 42.0;

pub fn sky_palette(elevation_deg: f32) -> SkyPalette {
    let t =
        ((elevation_deg - PALETTE_LOW_DEG) / (PALETTE_HIGH_DEG - PALETTE_LOW_DEG)).clamp(0.0, 1.0);
    let t = t * t * (3.0 - 2.0 * t);
    SkyPalette {
        sun_color: SUN_COLOR_LOW.lerp(SUN_COLOR, t),
        sky_ambient: SKY_AMBIENT_LOW.lerp(SKY_AMBIENT, t),
        ground_ambient: GROUND_AMBIENT_LOW.lerp(GROUND_AMBIENT, t),
        zenith: ZENITH_LOW.lerp(ZENITH, t),
        haze: HAZE_LOW.lerp(HAZE, t),
    }
}

pub(super) fn to_color(v: Vec3) -> Color {
    Color::new(v.x, v.y, v.z, 1.0)
}
