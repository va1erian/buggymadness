//! How the ground under a wheel drives: grip, rolling drag and bumps per surface.

use macroquad::math::Vec3;

use crate::noise::value_noise;
use crate::world::biomes;
use crate::world::road_geometry::{self, Pavement};

/// Surface class of the biome archetype whose ground is the least willing
/// to hold a tyre - wetland, marsh underfoot rather than the mesa/savannah/
/// dune/alpine/boreal ground the buggy otherwise drives on everywhere.
pub(super) const WETLAND_SURFACE_CLASS: u8 = biomes::ARCHETYPES[biomes::WETLAND].surface_class;

/// Multiplier on [`crate::tuning::Tuning::tyre_grip`] for whatever
/// [`crate::terrain::Terrain::surface_class`] reports under a wheel's contact
/// point - one more field lookup, keyed off the same per-wheel contact point
/// rather than a second raycast or anything expensive.
///
/// A road corridor (flat, cut, fill or a bridge deck all drive the same once
/// you're on them) grips better than open ground: it's the whole reason a road
/// gets built rather than just driving cross-country. Sealed tarmac grips
/// hardest. Dirt is loose: still better than open country, since it is packed
/// and cleared of tussocks and stones, but well short of tarmac, so a corner
/// taken at tarmac pace on dirt slides. Wetland is the one archetype that
/// should feel noticeably worse - soft, waterlogged ground - so the drop at a
/// road's own verge (gravel to marsh) reads as sudden rather than merely
/// gradual. Every other biome archetype (and bare, unclaimed ground) stays at
/// the tuning panel's own baseline grip, `1.0`.
pub(super) fn grip_scale_for_surface(surface: u8) -> f32 {
    match road_geometry::pavement(surface) {
        Some(Pavement::Tarmac | Pavement::Street) => 1.35,
        Some(Pavement::Dirt) => 1.12,
        None if surface == WETLAND_SURFACE_CLASS => 0.75,
        None => 1.0,
    }
}

/// Multiplier on [`crate::tuning::Tuning::rolling_resistance`] for the surface
/// under a wheel - a sealed road drags least, a packed dirt one somewhat more
/// (loose stuff on top, and the bumps soak up energy), open ground more again.
/// Wetland drags most, for the same reason it grips least: soft, waterlogged
/// ground actually resists rolling through it. Applied alongside
/// [`grip_scale_for_surface`] at the same call site, the same per-wheel surface
/// lookup feeding both rather than a second one.
pub(super) fn rolling_resistance_scale_for_surface(surface: u8) -> f32 {
    match road_geometry::pavement(surface) {
        Some(Pavement::Tarmac | Pavement::Street) => 0.6,
        Some(Pavement::Dirt) => 0.85,
        None if surface == WETLAND_SURFACE_CLASS => 1.6,
        None => 1.0,
    }
}

/// Peak height of the bumps a wheel rides over on `surface`, in metres. Only a
/// dirt road has any: tarmac is smooth, and open ground's roughness is already
/// in the terrain's own height field.
pub(super) fn bumpiness_for_surface(surface: u8) -> f32 {
    match road_geometry::pavement(surface) {
        Some(Pavement::Dirt) => 0.07,
        _ => 0.0,
    }
}

/// Seconds the bumps take to grow from nothing to a dirt road's full height,
/// or die away again. Switched on in one physics step, they would raise the
/// ground under a wheel by several centimetres at once wherever the surface
/// changes - a dirt sector's ends, a dirt road's verge - and the damper would
/// answer that with a jolt. Eased over this long, the step is a couple of
/// millimetres a tick: at 30 m/s the bumps build up over about 4 m of road.
const BUMP_EASE_TIME: f32 = 0.15;

/// `current` bump height moved one step of `dt` seconds towards what
/// `surface` calls for, at a rate that takes [`BUMP_EASE_TIME`] to cover a
/// dirt road's full height.
pub(super) fn ease_bumpiness(current: f32, surface: u8, dt: f32) -> f32 {
    let target = bumpiness_for_surface(surface);
    let rate = bumpiness_for_surface(road_geometry::DIRT_FLAT) / BUMP_EASE_TIME;
    current + (target - current).clamp(-rate * dt, rate * dt)
}

/// Salt for [`bump_height`]'s noise, so the bumps do not line up with any of
/// the terrain's own noise layers.
const BUMP_SALT: u64 = 0xD1_27_B0_4B;

/// The bumps and dips of a dirt surface at `(x, z)`, in `-1..1`, to be scaled
/// by [`bumpiness_for_surface`].
///
/// Felt by the suspension only, not drawn: the road mesh is far too coarse to
/// carry bumps a metre or two across (its columns are 3 m apart), and the shader
/// gives the dirt its rough look instead. Wavelengths run from about 1.5 m - a
/// rattle through the seat at speed - to 6 m, which pitches the chassis, plus
/// the odd pothole. At the 240 Hz physics step even the shortest is sampled
/// many times between crests at any speed the buggy reaches.
pub(super) fn bump_height(x: f32, z: f32) -> f32 {
    let swell = value_noise(x / 6.0, z / 6.0, BUMP_SALT);
    let rattle = value_noise(x / 1.5, z / 1.5, BUMP_SALT ^ 0x5A);
    let hole = value_noise(x / 3.5, z / 3.5, BUMP_SALT ^ 0xA5);
    // Potholes: only the deepest part of the third layer, as sharp dips.
    let pothole = ((hole - 0.55) / 0.45).max(0.0);
    (swell * 0.45 + rattle * 0.3 - pothole * pothole * 1.2).clamp(-1.0, 1.0)
}

/// The ground normal `normal` tilted by the slope of the bumps, `amplitude`
/// metres high, at `(x, z)`, so a bump kicks the wheel sideways and back as
/// well as up.
pub(super) fn bumped_normal(normal: Vec3, amplitude: f32, x: f32, z: f32) -> Vec3 {
    const EPS: f32 = 0.1;
    if amplitude <= 0.0 {
        return normal;
    }
    let dx = (bump_height(x + EPS, z) - bump_height(x - EPS, z)) / (2.0 * EPS);
    let dz = (bump_height(x, z + EPS) - bump_height(x, z - EPS)) / (2.0 * EPS);
    (normal - Vec3::new(dx, 0.0, dz) * amplitude).normalize_or(normal)
}

#[cfg(test)]
mod tests;
