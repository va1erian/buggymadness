//! The showroom's scene: a turntable set into an endless floor, the car posed on it, and the camera that frames it.
//!
//! It stands far outside any world, so no town's lamps reach it, and is
//! drawn with the world's own material and sky, lit at the hour being
//! looked at: the car shows its paint as it will in the race.

use std::f32::consts::{PI, TAU};

use macroquad::models::Mesh;
use macroquad::prelude::*;

use super::{ease_in_out, ease_out, Showroom, Step, CONFIRM, SLIDE};
use crate::carmodel::Car;
use crate::config::WHEEL_RADIUS;
use crate::gpu::GpuMesh;
use crate::hud::SelectLayout;
use crate::mesh::MeshBuilder;
use crate::tuning::Tuning;
use crate::vehicle::Vehicle;

/// Where the showroom stands: kilometres past the edge of any world.
pub(crate) const ORIGIN: Vec3 = Vec3::new(9_000.0, 0.0, 9_000.0);
/// How far the floor reaches; the fog has swallowed it well before.
const FLOOR_RADIUS: f32 = 220.0;
/// Where the fog starts and finishes, from the camera: the floor fades into
/// the haze at the horizon, so it never shows an edge.
pub(crate) const FOG: Vec2 = Vec2::new(35.0, 190.0);
/// The camera's vertical field of view: long, so the car is not distorted.
const FOV: f32 = 0.6;
/// How far above the car the camera looks down from, in radians.
const ELEVATION: f32 = 0.2;
/// The turntable's turn, radians a second.
const TURN_RATE: f32 = 0.3;
/// The camera's bearing round the car from the noon sun, so the sun is
/// over the camera's shoulder for most of the day.
const BEARING: f32 = 0.6;
/// The rim of light round the turntable, and its glow.
const RIM: f32 = 0.14;
const RIM_COLOUR: Vec3 = Vec3::new(1.0, 0.72, 0.18);

/// How much of a car the camera has to fit in, by its shape at rest.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    /// Half its length corner to corner, the most it is wide as it turns.
    reach: f32,
    height: f32,
}

/// A car to draw this frame, posed.
pub(crate) struct Posed {
    pub(crate) car: Car,
    pub(crate) vehicle: Vehicle,
}

/// The frame's camera, the cars in their poses and the turntable's turn.
pub(crate) struct Shot {
    pub(crate) camera: Camera3D,
    pub(crate) cars: Vec<Posed>,
    pub(crate) turntable: Mat4,
}

/// The scene's meshes, built once, and on the GPU once it can take them.
pub(crate) struct Stage {
    bounds: Vec<Bounds>,
    /// The floor round the turntable, in place.
    floor: Mesh,
    /// The turntable, round its own centre, turned by [`Shot::turntable`].
    turntable: Mesh,
    gpu: Option<[GpuMesh; 2]>,
    /// The shadow volume's half-width, enough for a low sun's long shadow.
    pub(crate) shadow_extent: f32,
}

/// The camera distance that fits a car `half_width` across (as it turns)
/// and `half_height` tall into the part `room` (`0..1` of the width and
/// height) of a view `fovy` tall at `aspect`, its near side `depth` closer.
pub(crate) fn fit_distance(
    half_width: f32,
    half_height: f32,
    depth: f32,
    fovy: f32,
    aspect: f32,
    room: Vec2,
) -> f32 {
    let t = (fovy * 0.5).tan();
    let across = half_width / (t * aspect * room.x).max(1.0e-3);
    let up = half_height / (t * room.y).max(1.0e-3);
    across.max(up) + depth
}

/// `car` standing on its wheels on the floor at `at`, turned to `yaw`,
/// its front wheels steered `steer`, its springs settled under its weight
/// - and pressed `dip` further, for a bounce.
pub(crate) fn pose(tuning: &Tuning, at: Vec3, yaw: f32, steer: f32, dip: f32) -> Vehicle {
    let mut vehicle = Vehicle::new(at, yaw);
    let rest = tuning.suspension_rest;
    let sag = tuning.mass * tuning.gravity / 4.0 / tuning.suspension_stiffness.max(1.0);
    let length = (rest - sag.clamp(0.0, rest * 0.5) - dip).clamp(rest * 0.2, rest);
    let mount = vehicle.wheels[0].spec.mount.y;
    for wheel in &mut vehicle.wheels {
        wheel.suspension_length = length;
        wheel.compression = rest - length;
        wheel.grounded = true;
    }
    vehicle.pos = at + Vec3::Y * (WHEEL_RADIUS - mount + length);
    vehicle.steer_angle = steer;
    vehicle
}

impl Stage {
    pub(crate) fn new(tuning: &Tuning) -> Self {
        let bounds: Vec<Bounds> = Car::ALL.iter().map(|&car| measure(tuning, car)).collect();
        let reach = bounds.iter().map(|b| b.reach).fold(1.0, f32::max);
        let radius = reach * 1.12 + 0.25;
        Self {
            floor: floor(radius),
            turntable: turntable(radius),
            gpu: None,
            shadow_extent: (reach * 4.0).max(12.0),
            bounds,
        }
    }

    /// Puts the meshes on the GPU, once; false where that is unavailable.
    pub(crate) fn upload(&mut self) -> bool {
        if self.gpu.is_none() {
            let floor = GpuMesh::upload(&self.floor, None);
            let turntable = GpuMesh::upload(&self.turntable, None);
            self.gpu = floor.zip(turntable).map(|(a, b)| [a, b]);
        }
        self.gpu.is_some()
    }

    /// The floor and the turntable on the GPU, if they are there.
    pub(crate) fn gpu(&self) -> Option<&[GpuMesh; 2]> {
        self.gpu.as_ref()
    }

    /// The floor and the turntable, turned by `turntable`, as meshes.
    pub(crate) fn meshes(&self, turntable: Mat4) -> [Mesh; 2] {
        let copy = |mesh: &Mesh| Mesh {
            vertices: mesh.vertices.clone(),
            indices: mesh.indices.clone(),
            texture: None,
        };
        let mut turned = copy(&self.turntable);
        for v in &mut turned.vertices {
            v.position = turntable.transform_point3(v.position);
            let n = turntable.transform_vector3(v.normal.truncate());
            v.normal = n.extend(v.normal.w);
        }
        [copy(&self.floor), turned]
    }

    /// The frame on `step`: the camera, framing the car in `layout`'s stage
    /// on a `width` by `height` window, and the cars posed - two while one
    /// slides out and the next in. The camera keeps the noon sun (by the
    /// tuning's heading) over its shoulder.
    pub(crate) fn shot(
        &self,
        showroom: &Showroom,
        step: Step,
        layout: &SelectLayout,
        (width, height): (f32, f32),
        tuning: &Tuning,
    ) -> Shot {
        let cars = &showroom.cars;
        let slide = if step == Step::Car {
            cars.progress()
        } else {
            1.0
        };
        let bounds = |index: usize| self.bounds[index % self.bounds.len()];
        let (from, to) = (bounds(cars.previous()), bounds(cars.index()));
        let lerp = |a: f32, b: f32| a + (b - a) * slide;
        let (reach, height_m) = (lerp(from.reach, to.reach), lerp(from.height, to.height));

        // The camera: over the shoulder of the noon sun, swaying a little.
        let clock = showroom.clock;
        let noon = crate::gfx::daylight(12.0, tuning.sun_heading).light;
        let bearing = noon.z.atan2(noon.x) + BEARING + 0.05 * (clock * 0.21).sin();
        let elevation = ELEVATION + 0.02 * (clock * 0.29).sin();
        let back = Vec3::new(
            bearing.cos() * elevation.cos(),
            elevation.sin(),
            bearing.sin() * elevation.cos(),
        );
        let aspect = width / height.max(1.0);
        let arrows = layout.left.w + layout.right.w;
        let room = Vec2::new(
            ((layout.stage.w - arrows) / width).clamp(0.2, 1.0) * 0.96,
            (layout.stage.h / height.max(1.0)).clamp(0.15, 1.0) * 0.9,
        );
        let half_height = height_m * 0.5 * elevation.cos() + reach * elevation.sin();
        let mut distance = fit_distance(reach, half_height, reach * 0.6, FOV, aspect, room);
        // Pulled back as the screen opens, and punched in on the confirm.
        distance *= 1.0 + 0.28 * (1.0 - ease_out(showroom.opened / 0.9));
        if let Some(t) = showroom.leaving {
            distance *= 1.0 - 0.06 * (PI * (t / CONFIRM).min(1.0)).sin();
        }
        let centre = ORIGIN + Vec3::Y * (height_m * 0.5);
        let eye = centre + back * distance;
        let forward = -back;
        let up = (Vec3::Y - forward * Vec3::Y.dot(forward)).normalize_or(Vec3::Y);
        // Aimed so the car sits in the middle of the stage, not the window.
        let lift = 1.0 - 2.0 * layout.stage.center().y / height.max(1.0);
        let target = centre - up * lift * distance * (FOV * 0.5).tan();
        let camera = Camera3D {
            position: eye,
            target,
            up: Vec3::Y,
            fovy: FOV,
            aspect: Some(aspect),
            z_near: 0.3,
            z_far: 900.0,
            ..Default::default()
        };

        // The turntable, spun up as the screen opens, then turning slowly
        // with the car on it, front three-quarters on to begin with.
        let facing = (-back.x).atan2(-back.z) + PI;
        let spin = 1.6 * (1.0 - ease_out(showroom.opened / 1.1));
        let yaw = facing - 0.65 + clock * TURN_RATE - spin;
        let steer = 0.3 * (clock * 0.45).sin();
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let off = distance * (FOV * 0.5).tan() * aspect + reach * 1.3;
        let direction = cars.direction() as f32;
        let mut posed = Vec::new();
        if slide < 1.0 && cars.previous() != cars.index() {
            let at = ORIGIN - right * direction * off * slide;
            let car = Car::from_index(cars.previous());
            let turn = direction * 0.9 * slide;
            posed.push(Posed {
                car,
                vehicle: pose(tuning, at, yaw + turn, steer, 0.0),
            });
        }
        // The car arriving settles on its springs.
        let landed = (cars.since() - SLIDE).max(0.0);
        let dip = if step == Step::Car && cars.since() < 3.0 {
            0.05 * (-5.0 * landed).exp() * (14.0 * landed).sin()
        } else {
            0.0
        };
        let arrive = 1.0 - ease_in_out(slide);
        posed.push(Posed {
            car: Car::from_index(cars.index()),
            vehicle: pose(
                tuning,
                ORIGIN + right * direction * off * arrive,
                yaw - direction * 0.9 * arrive,
                steer,
                dip,
            ),
        });
        Shot {
            camera,
            cars: posed,
            turntable: Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), ORIGIN),
        }
    }
}

/// How big `car` is, posed at rest.
fn measure(tuning: &Tuning, car: Car) -> Bounds {
    let vehicle = pose(tuning, Vec3::ZERO, 0.0, 0.0, 0.0);
    let mesh = crate::render::buggy(&vehicle, car, None, Vec3::ZERO, false).mesh;
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in &mesh.vertices {
        lo = lo.min(v.position);
        hi = hi.max(v.position);
    }
    if lo.x > hi.x {
        return Bounds {
            reach: 2.2,
            height: 1.3,
        };
    }
    let half = (hi - lo) * 0.5;
    Bounds {
        reach: Vec2::new(half.x, half.z).length(),
        height: hi.y.max(0.5),
    }
}

/// The floor: a ring from the turntable's rim out to the fog, a polished
/// grey with a few lines round the turntable, darkening outwards.
fn floor(inner: f32) -> Mesh {
    const SIDES: usize = 72;
    let near = Vec3::splat(0.30);
    let far = Vec3::new(0.24, 0.25, 0.27);
    let line = Vec3::splat(0.17);
    // Rings outwards, each with its colour; a line is a narrow band.
    let mut rings: Vec<(f32, Vec3)> = vec![(inner + RIM, near)];
    for (at, width) in [(1.2, 0.08), (2.8, 0.06), (5.0, 0.05)] {
        let r = inner + RIM + at;
        rings.extend([(r, near), (r, line), (r + width, line), (r + width, near)]);
    }
    let mut r = inner + RIM + 8.0;
    while r < FLOOR_RADIUS {
        let t = ((r - inner) / 60.0).min(1.0);
        rings.push((r, near.lerp(far, t)));
        r *= 1.35;
    }
    rings.push((FLOOR_RADIUS, far));

    let mut b = MeshBuilder::new();
    b.with_gloss(0.55, |b| {
        for (radius, colour) in &rings {
            for side in 0..SIDES {
                let a = side as f32 / SIDES as f32 * TAU;
                let p = ORIGIN + Vec3::new(a.cos() * radius, 0.0, a.sin() * radius);
                b.vertex(p, Vec3::Y, *colour);
            }
        }
    });
    for ring in 0..rings.len() - 1 {
        let (inner, outer) = (ring * SIDES, (ring + 1) * SIDES);
        for side in 0..SIDES {
            let next = (side + 1) % SIDES;
            let [a, b0, c, d] =
                [inner + side, inner + next, outer + next, outer + side].map(|i| i as u16);
            // Wound to face up.
            b.indices.extend_from_slice(&[a, b0, c, a, c, d]);
        }
    }
    b.finish()
}

/// The turntable round its own centre: a dark disc in alternating
/// segments, so its turn shows, inside a rim of light.
fn turntable(radius: f32) -> Mesh {
    const SEGMENTS: usize = 36;
    let mut b = MeshBuilder::new();
    let point = |i: usize, r: f32, y: f32| {
        let a = i as f32 / SEGMENTS as f32 * TAU;
        Vec3::new(a.cos() * r, y, a.sin() * r)
    };
    b.with_gloss(0.8, |b| {
        for i in 0..SEGMENTS {
            let shade = if i % 2 == 0 { 0.12 } else { 0.155 };
            let colour = Vec3::new(shade, shade, shade * 1.06);
            let (p, q) = (point(i, radius, 0.01), point(i + 1, radius, 0.01));
            b.triangle(Vec3::Y * 0.01, q, p, colour, 1.0);
        }
    });
    b.lamp(1.6, false, |b| {
        for i in 0..SEGMENTS {
            let (a, b0) = (point(i, radius, 0.012), point(i + 1, radius, 0.012));
            let (c, d) = (
                point(i + 1, radius + RIM, 0.012),
                point(i, radius + RIM, 0.012),
            );
            b.quad(a, b0, c, d, RIM_COLOUR, 1.0);
        }
    });
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrower_window_stands_the_camera_further_back() {
        let room = Vec2::new(0.8, 0.5);
        let wide = fit_distance(2.2, 1.0, 1.0, FOV, 16.0 / 9.0, room);
        let narrow = fit_distance(2.2, 1.0, 1.0, FOV, 4.0 / 3.0, room);
        let portrait = fit_distance(2.2, 1.0, 1.0, FOV, 9.0 / 20.0, room);
        assert!(wide > 2.2 && narrow > wide && portrait > narrow);
        // A short window is fitted by its height instead.
        let letterbox = fit_distance(2.2, 1.0, 1.0, FOV, 21.0 / 9.0, Vec2::new(0.8, 0.2));
        assert!(letterbox > wide);
    }

    #[test]
    fn a_posed_car_stands_on_the_floor_on_settled_springs() {
        let tuning = Tuning::default();
        let at = Vec3::new(3.0, 1.0, -2.0);
        let car = pose(&tuning, at, 0.4, 0.2, 0.0);
        for wheel in &car.wheels {
            let bottom = wheel.centre(car.pos, car.rot).y - WHEEL_RADIUS;
            assert!((bottom - at.y).abs() < 1.0e-4, "on the floor");
            assert!(wheel.compression > 0.0, "settled, not hanging");
        }
        // A bounce presses it down without lifting a wheel.
        let dipped = pose(&tuning, at, 0.4, 0.2, 0.03);
        assert!(dipped.pos.y < car.pos.y);
        let wheel = &dipped.wheels[0];
        assert!((wheel.centre(dipped.pos, dipped.rot).y - WHEEL_RADIUS - at.y).abs() < 1.0e-4);
    }
}
