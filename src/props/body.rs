//! A prop in flight as a rigid body, and the impulses between bodies.
//!
//! A body is a compound of boxes; an impulse separates it from whatever it
//! touches.

use macroquad::prelude::*;

use super::Shape;

/// A rigid body: a struck prop until it comes to rest.
pub(super) struct Body {
    /// Index of the prop it is.
    pub prop: usize,
    /// Centre of mass, world space.
    pub pos: Vec3,
    pub rot: Quat,
    pub vel: Vec3,
    pub ang_vel: Vec3,
    pub inv_mass: f32,
    /// Inverse of the inertia about each axis of the prop's own frame.
    pub inv_inertia: Vec3,
    /// How long it has been all but still on the ground, in seconds.
    pub still: f32,
    /// How long it has been moving, in seconds.
    pub age: f32,
    /// Whether it touched anything this step: the ground, a wall, a car or
    /// another prop. Only a prop resting on something counts as still.
    pub touching: bool,
    /// Its mesh on the GPU, once drawn.
    pub gpu: Option<crate::gpu::GpuMesh>,
}

impl Body {
    pub fn new(prop: usize, pos: Vec3, rot: Quat, mass: f32, shapes: &[Shape]) -> Self {
        // The inertia of the box round all of it: not exact for an L-shaped
        // lamp, but it tumbles like one.
        let (lo, hi) = shapes.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), s| (lo.min(s.centre - s.half), hi.max(s.centre + s.half)),
        );
        let size = (hi - lo).max(Vec3::splat(0.1));
        let sq = size * size;
        let inertia = Vec3::new(sq.y + sq.z, sq.x + sq.z, sq.x + sq.y) * (mass / 12.0);
        Self {
            prop,
            pos,
            rot,
            vel: Vec3::ZERO,
            ang_vel: Vec3::ZERO,
            inv_mass: 1.0 / mass,
            inv_inertia: inertia.recip(),
            still: 0.0,
            age: 0.0,
            touching: false,
            gpu: None,
        }
    }

    /// Moves it on by `dt` under gravity, with a little air drag.
    pub fn integrate(&mut self, gravity: f32, dt: f32) {
        self.vel.y -= gravity * dt;
        self.vel *= 1.0 - 0.05 * dt;
        self.ang_vel *= 1.0 - 0.3 * dt;
        self.pos += self.vel * dt;
        let spin = Quat::from_xyzw(self.ang_vel.x, self.ang_vel.y, self.ang_vel.z, 0.0);
        let turned = self.rot + spin * self.rot * (0.5 * dt);
        self.rot = turned.normalize();
        self.age += dt;
        self.touching = false;
    }

    /// The world-space corners of `shape`, posed as it is now.
    pub fn corners(&self, shape: &Shape) -> [Vec3; 8] {
        box_corners(self.pos, self.rot, shape)
    }

    /// The transform that draws it.
    pub fn transform(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.rot, self.pos)
    }
}

/// The corners of `shape` on a prop whose centre of mass is at `pos`, turned
/// by `rot`.
pub(super) fn box_corners(pos: Vec3, rot: Quat, shape: &Shape) -> [Vec3; 8] {
    let mut out = [Vec3::ZERO; 8];
    for (k, corner) in out.iter_mut().enumerate() {
        let sign = Vec3::new(
            if k & 1 == 0 { -1.0 } else { 1.0 },
            if k & 2 == 0 { -1.0 } else { 1.0 },
            if k & 4 == 0 { -1.0 } else { 1.0 },
        );
        *corner = pos + rot * (shape.centre + shape.half * sign);
    }
    out
}

/// The corners of `shape` (posed as for [`box_corners`]) and points along
/// its edges between them, at most `spacing` apart, into `out`.
pub(super) fn edge_points(pos: Vec3, rot: Quat, shape: &Shape, spacing: f32, out: &mut Vec<Vec3>) {
    let corners = box_corners(pos, rot, shape);
    out.extend_from_slice(&corners);
    // Corner `k`'s bits are its sides along x, y and z: an edge joins two
    // corners a bit apart.
    for (axis, bit) in [(0, 1), (1, 2), (2, 4)] {
        let length = shape.half[axis] * 2.0;
        let steps = (length / spacing).ceil() as usize;
        for k in (0..8).filter(|k| k & bit == 0) {
            let (from, to) = (corners[k], corners[k | bit]);
            for step in 1..steps {
                out.push(from.lerp(to, step as f32 / steps as f32));
            }
        }
    }
}

/// How deep `p` is inside the box at `centre`, turned by `rot`, of
/// half-size `half`: the face it is nearest to leaving by, as an outward
/// normal, and the distance to it. Without `floor`, never the bottom face:
/// a car pushes what it hits away or lifts it, never into the ground.
pub(super) fn inside(
    p: Vec3,
    centre: Vec3,
    rot: Quat,
    half: Vec3,
    floor: bool,
) -> Option<(Vec3, f32)> {
    let local = rot.inverse() * (p - centre);
    let room = half - local.abs();
    if room.min_element() <= 0.0 {
        return None;
    }
    let up_room = if floor || local.y > 0.0 {
        room.y
    } else {
        f32::MAX
    };
    let (axis, depth) = if room.x < up_room && room.x < room.z {
        (Vec3::X * local.x.signum(), room.x)
    } else if up_room < room.z {
        (Vec3::Y * local.y.signum(), room.y)
    } else {
        (Vec3::Z * local.z.signum(), room.z)
    };
    Some((rot * axis, depth))
}

/// A car as the props see it: one box round the chassis, roll cage and
/// wheels, with the car's mass and motion.
#[derive(Clone, Copy, Debug)]
pub(super) struct CarBox {
    pub centre: Vec3,
    pub rot: Quat,
    pub half: Vec3,
    /// Centre of mass, for its spin.
    pub pos: Vec3,
    pub vel: Vec3,
    pub ang_vel: Vec3,
    pub inv_mass: f32,
}

impl CarBox {
    /// Half-size of the box round a buggy, in metres.
    pub const HALF: Vec3 = Vec3::new(1.0, 0.6, 1.95);
    /// Where that box's centre sits from the centre of mass, in body space.
    pub const OFFSET: Vec3 = Vec3::new(0.0, 0.35, 0.0);

    pub fn of(vehicle: &crate::vehicle::Vehicle, mass: f32) -> Self {
        Self {
            centre: vehicle.pos + vehicle.rot * Self::OFFSET,
            rot: vehicle.rot,
            half: Self::HALF,
            pos: vehicle.pos,
            vel: vehicle.vel,
            ang_vel: vehicle.ang_vel,
            inv_mass: 1.0 / mass,
        }
    }
}

/// Something an impulse can be applied to.
pub(super) trait Rigid {
    fn velocity_at(&self, p: Vec3) -> Vec3;
    /// How much the velocity at `p` along `n` changes per unit impulse.
    fn give(&self, p: Vec3, n: Vec3) -> f32;
    fn push(&mut self, p: Vec3, impulse: Vec3);
    fn inv_mass(&self) -> f32;
    fn shift(&mut self, by: Vec3);
}

impl Body {
    fn inv_inertia_times(&self, v: Vec3) -> Vec3 {
        self.rot * (self.inv_inertia * (self.rot.inverse() * v))
    }
}

impl Rigid for Body {
    fn velocity_at(&self, p: Vec3) -> Vec3 {
        self.vel + self.ang_vel.cross(p - self.pos)
    }
    fn give(&self, p: Vec3, n: Vec3) -> f32 {
        let r = p - self.pos;
        let rn = r.cross(n);
        self.inv_mass + rn.dot(self.inv_inertia_times(rn))
    }
    fn push(&mut self, p: Vec3, impulse: Vec3) {
        self.vel += impulse * self.inv_mass;
        let r = p - self.pos;
        self.ang_vel += self.inv_inertia_times(r.cross(impulse));
    }
    fn inv_mass(&self) -> f32 {
        self.inv_mass
    }
    fn shift(&mut self, by: Vec3) {
        self.pos += by;
    }
}

/// A car takes the push in its speed only: turning it is the tyres' and the
/// suspension's business, and a lamp post should not spin a buggy.
impl Rigid for CarBox {
    fn velocity_at(&self, p: Vec3) -> Vec3 {
        self.vel + self.ang_vel.cross(p - self.pos)
    }
    fn give(&self, _: Vec3, _: Vec3) -> f32 {
        self.inv_mass
    }
    fn push(&mut self, _: Vec3, impulse: Vec3) {
        self.vel += impulse * self.inv_mass;
    }
    fn inv_mass(&self) -> f32 {
        self.inv_mass
    }
    fn shift(&mut self, by: Vec3) {
        self.centre += by;
        self.pos += by;
    }
}

/// The ground and the walls: they do not move.
pub(super) struct Fixed;

impl Rigid for Fixed {
    fn velocity_at(&self, _: Vec3) -> Vec3 {
        Vec3::ZERO
    }
    fn give(&self, _: Vec3, _: Vec3) -> f32 {
        0.0
    }
    fn push(&mut self, _: Vec3, _: Vec3) {}
    fn inv_mass(&self) -> f32 {
        0.0
    }
    fn shift(&mut self, _: Vec3) {}
}

/// A point where `a` touches `b`: `normal` points from `b` into `a`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Contact {
    pub point: Vec3,
    pub normal: Vec3,
    pub depth: f32,
}

/// How the two surfaces meet.
#[derive(Clone, Copy)]
pub(super) struct Surface {
    pub bounce: f32,
    pub friction: f32,
}

/// Passes [`resolve`] makes over the contacts.
const PASSES: usize = 3;

/// Separates `a` and `b` at each of `contacts`: an impulse that stops them
/// closing (and throws them apart by `bounce`, if fast enough to), friction
/// along the surface, and the deepest overlap pushed out, shared by mass.
/// Returns the change in `b`'s speed.
pub(super) fn resolve(
    a: &mut impl Rigid,
    b: &mut impl Rigid,
    contacts: &[Contact],
    surface: Surface,
) -> f32 {
    let mut on_b = Vec3::ZERO;
    let deepest = contacts
        .iter()
        .copied()
        .max_by(|x, y| x.depth.total_cmp(&y.depth));
    // A few passes, so contacts sharing a load share it, rather than the
    // first taking all of it and spinning the prop for the next to undo.
    for c in (0..PASSES).flat_map(|_| contacts) {
        let closing = (a.velocity_at(c.point) - b.velocity_at(c.point)).dot(c.normal);
        if closing >= 0.0 {
            continue;
        }
        let give = a.give(c.point, c.normal) + b.give(c.point, c.normal);
        if give <= 0.0 {
            continue;
        }
        // Slow contacts do not bounce, or a resting prop would jitter.
        let bounce = if closing < -1.0 { surface.bounce } else { 0.0 };
        let j = -(1.0 + bounce) * closing / give;
        a.push(c.point, c.normal * j);
        b.push(c.point, -c.normal * j);
        on_b -= c.normal * j;

        let relative = a.velocity_at(c.point) - b.velocity_at(c.point);
        let slide = relative - c.normal * relative.dot(c.normal);
        let speed = slide.length();
        if speed > 1e-4 {
            let along = slide / speed;
            let give = a.give(c.point, along) + b.give(c.point, along);
            let jt = (speed / give.max(1e-6)).min(surface.friction * j);
            a.push(c.point, -along * jt);
            b.push(c.point, along * jt);
            on_b += along * jt;
        }
    }
    if let Some(d) = deepest {
        let total = a.inv_mass() + b.inv_mass();
        if total > 0.0 {
            a.shift(d.normal * d.depth * (a.inv_mass() / total));
            b.shift(-d.normal * d.depth * (b.inv_mass() / total));
        }
    }
    on_b.length() * b.inv_mass()
}
