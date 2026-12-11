//! The eye's adaptation: the exposure a place calls for, and how fast the view gets there.

use super::SkyPalette;

/// How far the exposure opens up deep in a tunnel by day, over the
/// daylight's: the lining is lit by lamps alone, a good deal dimmer than
/// the sky, so the eye opens - and the portal ahead burns white.
const DAY_TUNNEL: f32 = 2.0;
/// The same at night, when the lamps in a tunnel outshine the moonlit
/// world: the eye closes a little, so the lining does not burn out.
const NIGHT_TUNNEL: f32 = 0.5;

/// Seconds the view takes to settle (to within a factor of `e`) when it
/// opens up into the dark, and when it closes down into the light: the eye
/// is slow one way and quick the other, so driving into a tunnel the bore
/// starts dark, and driving out the daylight glares only for a moment.
const OPENING: f32 = 1.4;
const CLOSING: f32 = 0.45;

/// The exposure the eye would settle at here: the sky's, opened or closed
/// as far as the place is in a tunnel (`cover`, `0..1`, see
/// `Structures::tunnel_cover`).
pub fn exposure_target(palette: &SkyPalette, cover: f32) -> f32 {
    let tunnel = DAY_TUNNEL + (NIGHT_TUNNEL - DAY_TUNNEL) * palette.lamps_on;
    palette.exposure * (1.0 + (tunnel - 1.0) * cover.clamp(0.0, 1.0))
}

/// `current` moved `dt` seconds towards `target`, evenly in stops.
pub fn adapt(current: f32, target: f32, dt: f32) -> f32 {
    let tau = if target > current { OPENING } else { CLOSING };
    let k = 1.0 - (-dt.max(0.0) / tau).exp();
    (current.ln() + (target.ln() - current.ln()) * k).exp()
}

#[cfg(test)]
mod tests {
    use super::super::lighting::sky_palette;
    use super::*;

    #[test]
    fn a_tunnel_opens_the_eye_by_day_and_closes_it_at_night() {
        let noon = sky_palette(60.0);
        let night = sky_palette(-30.0);
        assert!(exposure_target(&noon, 1.0) > 1.5 * exposure_target(&noon, 0.0));
        assert!(exposure_target(&night, 1.0) < 0.7 * exposure_target(&night, 0.0));
        assert_eq!(exposure_target(&noon, 0.0), noon.exposure);
    }

    #[test]
    fn the_eye_closes_faster_than_it_opens() {
        let opened = adapt(1.0, 2.0, 0.5);
        let closed = adapt(2.0, 1.0, 0.5);
        assert!(opened > 1.0 && opened < 2.0);
        assert!(closed < 2.0 && closed > 1.0);
        // Closed further, in stops, in the same time.
        assert!((2.0 / closed).ln() > (opened / 1.0).ln());
        assert!((adapt(1.0, 2.0, 30.0) - 2.0).abs() < 1e-3, "settles");
        assert_eq!(adapt(1.5, 1.5, 0.1), 1.5);
    }
}
