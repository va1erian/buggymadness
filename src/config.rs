//! Central tuning values.
//!
//! Physics constants are grouped here so the buggy can be re-tuned without
//! hunting through the simulation code. Units are metres, kilograms and seconds
//! throughout; gravity is deliberately stronger than Earth's, which is the
//! classic arcade trick for keeping jumps snappy without making the car float.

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
// Chassis
// ---------------------------------------------------------------------------

pub const GRAVITY: f32 = 19.0;
pub const MASS: f32 = 800.0;

/// Offset of the chassis box from the centre of mass, in body space.
///
/// The body sits *above* the centre of mass, which is the same thing as saying
/// the centre of mass is low. A buggy with its mass up between the roll bars
/// trips over its own outside wheels the moment it slides into a rut; dropping
/// the mass towards axle height is the standard fix, and it is why real off-road
/// cars put the engine and the driver as low as the bodywork allows.
pub const CHASSIS_CENTRE: Vec3 = Vec3::new(0.0, 0.15, 0.0);

/// Half extents of the chassis collision box (x = right, y = up, z = forward).
///
/// The height matters more than it looks: the underside has to stay clear of
/// the ground even with the suspension fully compressed, or the buggy beaches
/// itself on crests with all four wheels dangling and no traction at all. With
/// the values below the wheels still sit about 27 cm below the floor pan at full
/// bump - see [`SUSPENSION_TRAVEL`].
pub const CHASSIS_HALF: Vec3 = Vec3::new(0.85, 0.30, 1.55);

/// Inertia is computed from the box then scaled up: a real vehicle carries mass
/// at its extremities, and the extra resistance stops the body snapping around
/// under wheel forces. Set generously, because the failure it prevents is the
/// buggy tripping over its own nose on a bad landing and ending the run.
pub const INERTIA_SCALE: f32 = 1.75;

/// Quadratic aerodynamic drag coefficient, `F = -DRAG * v * |v|`.
pub const DRAG: f32 = 0.75;
/// Angular velocity decay per second, applied as an exponential.
pub const ANGULAR_DAMPING_GROUND: f32 = 2.2;
pub const ANGULAR_DAMPING_AIR: f32 = 0.9;

// ---------------------------------------------------------------------------
// Suspension
// ---------------------------------------------------------------------------

pub const WHEEL_RADIUS: f32 = 0.42;
pub const WHEEL_WIDTH: f32 = 0.30;

/// Distance from the strut mount to the wheel centre when fully extended.
pub const SUSPENSION_REST: f32 = 0.60;
/// How far the strut can compress from rest before it bottoms out.
///
/// Bounded by ground clearance: at full compression the wheel centre sits at
/// `mount - (REST - TRAVEL)`, and the tyre has to reach further down than
/// [`CHASSIS_HALF`] does.
pub const SUSPENSION_TRAVEL: f32 = 0.40;

/// Spring rate. At rest each corner carries `MASS * GRAVITY / 4`, which works
/// out to roughly a fifth of the available travel - plenty left for landings.
pub const SUSPENSION_STIFFNESS: f32 = 46_000.0;
/// Compression damping. Deliberately under-damped (zeta ~ 0.45) so the buggy
/// bounces on a hard landing instead of soaking it up like a road car.
pub const SUSPENSION_DAMP_BUMP: f32 = 2_800.0;
/// Extension damping, higher than bump so the wheels do not fly off crests.
pub const SUSPENSION_DAMP_REBOUND: f32 = 4_100.0;
/// Extra progressive rate once the last 15% of travel is used up.
pub const BUMP_STOP_STIFFNESS: f32 = 260_000.0;

/// Anti-roll bar rate, coupling the two wheels on an axle.
pub const ANTI_ROLL: f32 = 13_000.0;

// ---------------------------------------------------------------------------
// Tyres and drivetrain
// ---------------------------------------------------------------------------

/// Peak friction coefficient on dry ground. The friction circle uses this
/// against the wheel's live suspension load, so grip follows weight transfer.
pub const TYRE_GRIP: f32 = 1.20;
/// Multiplier applied to grip when the contact point is under water.
pub const WATER_GRIP_SCALE: f32 = 0.35;

/// Buoyancy at full submersion, as a multiple of the vehicle's own weight.
///
/// Greater than 1, so a submerged buggy rises and settles floating at the
/// surface where it can still be driven. Below 1 it sinks to the bottom of the
/// nearest pool and stays there, which is a soft lock rather than a hazard.
pub const WATER_BUOYANCY: f32 = 1.45;
/// Resistance to moving through water: a linear term plus a quadratic one.
/// Enough to make water cost real time, not so much that it pins the buggy.
pub const WATER_DRAG_LINEAR: f32 = 260.0;
pub const WATER_DRAG_QUADRATIC: f32 = 45.0;

/// Extra damping applied to vertical motion only.
///
/// Buoyancy is a stiff spring - full weight over a fraction of a metre - and
/// with only the general water drag against it the damping ratio is about 0.02,
/// so a buggy dropped in a lake bobs like a cork for the best part of a minute.
/// This is what makes it settle at the surface instead. Kept separate from the
/// drag above because that also resists driving along, where this much
/// resistance would stop the buggy dead.
pub const WATER_HEAVE_DAMPING: f32 = 4_500.0;
/// Seconds mostly submerged before the buggy is fished out onto dry land.
pub const DROWNING_GRACE: f32 = 5.0;

/// Height above the water plane that ground must have before it is remembered
/// as somewhere safe to be put back.
///
/// Generous on purpose. Recovering to the nearest shore drops you a metre from
/// the water you just fell into, on the slope that fed you in, and you are
/// straight back where you started - so a safe spot has to be properly inland,
/// not merely dry.
pub const SAFE_GROUND_CLEARANCE: f32 = 8.0;
/// How aggressively the tyre cancels sideways velocity before the friction
/// circle clips it. Below 1.0 the response is soft, which stops high frequency
/// jitter at low speed.
pub const LATERAL_STIFFNESS: f32 = 0.75;

/// Drive force per driven wheel at zero speed, in newtons.
///
/// Sized against the strong gravity: two driven wheels at this force can pull
/// the buggy up a slope well past anything the terrain generator produces.
/// Anything much less and hills turn into dead ends.
pub const ENGINE_FORCE: f32 = 7_600.0;
/// Speed at which the engine runs out of pull, in m/s.
pub const TOP_SPEED: f32 = 46.0;
/// Reverse is deliberately feeble.
pub const REVERSE_FORCE: f32 = 1_200.0;
pub const BRAKE_FORCE: f32 = 6_500.0;
/// Constant retardation from the drivetrain and tyre deformation.
pub const ROLLING_RESISTANCE: f32 = 220.0;

// ---------------------------------------------------------------------------
// Boost
// ---------------------------------------------------------------------------

/// Engine force multiplier while the boost is lit.
pub const BOOST_FORCE_SCALE: f32 = 2.2;
/// Top speed multiplier while boosting.
pub const BOOST_SPEED_SCALE: f32 = 1.35;
/// Fraction of the tank burnt per second, so a full tank lasts a few seconds.
pub const BOOST_DRAIN: f32 = 0.32;
/// Fraction refilled per second once off the boost.
pub const BOOST_RECHARGE: f32 = 0.17;
/// Delay before the tank starts refilling, so boost cannot be feathered.
pub const BOOST_RECHARGE_DELAY: f32 = 0.8;
/// Boost will not light below this much charge, to stop it stuttering on empty.
pub const BOOST_MINIMUM: f32 = 0.10;

pub const MAX_STEER: f32 = 0.62;
/// Steering lock is scaled down as speed rises, reaching this fraction of
/// [`MAX_STEER`] at [`TOP_SPEED`].
pub const STEER_SPEED_FALLOFF: f32 = 0.32;
/// Radians per second the virtual steering rack can move.
pub const STEER_RATE: f32 = 3.6;

// ---------------------------------------------------------------------------
// Airborne handling
// ---------------------------------------------------------------------------

/// Torque available for mid-air attitude control, as an angular acceleration.
///
/// Generous on purpose. A jump you cannot correct is a jump you crash, and the
/// whole appeal of the genre is saving a bad launch in the air.
pub const AIR_PITCH_CONTROL: f32 = 11.0;
pub const AIR_ROLL_CONTROL: f32 = 12.0;
pub const AIR_YAW_CONTROL: f32 = 3.2;

/// Passive self-righting towards level, so a wild launch tends to come back
/// down on its wheels even with no input.
pub const AIR_SELF_RIGHT: f32 = 3.4;
/// Self-righting is scaled down to this fraction while the driver is giving
/// attitude input, so it assists rather than fights them.
pub const AIR_SELF_RIGHT_WITH_INPUT: f32 = 0.30;

/// Height above the ground at which the landing assist starts blending the
/// chassis towards the slope it is about to touch down on.
pub const LANDING_ASSIST_HEIGHT: f32 = 12.0;
/// Peak strength of that assist, as an angular acceleration.
pub const LANDING_ASSIST: f32 = 7.0;

/// Extra angular damping applied in the air, on top of [`ANGULAR_DAMPING_AIR`],
/// while the driver is asking for an attitude change. Without it the controls
/// build up a spin that keeps going after the input stops.
pub const AIR_INPUT_DAMPING: f32 = 2.6;

// ---------------------------------------------------------------------------
// Chassis / terrain collision
// ---------------------------------------------------------------------------

/// Penalty spring pushing the body out of the ground when it bottoms out or
/// slams into a hillside.
pub const BODY_COLLISION_STIFFNESS: f32 = 220_000.0;
pub const BODY_COLLISION_DAMPING: f32 = 9_000.0;
/// Friction of the chassis dragging along the ground. Low on purpose: a high
/// value plants the nose on touchdown and levers the whole car over it.
pub const BODY_COLLISION_FRICTION: f32 = 0.26;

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
