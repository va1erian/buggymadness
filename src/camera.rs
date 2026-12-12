//! Chase camera.
//!
//! The camera is a damped follower rather than a rigid boom: it lags behind on
//! acceleration and swings out in corners, which is most of what sells the sense
//! of speed. It stays levelled to world up even when the buggy is barrel
//! rolling, because matching the roll of the car looks spectacular for two
//! seconds and is unplayable for the rest of the run.

use macroquad::camera::{Camera, Camera3D};
use macroquad::input::{is_key_down, mouse_delta_position, KeyCode};
use macroquad::math::{Vec2, Vec3, Vec4Swizzles};

use crate::terrain::Terrain;
use crate::vehicle::Vehicle;

/// Near clip plane shared by every camera.
///
/// A standard (non-reversed) depth buffer packs almost all of its precision
/// into the first few multiples of `z_near`; how far it reaches is set far
/// more by the *ratio* `z_far / z_near` than by `z_far` alone. Before the far
/// terrain ring, `z_far` was 1400m against a `z_near` down at 0.1-0.25m - a
/// ratio in the tens of thousands, all of it spent on empty space between
/// the camera and the nearest few metres of ground. Raising `z_far` to reach
/// the far ring (see `config::far_clip`, now live rather than a fixed
/// constant - it follows the tuning panel's `far_view_radius`) without also
/// touching this would have made that ratio - and the depth-fighting it
/// invites wherever two surfaces sit close in world space (the LOD0/LOD1
/// seam, chiefly) - an order of magnitude worse. 1m is still far closer than
/// anything the camera actually needs to resolve: the buggy's own mesh is
/// skipped entirely in cockpit view (see `main.rs::draw_world`), and nothing
/// else legitimately renders this near the eye. `far_view_radius`'s own
/// tuning-panel range tops out at double its default, so even the worst
/// case the slider can reach does not exceed the ratio this constant was
/// originally chosen against.
const NEAR_CLIP: f32 = 1.0;

#[derive(Clone, Copy, PartialEq)]
pub enum CameraMode {
    Chase,
    Far,
    Cockpit,
}

impl CameraMode {
    pub fn next(self) -> Self {
        match self {
            CameraMode::Chase => CameraMode::Far,
            CameraMode::Far => CameraMode::Cockpit,
            CameraMode::Cockpit => CameraMode::Chase,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CameraMode::Chase => "CHASE",
            CameraMode::Far => "WIDE",
            CameraMode::Cockpit => "COCKPIT",
        }
    }

    /// Boom length and height above the car for the chase modes.
    fn boom(self) -> (f32, f32) {
        match self {
            CameraMode::Chase => (8.5, 3.2),
            CameraMode::Far => (14.0, 5.5),
            CameraMode::Cockpit => (0.0, 0.0),
        }
    }
}

pub struct ChaseCamera {
    pub mode: CameraMode,
    position: Vec3,
    look_at: Vec3,
    /// Smoothed field of view, widened by speed.
    fov: f32,
    /// Remaining impact shake, in metres of peak displacement.
    shake: f32,
}

impl ChaseCamera {
    pub fn new(vehicle: &Vehicle) -> Self {
        let mut camera = Self {
            mode: CameraMode::Chase,
            position: vehicle.pos,
            look_at: vehicle.pos,
            fov: BASE_FOV,
            shake: 0.0,
        };
        camera.snap(vehicle);
        camera
    }

    /// Jumps straight to the ideal pose, with no smoothing. Used on spawn and
    /// after a reset so the camera does not fly across the map.
    pub fn snap(&mut self, vehicle: &Vehicle) {
        let (target_position, target_look) = self.ideal(vehicle);
        self.position = target_position;
        self.look_at = target_look;
    }

    /// Kicks the camera after a heavy landing or a crash. `impact` is the
    /// closing speed of the hit, in m/s.
    pub fn add_shake(&mut self, impact: f32) {
        self.shake = (self.shake + impact * 0.02).min(0.7);
    }

    pub fn update(&mut self, vehicle: &Vehicle, terrain: &Terrain, dt: f32) {
        let (target_position, target_look) = self.ideal(vehicle);

        // Exponential smoothing, framerate independent. The look-at point chases
        // harder than the camera body so the car stays centred while the boom
        // itself lags and swings.
        self.position = damp(self.position, target_position, 6.0, dt);
        self.look_at = damp(self.look_at, target_look, 12.0, dt);

        // Never let the ground clip through the lens - the ground on the
        // car's own level, so a lens swung up under a deck the car drives
        // beneath is not lifted onto the deck.
        let (x, z) = (self.position.x, self.position.z);
        let level = self.position.y.min(vehicle.pos.y + 2.0);
        let floor = terrain.ground(x, z, level) + 1.2;
        if self.position.y < floor {
            self.position.y = floor;
        }
        // Nor, in a tunnel, the lining: keep under its crown and inside its
        // walls, so the lens never ends up in the hill. Over the hill (a
        // buggy driven across it) the lens is left be.
        let at = Vec2::new(x, z);
        let under_hill = self.position.y < terrain.natural_height(x, z);
        if let Some((crown, inside)) = terrain
            .structures()
            .inside_tunnel(at, 1.2)
            .filter(|_| under_hill)
        {
            self.position.x = inside.x;
            self.position.z = inside.y;
            self.position.y = self.position.y.min(crown - 1.0).max(floor);
        }
        // Nor, under a deck, the slab.
        if let Some(soffit) = terrain.structures().under_deck(at, vehicle.pos.y) {
            self.position.y = self.position.y.min(soffit - 0.8).max(floor);
        }

        let speed_factor = (vehicle.speed() / 45.0).clamp(0.0, 1.0);
        self.fov = damp_scalar(self.fov, BASE_FOV + speed_factor * 0.20, 3.0, dt);
        self.shake *= (-5.0 * dt).exp();
    }

    pub fn camera3d(&self, far_clip: f32) -> Camera3D {
        Camera3D {
            position: self.position + self.shake_offset(),
            target: self.look_at,
            up: Vec3::Y,
            fovy: self.fov,
            z_near: NEAR_CLIP,
            z_far: far_clip,
            ..Default::default()
        }
    }

    pub fn position(&self) -> Vec3 {
        self.position
    }

    /// A fast, incoherent wobble scaled by the current shake level. Three
    /// mutually prime frequencies keep it from looking like a clean orbit.
    fn shake_offset(&self) -> Vec3 {
        if self.shake < 1e-3 {
            return Vec3::ZERO;
        }
        let t = macroquad::time::get_time() as f32;
        Vec3::new((t * 47.0).sin(), (t * 39.0).cos(), (t * 53.0).sin()) * self.shake
    }

    /// Where the camera would sit right now with no smoothing at all.
    fn ideal(&self, vehicle: &Vehicle) -> (Vec3, Vec3) {
        if self.mode == CameraMode::Cockpit {
            // Rigidly attached, so the cockpit view rolls with the car.
            let eye = vehicle.pos + vehicle.rot * Vec3::new(0.0, 0.75, -0.35);
            return (eye, eye + vehicle.forward() * 10.0 + vehicle.up() * 0.5);
        }

        let (distance, height) = self.mode.boom();

        // Aim the boom along the flattened heading, but blend towards the
        // direction of travel at speed so the camera looks where the car is
        // actually going during a slide.
        let heading = flatten(vehicle.forward());
        let travel = flatten(vehicle.vel);
        let blend = (vehicle.speed() / 18.0).clamp(0.0, 1.0) * 0.45;
        let boom_dir = heading.lerp(travel, blend).normalize_or(heading);

        let position = vehicle.pos - boom_dir * distance + Vec3::Y * height;
        // Look slightly ahead of the car, further ahead the faster it is going.
        let look = vehicle.pos + Vec3::Y * 1.1 + boom_dir * (2.0 + vehicle.speed() * 0.12);
        (position, look)
    }
}

/// A detached flying camera for screenshotting the world without the buggy in
/// the way. Mouse-look plus WASD/space/ctrl movement, independent of the
/// chase camera and the vehicle simulation entirely.
pub struct FreeCamera {
    pub position: Vec3,
    /// Radians, measured from +X towards +Z.
    yaw: f32,
    /// Radians, clamped shy of straight up/down to keep `forward` well defined.
    pitch: f32,
}

const LOOK_SENSITIVITY: f32 = 2.4;
const MOVE_SPEED: f32 = 18.0;
const BOOST_MULTIPLIER: f32 = 4.0;
const PITCH_LIMIT: f32 = 1.5;

impl FreeCamera {
    /// Starts looking the same direction `camera3d` was, so switching into
    /// noclip does not jump-cut the view.
    pub fn from_camera3d(camera3d: &Camera3D) -> Self {
        let looking = (camera3d.target - camera3d.position).normalize_or(Vec3::NEG_Z);
        Self {
            position: camera3d.position,
            yaw: looking.z.atan2(looking.x),
            pitch: looking.y.clamp(-1.0, 1.0).asin(),
        }
    }

    /// Points the camera at `target` outright, bypassing mouse look - for
    /// scripted camera moves (a render benchmark's flythrough) rather than
    /// the player's own WASD/mouse control.
    pub fn look_towards(&mut self, target: Vec3) {
        let looking = (target - self.position).normalize_or(Vec3::NEG_Z);
        self.yaw = looking.z.atan2(looking.x);
        self.pitch = looking.y.clamp(-1.0, 1.0).asin();
    }

    pub fn forward(&self) -> Vec3 {
        Vec3::new(
            self.yaw.cos() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.sin() * self.pitch.cos(),
        )
    }

    /// Advances the camera from mouse look and WASD/space/ctrl movement.
    /// Assumes the cursor is grabbed, so `mouse_delta_position` is pure look
    /// input rather than the pointer bumping into the edge of the window.
    pub fn update(&mut self, dt: f32) {
        let look = mouse_delta_position();
        self.yaw -= look.x * LOOK_SENSITIVITY;
        self.pitch = (self.pitch - look.y * LOOK_SENSITIVITY).clamp(-PITCH_LIMIT, PITCH_LIMIT);

        let forward = self.forward();
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let mut direction = Vec3::ZERO;
        if is_key_down(KeyCode::W) {
            direction += forward;
        }
        if is_key_down(KeyCode::S) {
            direction -= forward;
        }
        if is_key_down(KeyCode::D) {
            direction += right;
        }
        if is_key_down(KeyCode::A) {
            direction -= right;
        }
        if is_key_down(KeyCode::Space) {
            direction += Vec3::Y;
        }
        if is_key_down(KeyCode::LeftControl) {
            direction -= Vec3::Y;
        }

        let speed = if is_key_down(KeyCode::LeftShift) {
            MOVE_SPEED * BOOST_MULTIPLIER
        } else {
            MOVE_SPEED
        };
        self.position += direction.normalize_or(Vec3::ZERO) * speed * dt;
    }

    pub fn camera3d(&self, far_clip: f32) -> Camera3D {
        Camera3D {
            position: self.position,
            target: self.position + self.forward(),
            up: Vec3::Y,
            fovy: BASE_FOV,
            z_near: NEAR_CLIP,
            z_far: far_clip,
            ..Default::default()
        }
    }
}

const BASE_FOV: f32 = 0.95;

/// Drops the vertical component and renormalises, falling back to the forward
/// axis for a vector with no horizontal component at all.
fn flatten(v: Vec3) -> Vec3 {
    let flat = Vec3::new(v.x, 0.0, v.z);
    if flat.length_squared() > 1e-6 {
        flat.normalize()
    } else {
        Vec3::NEG_Z
    }
}

/// Framerate-independent exponential approach.
fn damp(current: Vec3, target: Vec3, rate: f32, dt: f32) -> Vec3 {
    current.lerp(target, 1.0 - (-rate * dt).exp())
}

fn damp_scalar(current: f32, target: f32, rate: f32, dt: f32) -> f32 {
    current + (target - current) * (1.0 - (-rate * dt).exp())
}

/// Projects a world point into normalised screen space, where `(0, 0)` is the
/// top left of the window and `(1, 1)` the bottom right. Returns `None` for
/// points behind the camera, which have no meaningful screen position.
pub fn project(camera: &Camera3D, point: Vec3) -> Option<(f32, f32)> {
    let clip = camera.matrix() * point.extend(1.0);
    if clip.w <= 0.01 {
        return None;
    }
    let ndc = clip.xyz() / clip.w;
    Some(((ndc.x + 1.0) * 0.5, (1.0 - ndc.y) * 0.5))
}
