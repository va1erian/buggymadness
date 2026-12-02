//! Fixed world constants.
//!
//! Units are metres, kilograms and seconds throughout.
//!
//! What lives here is what *cannot* change while the game is running: sizes
//! baked into cached chunk meshes, the water level the course was laid out
//! against, the chassis dimensions the model is built from, and the fixed
//! simulation timestep. Everything that governs how the buggy feels lives in
//! [`crate::tuning::Tuning`] instead, and is editable from the F2 panel.

use macroquad::math::{Vec2, Vec3};

// ---------------------------------------------------------------------------
// World
// ---------------------------------------------------------------------------

/// Height of the water plane. Anything below this is a lake.
pub const WATER_LEVEL: f32 = -18.0;

/// Body colour of shallow and deep water, shared between the animated water
/// mesh ([`crate::gfx::draw_water`]) and the flat colour
/// [`crate::terrain::Terrain::surface_color`] tints submerged ground with
/// past that mesh's fixed reach - one palette so the two hand off without a
/// visible seam where the near LOD ends.
pub const SHALLOW_WATER: Vec3 = Vec3::new(0.16, 0.42, 0.44);
pub const DEEP_WATER: Vec3 = Vec3::new(0.03, 0.11, 0.20);
/// Depth, in metres, at which submerged colour reaches [`DEEP_WATER`] and
/// stops darkening further.
///
/// Matches the near water shader's own `(v_world.y - v_seabed) / 9.0`
/// falloff, so the terrain-baked far LOD reads as the same water at the
/// same depth.
pub const WATER_DEEP_DEPTH: f32 = 9.0;

/// Edge length of one terrain mesh chunk, in metres.
pub const CHUNK_SIZE: f32 = 64.0;
/// Vertices per chunk edge minus one, i.e. quads across a chunk.
pub const CHUNK_CELLS: usize = 40;
/// How many chunks are kept loaded in every direction around the camera.
pub const CHUNK_RADIUS: i32 = 5;

/// Edge length of one far-ring (LOD1) terrain tile, in metres - see
/// `chunks::ChunkSpec::LOD1`. Ten times `CHUNK_SIZE`'s own cell size (16 m
/// vs. 1.6 m) is the right kind of coarse for ground that is never closer
/// than one `CHUNK_RADIUS` ring away and mostly read at a glance, not driven
/// on.
pub const FAR_TILE_SIZE: f32 = 512.0;
/// Cells per far-ring tile edge. Chosen, with `FAR_TILE_SIZE`, so one far
/// cell is exactly 16 m - coarse relative to LOD0's 1.6 m, but still fine
/// enough that a hillside silhouette reads as a hill and not a facet.
pub const FAR_TILE_CELLS: usize = 32;
/// How many far-ring tiles are kept loaded in every direction, by default -
/// `far_view_radius` on the tuning panel overrides this live; see
/// `chunks::ChunkSpec::LOD1` and `Tuning`. `FAR_RADIUS * FAR_TILE_SIZE` =
/// ~6 km at this default, the "ultra long distance visibility" the far ring
/// exists for - doubled from the far ring's original ~3 km reach once the
/// LOD0/LOD1 seam (see `chunks::ChunkSpec::height_bias_steepness_scale`) was
/// solid enough to stretch it further without the far ring's own edge
/// becoming the next thing worth noticing.
pub const FAR_RADIUS: i32 = 12;

/// Clamps a fog window so it can never reach past the streaming radius.
///
/// `fog_far` and `fog_near` are tuning-panel sliders, and their ranges were
/// picked independently of the streaming radius. Past the loaded edge there
/// is no ground to fade - just the raw edge of nothing, or a tile arriving at
/// the edge of the world with no haze left to hide it in. One ring short of
/// the loaded radius, since the outermost ring can still be mid-build when
/// the buggy is moving.
///
/// Bounded by the far ring's *actual, live* reach - `far_radius` is
/// `Tuning::far_view_radius`, not the compile-time `FAR_RADIUS` default,
/// since the panel can now change how many rings are actually loaded.
pub fn clamp_fog_range(near: f32, far: f32, far_radius: i32) -> Vec2 {
    let max_far = (far_radius - 1).max(0) as f32 * FAR_TILE_SIZE;
    let far = far.min(max_far);
    let near = near.min(far);
    Vec2::new(near, far)
}

/// The camera's far clip plane for a given live far-ring radius - one ring
/// past the far ring's own loaded radius (see `chunks::ChunkSpec::LOD1`), so
/// nothing the far ring can actually have built gets clipped before fog
/// would have hidden it anyway, and pushing `far_radius` out on the tuning
/// panel actually reaches further rather than streaming tiles the fixed
/// clip plane would have thrown away unseen.
pub fn far_clip(far_radius: i32) -> f32 {
    (far_radius + 1).max(1) as f32 * FAR_TILE_SIZE
}

// ---------------------------------------------------------------------------
// Vehicle geometry
//
// Dimensions rather than behaviour. The model and the collision box are built
// from these, so they are not on the tuning panel: changing one at runtime
// without the other would put the drawn buggy somewhere the simulated one is
// not.
// ---------------------------------------------------------------------------

/// Offset of the chassis box from the centre of mass, in body space.
///
/// The body sits *above* the centre of mass, which is the same thing as saying
/// the centre of mass is low. A buggy with its mass up between the roll bars
/// trips over its own outside wheels the moment it slides into a rut; dropping
/// the mass towards axle height is the standard fix, and it is why real off-road
/// cars put the engine and the driver as low as the bodywork allows.
pub const CHASSIS_CENTRE: Vec3 = Vec3::new(0.0, 0.30, 0.0);

/// Half extents of the chassis collision box (x = right, y = up, z = forward).
///
/// The height matters more than it looks: the underside has to stay clear of
/// the ground even with the suspension fully compressed, or the buggy beaches
/// itself on crests with all four wheels dangling and no traction at all. The
/// suspension travel on the tuning panel is bounded by this.
pub const CHASSIS_HALF: Vec3 = Vec3::new(0.85, 0.30, 1.55);

pub const WHEEL_RADIUS: f32 = 0.42;
pub const WHEEL_WIDTH: f32 = 0.30;

// ---------------------------------------------------------------------------
// Recovery
// ---------------------------------------------------------------------------

/// Seconds mostly submerged before the buggy is fished out onto dry land.
pub const DROWNING_GRACE: f32 = 5.0;

/// Steepest ground that may be remembered as a safe spot, as `1 - normal.y`.
///
/// This measure is more sensitive than it looks - 0.03 is about 14 degrees.
/// Without it the buggy will happily record a spot part way up a side slope,
/// and recovering there simply rolls it over again, and again.
pub const SAFE_GROUND_STEEPNESS: f32 = 0.03;

/// Height above the water plane that ground must have before it is remembered
/// as somewhere safe to be put back.
///
/// Generous on purpose. Recovering to the nearest shore drops you a metre from
/// the water you just fell into, on the slope that fed you in, and you are
/// straight back where you started - so a safe spot has to be properly inland,
/// not merely dry.
pub const SAFE_GROUND_CLEARANCE: f32 = 8.0;

/// Road before a jump's lip that a car put down at rest needs to reach the
/// speed to clear it, in metres: a standing start from 45 m clears the
/// widest gap. Nobody is put back down on it, or over the gap.
pub const JUMP_RUN_UP: f32 = 60.0;

// ---------------------------------------------------------------------------
// Simulation
// ---------------------------------------------------------------------------

/// Fixed physics timestep. Small enough that a 45 m/s buggy moves under 20 cm
/// per step, which keeps the raycast suspension from tunnelling through crests.
pub const PHYSICS_DT: f32 = 1.0 / 240.0;
/// Upper bound on catch-up steps per frame, so a hitch cannot spiral.
pub const MAX_PHYSICS_STEPS: u32 = 8;

// ---------------------------------------------------------------------------
// Course
// ---------------------------------------------------------------------------

/// Horizontal distance within which a flag counts as collected.
pub const FLAG_PICKUP_RADIUS: f32 = 9.0;
/// Vertical tolerance - you can jump over a flag, but not fly miles above it.
pub const FLAG_PICKUP_HEIGHT: f32 = 14.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fog_never_reaches_past_the_streaming_edge() {
        // Comfortably past the tuning panel's actual maximum for fog_far -
        // this pins the clamp itself down independent of wherever that
        // panel maximum is set today.
        let clamped = clamp_fog_range(140.0, 50_000.0, FAR_RADIUS);
        let max_far = (FAR_RADIUS - 1) as f32 * FAR_TILE_SIZE;
        assert!(
            clamped.y <= max_far,
            "fog_far {} exceeds the streaming edge at {}",
            clamped.y,
            max_far
        );
    }

    #[test]
    fn fog_follows_a_live_far_radius_smaller_than_the_default() {
        // The panel can shrink the far ring well below its compile-time
        // default; the clamp must follow that down too, not just the
        // constant.
        let clamped = clamp_fog_range(140.0, 50_000.0, 3);
        assert_eq!(clamped.y, 2.0 * FAR_TILE_SIZE);
    }

    #[test]
    fn an_unclamped_fog_window_is_left_alone() {
        // Well inside the far ring's streaming radius: nothing here should
        // move.
        let clamped = clamp_fog_range(140.0, 200.0, FAR_RADIUS);
        assert_eq!(clamped, Vec2::new(140.0, 200.0));
    }

    #[test]
    fn fog_near_never_exceeds_fog_far() {
        // The sliders' ranges overlap, so this combination is reachable from
        // the panel even though it makes no sense: fog starting farther out
        // than it finishes.
        let clamped = clamp_fog_range(400.0, 120.0, FAR_RADIUS);
        assert!(
            clamped.x <= clamped.y,
            "fog_near {} exceeds fog_far {}",
            clamped.x,
            clamped.y
        );
    }

    #[test]
    fn far_clip_reaches_past_the_live_far_rings_own_radius() {
        // Whatever the far ring's own loaded radius actually is, the clip
        // plane must sit at least one ring past it - a fixed clip plane
        // that ignored a widened live radius would silently throw away
        // tiles the far ring had just been told to stream.
        for far_radius in [3, FAR_RADIUS, 24] {
            let max_streamed = far_radius as f32 * FAR_TILE_SIZE;
            assert!(
                far_clip(far_radius) > max_streamed,
                "far_clip({far_radius}) = {} does not clear the streamed radius's own edge \
                 at {max_streamed}",
                far_clip(far_radius)
            );
        }
    }

    #[test]
    fn far_clip_never_collapses_to_zero_at_the_smallest_radius() {
        // A degenerate radius (0, or a bug that lets one through negative)
        // must not produce a zero or negative far clip - that would leave
        // the camera unable to see anything at all.
        assert!(far_clip(0) > 0.0);
    }
}
