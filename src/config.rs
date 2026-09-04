//! Fixed world constants.
//!
//! Units are metres, kilograms and seconds throughout.
//!
//! What lives here is what *cannot* change while the game is running: sizes
//! baked into cached chunk meshes, the water level the course was laid out
//! against, the chassis dimensions the model is built from, and the fixed
//! simulation timestep. Everything that governs how the buggy feels lives in
//! [`crate::tuning::Tuning`] instead, and is editable from the F2 panel.

use macroquad::math::Vec3;

// ---------------------------------------------------------------------------
// World
// ---------------------------------------------------------------------------

/// Height of the water plane. Anything below this is a lake.
pub const WATER_LEVEL: f32 = -18.0;

/// Edge length of one terrain mesh chunk, in metres.
pub const CHUNK_SIZE: f32 = 64.0;
/// Vertices per chunk edge minus one, i.e. quads across a chunk.
pub const CHUNK_CELLS: usize = 40;
/// How many chunks are kept loaded in every direction around the camera.
pub const CHUNK_RADIUS: i32 = 5;

/// Distance at which the world starts fading into the haze, and where it is
/// fully hidden. Kept just inside the loaded chunk radius so chunks pop in
/// invisibly.
pub const FOG_NEAR: f32 = 210.0;
pub const FOG_FAR: f32 = 520.0;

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
