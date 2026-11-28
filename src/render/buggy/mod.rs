//! The buggy: a single-seat, rear-engined sand rail on long-travel
//! suspension, modelled part by part.
//!
//! Most of it never changes shape - frame, fittings, driver, engine, a
//! wheel - so those are built once, in body space, into templates
//! ([`Templates`]), uploaded to the GPU once ([`BuggyModels`]) and drawn
//! every frame at a model matrix per car and per wheel. That is most of the
//! twenty thousand vertices; rebuilding or even re-uploading them per car
//! per pass cost more than a millisecond a frame with the fleet on screen.
//!
//! What is left is built on the CPU each frame: the suspension, since its
//! arms, springs and tie rods follow every wheel's travel and steer, and the
//! painted panels, built in white and tinted per car so the CPU fleet can
//! share every template. Where retained drawing is unavailable the rigid
//! parts are copied into that same mesh instead.

use std::sync::OnceLock;

use macroquad::math::{Mat3, Mat4, Quat, Vec3};
use macroquad::models::{Mesh, Vertex};

use crate::gpu::GpuMesh;
use crate::mesh::MeshBuilder;
use crate::vehicle::Vehicle;

mod body;
mod driver;
mod engine;
mod frame;
mod shapes;
mod suspension;
mod wheel;

#[cfg(test)]
mod tests;

/// Colours, as albedo. Lighting and gloss do the rest.
mod palette {
    use macroquad::math::Vec3;
    const fn c(r: f32, g: f32, b: f32) -> Vec3 {
        Vec3::new(r, g, b)
    }
    pub const RUBBER: Vec3 = c(0.055, 0.055, 0.06);
    /// Tread block tops, scuffed and dusty.
    pub const RUBBER_WORN: Vec3 = c(0.12, 0.112, 0.10);
    pub const RIM: Vec3 = c(0.10, 0.10, 0.11);
    /// The machined faces of the spokes and hub.
    pub const SPOKE: Vec3 = c(0.58, 0.58, 0.60);
    pub const ALLOY: Vec3 = c(0.66, 0.67, 0.70);
    pub const CHROME: Vec3 = c(0.86, 0.87, 0.89);
    pub const STEEL: Vec3 = c(0.46, 0.46, 0.48);
    pub const CASTING: Vec3 = c(0.46, 0.46, 0.45);
    /// Inside the wheel, where no light reaches.
    pub const SHADOW: Vec3 = c(0.02, 0.02, 0.02);
    pub const CAGE: Vec3 = c(0.27, 0.28, 0.30);
    pub const ARMS: Vec3 = c(0.32, 0.33, 0.35);
    pub const TRIM: Vec3 = c(0.06, 0.06, 0.07);
    pub const ENGINE: Vec3 = c(0.10, 0.10, 0.11);
    pub const HEADER: Vec3 = c(0.44, 0.39, 0.33);
    pub const FILTER: Vec3 = c(0.72, 0.10, 0.07);
    pub const CORE: Vec3 = c(0.07, 0.07, 0.07);
    pub const SPRING: Vec3 = c(0.92, 0.72, 0.10);
    pub const CALIPER: Vec3 = c(0.86, 0.62, 0.12);
    pub const LENS: Vec3 = c(1.0, 0.97, 0.88);
    pub const TAIL_LENS: Vec3 = c(0.85, 0.06, 0.04);
    pub const LIVERY: Vec3 = c(0.93, 0.93, 0.90);
    pub const SEAT: Vec3 = c(0.08, 0.08, 0.09);
    pub const SUIT: Vec3 = c(0.10, 0.14, 0.26);
    pub const GLOVE: Vec3 = c(0.05, 0.05, 0.05);
    pub const HARNESS: Vec3 = c(0.70, 0.10, 0.08);
    pub const HELMET: Vec3 = c(0.92, 0.92, 0.90);
    pub const VISOR: Vec3 = c(0.04, 0.05, 0.07);
}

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

impl From<MeshBuilder> for Part {
    fn from(b: MeshBuilder) -> Self {
        Self {
            vertices: b.vertices,
            indices: b.indices,
        }
    }
}

/// Everything about the buggy that is the same from one frame to the next.
struct Templates {
    /// Painted panels, in white.
    paint: Part,
    /// Everything else on the body, in its own colours.
    fixed: Part,
    /// One wheel, outer face towards +X.
    wheel: Part,
    wheel_far: Part,
    /// The suspension's rigid pieces, copied into each frame's mesh.
    suspension: suspension::Parts,
}

fn templates() -> &'static Templates {
    static TEMPLATES: OnceLock<Templates> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        let mut paint = MeshBuilder::new();
        let mut fixed = MeshBuilder::new();
        body::panels(&mut paint);
        body::fittings(&mut fixed, &mut paint);
        frame::frame(&mut fixed);
        driver::cockpit(&mut fixed, &mut paint);
        engine::engine(&mut fixed);
        let mut wheel = MeshBuilder::new();
        wheel::wheel(&mut wheel);
        let mut wheel_far = MeshBuilder::new();
        wheel::wheel_far(&mut wheel_far);
        Templates {
            paint: paint.into(),
            fixed: fixed.into(),
            wheel: wheel.into(),
            wheel_far: wheel_far.into(),
            suspension: suspension::Parts::build(),
        }
    })
}

/// The rigid templates on the GPU. Created and dropped on the main thread,
/// like every [`GpuMesh`].
pub struct BuggyModels {
    body: GpuMesh,
    wheel: GpuMesh,
    wheel_far: GpuMesh,
}

impl BuggyModels {
    /// Uploads the templates; `None` if the GPU path is unavailable.
    pub fn upload() -> Option<Self> {
        let t = templates();
        let up = |part: &Part| {
            let mesh = Mesh {
                vertices: part.vertices.clone(),
                indices: part.indices.clone(),
                texture: None,
            };
            GpuMesh::upload(&mesh, None)
        };
        Some(Self {
            body: up(&t.fixed)?,
            wheel: up(&t.wheel)?,
            wheel_far: up(&t.wheel_far)?,
        })
    }
}

/// Which rigid template a [`Buggy`] places.
#[derive(Clone, Copy)]
enum Rigid {
    Body,
    Wheel,
    WheelFar,
}

/// One car, ready to draw this frame: the mesh built on the CPU, plus the
/// rigid templates to draw from the GPU and where.
pub struct Buggy {
    pub mesh: Mesh,
    placed: Vec<(Rigid, Mat4)>,
}

impl Buggy {
    /// The rigid parts as GPU meshes and model matrices.
    pub fn placed<'a>(
        &'a self,
        models: &'a BuggyModels,
    ) -> impl Iterator<Item = (&'a GpuMesh, Mat4)> + 'a {
        self.placed.iter().map(move |&(part, at)| {
            let mesh = match part {
                Rigid::Body => &models.body,
                Rigid::Wheel => &models.wheel,
                Rigid::WheelFar => &models.wheel_far,
            };
            (mesh, at)
        })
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

/// The whole buggy model as one mesh, in its current pose, in the default
/// body colour, detailed for being seen from `eye`.
#[cfg(test)]
pub fn buggy_mesh(vehicle: &Vehicle, eye: Vec3) -> Mesh {
    buggy(vehicle, None, eye, false).mesh
}

/// Builds the buggy in its current pose, detailed for being seen from
/// `eye`, painted `body_colour` (or the player's colour) so a fleet of CPU
/// drivers can be told apart at a glance. With `retained`, the rigid parts
/// are left to [`Buggy::placed`]; without, everything is in the mesh.
pub fn buggy(vehicle: &Vehicle, body_colour: Option<Vec3>, eye: Vec3, retained: bool) -> Buggy {
    let t = templates();
    let body_colour = body_colour.unwrap_or(BODY_COLOUR);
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

    if vehicle.boosting {
        add_exhaust_flame(&mut out, vehicle);
    }

    Buggy {
        mesh: out.finish(),
        placed,
    }
}

/// Jets of flame out of both exhaust tips while the boost is lit.
fn add_exhaust_flame(builder: &mut MeshBuilder, vehicle: &Vehicle) {
    const CORE: Vec3 = Vec3::new(1.0, 0.92, 0.60);
    const FLAME: Vec3 = Vec3::new(1.0, 0.42, 0.08);

    // Flicker from the wheel spin, which is already a fast-moving value; no need
    // to thread a clock in just for this.
    let flicker = 0.7 + 0.3 * (vehicle.wheels[2].spin * 7.0).sin();
    let aim = Quat::from_rotation_arc(Vec3::Z, engine::EXHAUST_AIM.normalize());

    builder.glowing(|builder| {
        for sx in [-1.0, 1.0] {
            let tip = engine::EXHAUST_TIP * Vec3::new(sx, 1.0, 1.0);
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
