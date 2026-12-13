//! The cars: each a model read from its text description (see
//! [`crate::carmodel`]), drawn in its current pose.
//!
//! Most of a car never changes shape - body, fittings, driver, a wheel - so
//! those are built once, in body space, into templates ([`Templates`]),
//! uploaded to the GPU once ([`BuggyModels`]) and drawn every frame at a
//! model matrix per car and per wheel. That is most of the twenty thousand
//! vertices; rebuilding or even re-uploading them per car per pass cost more
//! than a millisecond a frame with the fleet on screen.
//!
//! What is left is built on the CPU each frame: the suspension, since its
//! arms, springs and tie rods follow every wheel's travel and steer, and the
//! painted panels, built in white and tinted per car so the CPU fleet can
//! share every template. Where retained drawing is unavailable the rigid
//! parts are copied into that same mesh instead.

use std::sync::OnceLock;

use macroquad::math::{Mat3, Mat4, Quat, Vec3};
use macroquad::models::{Mesh, Vertex};

use crate::carmodel::{Car, Model, Slot};
use crate::gpu::GpuMesh;
use crate::mesh::MeshBuilder;
use crate::vehicle::Vehicle;

mod suspension;

#[cfg(test)]
mod tests;

/// The default body colour, for the player's car.
const BODY_COLOUR: Vec3 = Vec3::new(0.86, 0.28, 0.10);

/// Beyond this far from the eye, wheels drop to their plain version: a tread
/// block is a pixel or two by then, and the fleet's twenty wheels are most of
/// the vertex count.
const FAR_DETAIL: f32 = 45.0;

/// A built piece of geometry, ready to be copied out.
struct Part {
    vertices: Vec<Vertex>,
    indices: Vec<u16>,
}

impl From<&MeshBuilder> for Part {
    fn from(b: &MeshBuilder) -> Self {
        Self {
            vertices: b.vertices.clone(),
            indices: b.indices.clone(),
        }
    }
}

impl Part {
    /// The mirror image across x = 0, wound the other way round so it
    /// still faces out.
    fn mirrored(&self) -> Part {
        let vertices = self
            .vertices
            .iter()
            .map(|v| {
                let mut v = *v;
                v.position.x = -v.position.x;
                v.normal.x = -v.normal.x;
                v
            })
            .collect();
        let indices = self
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|t| [t[0], t[2], t[1]])
            .collect();
        Part { vertices, indices }
    }
}

/// Everything about a car that is the same from one frame to the next.
struct Templates {
    /// The name the game shows.
    title: String,
    /// The player's paint, where the model picks it.
    livery: Option<Vec3>,
    /// Painted panels, in white.
    paint: Part,
    /// Everything else on the body, in its own colours.
    fixed: Part,
    /// One wheel, outer face towards +X.
    wheel: Part,
    wheel_far: Part,
    /// The suspension's rigid pieces, copied into each frame's mesh.
    suspension: suspension::Parts,
    /// Where the boost flame comes out (the right-hand tip; mirrored for
    /// the left), and which way it points.
    exhaust: Option<(Vec3, Vec3)>,
}

impl Templates {
    fn build(model: &Model) -> Self {
        let exhaust = model.anchor("exhaust_tip").zip(model.anchor("exhaust_aim"));
        Self {
            title: model.title.clone(),
            livery: model.livery,
            paint: model.part(Slot::Paint).into(),
            fixed: model.part(Slot::Body).into(),
            wheel: model.part(Slot::Wheel).into(),
            wheel_far: model.part(Slot::WheelFar).into(),
            suspension: suspension::Parts::build(model),
            exhaust,
        }
    }
}

/// Every car's templates, in [`Car::ALL`] order, read on first use.
fn templates(car: Car) -> &'static Templates {
    static TEMPLATES: OnceLock<Vec<Templates>> = OnceLock::new();
    &TEMPLATES.get_or_init(|| {
        Car::ALL
            .iter()
            .map(|car| Templates::build(&car.load()))
            .collect()
    })[car.index()]
}

/// The name of `car`, as its model gives it.
pub fn car_title(car: Car) -> &'static str {
    &templates(car).title
}

/// The rigid templates on the GPU, for every car. Created and dropped on
/// the main thread, like every [`GpuMesh`].
pub struct BuggyModels {
    /// Body, wheel and distant wheel, per car.
    cars: Vec<[GpuMesh; 3]>,
}

impl BuggyModels {
    /// Uploads the templates; `None` if the GPU path is unavailable.
    pub fn upload() -> Option<Self> {
        let up = |part: &Part| {
            let mesh = Mesh {
                vertices: part.vertices.clone(),
                indices: part.indices.clone(),
                texture: None,
            };
            GpuMesh::upload(&mesh, None)
        };
        let cars = Car::ALL
            .iter()
            .map(|&car| {
                let t = templates(car);
                Some([up(&t.fixed)?, up(&t.wheel)?, up(&t.wheel_far)?])
            })
            .collect::<Option<_>>()?;
        Some(Self { cars })
    }
}

/// Which rigid template a [`Buggy`] places, as an index into its car's
/// three in [`BuggyModels`].
#[derive(Clone, Copy)]
enum Rigid {
    Body = 0,
    Wheel = 1,
    WheelFar = 2,
}

/// One car, ready to draw this frame: the mesh built on the CPU, plus the
/// rigid templates to draw from the GPU and where.
pub struct Buggy {
    pub mesh: Mesh,
    car: Car,
    placed: Vec<(Rigid, Mat4)>,
}

impl Buggy {
    /// The rigid parts as GPU meshes and model matrices.
    pub fn placed<'a>(
        &'a self,
        models: &'a BuggyModels,
    ) -> impl Iterator<Item = (&'a GpuMesh, Mat4)> + 'a {
        let meshes = &models.cars[self.car.index()];
        self.placed
            .iter()
            .map(move |&(part, at)| (&meshes[part as usize], at))
    }
}

/// Copies `part` into `out` through the transform (`pos`, `rot`), tinting it
/// by `tint` if given.
fn place(out: &mut MeshBuilder, part: &Part, pos: Vec3, rot: Quat, tint: Option<Vec3>) {
    let first = out.vertices.len() as u16;
    let m = Mat3::from_quat(rot);
    out.vertices.extend(part.vertices.iter().map(|v| {
        let mut v = *v;
        v.position = pos + m * v.position;
        v.normal = (m * v.normal.truncate()).extend(v.normal.w);
        if let Some(t) = tint {
            for (channel, scale) in v.color.iter_mut().zip([t.x, t.y, t.z]) {
                *channel = (*channel as f32 * scale).min(255.0) as u8;
            }
        }
        v
    }));
    out.indices
        .extend(part.indices.iter().map(|&index| index + first));
}

/// Moves every vertex from `first` on out of body space through (`pos`,
/// `rot`), in place.
fn transform_from(out: &mut MeshBuilder, first: usize, pos: Vec3, rot: Quat) {
    let m = Mat3::from_quat(rot);
    for v in &mut out.vertices[first..] {
        v.position = pos + m * v.position;
        v.normal = (m * v.normal.truncate()).extend(v.normal.w);
    }
}

/// A generous estimate of the suspension's share of a frame's vertices, so
/// the output is allocated once.
const SUSPENSION_VERTICES: usize = 4_000;

/// The whole of `car` as one mesh, in its current pose, in the default body
/// colour, detailed for being seen from `eye`.
#[cfg(test)]
pub fn buggy_mesh(vehicle: &Vehicle, car: Car, eye: Vec3) -> Mesh {
    buggy(vehicle, car, None, eye, false).mesh
}

/// Builds `car` in the vehicle's current pose, detailed for being seen from
/// `eye`, painted `body_colour` (or the player's colour) so a fleet of CPU
/// drivers can be told apart at a glance. With `retained`, the rigid parts
/// are left to [`Buggy::placed`]; without, everything is in the mesh.
pub fn buggy(
    vehicle: &Vehicle,
    car: Car,
    body_colour: Option<Vec3>,
    eye: Vec3,
    retained: bool,
) -> Buggy {
    let t = templates(car);
    let body_colour = body_colour.or(t.livery).unwrap_or(BODY_COLOUR);
    let mut placed = Vec::new();
    let (pos, rot) = (vehicle.pos, vehicle.rot);
    let near = vehicle.pos.distance(eye) < FAR_DETAIL;
    let wheel = if near { &t.wheel } else { &t.wheel_far };
    let mut out = MeshBuilder::new();
    let (vertices, indices) = if retained {
        (t.paint.vertices.len(), t.paint.indices.len())
    } else {
        (
            t.paint.vertices.len() + t.fixed.vertices.len() + 4 * wheel.vertices.len(),
            t.paint.indices.len() + t.fixed.indices.len() + 4 * wheel.indices.len(),
        )
    };
    out.vertices.reserve(vertices + SUSPENSION_VERTICES);
    out.indices.reserve(indices + SUSPENSION_VERTICES * 2);

    place(&mut out, &t.paint, pos, rot, Some(body_colour));
    if retained {
        placed.push((Rigid::Body, Mat4::from_rotation_translation(rot, pos)));
    } else {
        place(&mut out, &t.fixed, pos, rot, None);
    }

    let first = out.vertices.len();
    suspension::suspension(&mut out, vehicle, &t.suspension, near);
    transform_from(&mut out, first, pos, rot);

    // Wheels, each carrying its own steer angle, suspension travel and spin.
    // The template's outer face is +X; the left-hand wheels are the same
    // wheel turned round.
    for w in &vehicle.wheels {
        let steer = if w.spec.steered {
            vehicle.steer_rotation()
        } else {
            Quat::IDENTITY
        };
        let flip = if w.spec.mount.x < 0.0 {
            Quat::from_rotation_y(std::f32::consts::PI)
        } else {
            Quat::IDENTITY
        };
        let spin = Quat::from_rotation_x(-w.spin);
        let (hub, turn) = (w.centre(pos, rot), rot * steer * spin * flip);
        if retained {
            let kind = if near { Rigid::Wheel } else { Rigid::WheelFar };
            placed.push((kind, Mat4::from_rotation_translation(turn, hub)));
        } else {
            place(&mut out, wheel, hub, turn, None);
        }
    }

    if let (true, Some(exhaust)) = (vehicle.boosting, t.exhaust) {
        add_exhaust_flame(&mut out, vehicle, exhaust);
    }

    Buggy {
        mesh: out.finish(),
        car,
        placed,
    }
}

/// Jets of flame out of both exhaust tips while the boost is lit.
fn add_exhaust_flame(builder: &mut MeshBuilder, vehicle: &Vehicle, (tip, aim): (Vec3, Vec3)) {
    const CORE: Vec3 = Vec3::new(1.0, 0.92, 0.60);
    const FLAME: Vec3 = Vec3::new(1.0, 0.42, 0.08);

    // Flicker from the wheel spin, which is already a fast-moving value; no need
    // to thread a clock in just for this.
    let flicker = 0.7 + 0.3 * (vehicle.wheels[2].spin * 7.0).sin();
    let aim = Quat::from_rotation_arc(Vec3::Z, aim.normalize_or(Vec3::Z));

    builder.glowing(|builder| {
        for sx in [-1.0, 1.0] {
            let tip = tip * Vec3::new(sx, 1.0, 1.0);
            for (index, length) in [(0usize, 0.5), (1, 0.95)] {
                let taper = 1.0 - index as f32 * 0.4;
                let half = length * flicker * 0.5;
                builder.box_at(
                    vehicle.pos + vehicle.rot * tip,
                    vehicle.rot * aim,
                    Vec3::new(0.0, 0.0, half),
                    Vec3::new(0.06 * taper, 0.06 * taper, half),
                    if index == 0 { CORE } else { FLAME },
                    if index == 0 { 0.95 } else { 0.55 },
                );
            }
        }
    });
}
