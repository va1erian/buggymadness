//! Drawing the props: standing ones baked per square, moving ones placed.
//!
//! The standing props of a square share its meshes; each moving prop is
//! drawn from its own mesh, placed by its transform.

use macroquad::models::Mesh;
use macroquad::prelude::*;

use super::Props;
use crate::gpu::GpuMesh;
use crate::mesh::MeshBuilder;

/// Distance beyond which a square of standing props is not drawn, past its
/// own radius, in metres.
const DRAW_DISTANCE: f32 = 900.0;
/// Most vertices one of a square's meshes may hold, before the next is
/// started: their indices are `u16`.
const MAX_VERTICES: usize = 60_000;

/// The standing props of one square, and their meshes.
#[derive(Default)]
pub(super) struct Cell {
    members: Vec<u32>,
    /// Needs rebuilding: a prop has left or joined it since.
    dirty: bool,
    meshes: Vec<Mesh>,
    gpu: Vec<GpuMesh>,
    centre: Vec3,
    radius: f32,
}

impl Cell {
    pub fn add(&mut self, index: u32) {
        self.members.push(index);
        self.dirty = true;
    }

    pub fn remove(&mut self, index: u32) {
        self.members.retain(|&i| i != index);
        self.dirty = true;
    }
}

impl Props {
    /// Rebuilds the meshes of the squares a prop has left or joined, and
    /// puts them and the moving props on the GPU if `retained`. Once a
    /// frame, before drawing.
    pub fn prepare(&mut self, retained: bool) {
        for cell in self.cells.values_mut().filter(|c| c.dirty) {
            cell.dirty = false;
            let mut builders = vec![MeshBuilder::new()];
            let mut lo = Vec3::splat(f32::MAX);
            let mut hi = Vec3::splat(f32::MIN);
            for &index in &cell.members {
                let def = &self.defs[index as usize];
                let pose = &self.poses[index as usize];
                let vertices = def.vertices(pose.knocked);
                if builders.last().map_or(0, |b| b.vertices.len()) + vertices.len() > MAX_VERTICES {
                    builders.push(MeshBuilder::new());
                }
                let builder = builders.last_mut().expect("one builder at least");
                let first = builder.vertices.len() as u16;
                builder.vertices.extend(vertices.iter().map(|v| {
                    let mut v = *v;
                    v.position = pose.pos + pose.rot * v.position;
                    v.normal = (pose.rot * v.normal.truncate()).extend(v.normal.w);
                    v
                }));
                builder
                    .indices
                    .extend(def.indices.iter().map(|&i| i + first));
                lo = lo.min(pose.pos - Vec3::splat(def.reach));
                hi = hi.max(pose.pos + Vec3::splat(def.reach));
            }
            cell.centre = (lo + hi) * 0.5;
            cell.radius = (hi - lo).length() * 0.5;
            cell.meshes = builders
                .into_iter()
                .filter(|b| !b.vertices.is_empty())
                .map(MeshBuilder::finish)
                .collect();
            cell.gpu = if retained {
                cell.meshes
                    .iter()
                    .filter_map(|m| GpuMesh::upload(m, None))
                    .collect()
            } else {
                Vec::new()
            };
        }
        if retained {
            for body in self.bodies.iter_mut().filter(|b| b.gpu.is_none()) {
                let def = &self.defs[body.prop];
                let mesh = Mesh {
                    vertices: def.vertices(true).to_vec(),
                    indices: def.indices.clone(),
                    texture: None,
                };
                body.gpu = GpuMesh::upload(&mesh, None);
            }
        }
    }

    fn cells_within(&self, eye: Vec3, distance: f32) -> impl Iterator<Item = &Cell> {
        self.cells
            .values()
            .filter(move |c| !c.meshes.is_empty() && c.centre.distance(eye) < distance + c.radius)
    }

    /// The GPU meshes of the standing props near enough to `eye` to draw.
    pub fn gpu_near(&self, eye: Vec3) -> Vec<&GpuMesh> {
        self.gpu_within(eye, DRAW_DISTANCE)
    }

    /// The GPU meshes of the standing props within `distance` of `eye`.
    pub fn gpu_within(&self, eye: Vec3, distance: f32) -> Vec<&GpuMesh> {
        self.cells_within(eye, distance)
            .flat_map(|c| &c.gpu)
            .collect()
    }

    /// The standing props near enough to `eye` to draw, as plain meshes.
    pub fn meshes_near(&self, eye: Vec3) -> impl Iterator<Item = &Mesh> {
        self.meshes_within(eye, DRAW_DISTANCE)
    }

    /// The standing props within `distance` of `eye`, as plain meshes.
    pub fn meshes_within(&self, eye: Vec3, distance: f32) -> impl Iterator<Item = &Mesh> {
        self.cells_within(eye, distance).flat_map(|c| &c.meshes)
    }

    /// The moving props, each its GPU mesh and where it is.
    pub fn placed(&self) -> Vec<(&GpuMesh, Mat4)> {
        self.bodies
            .iter()
            .filter_map(|b| Some((b.gpu.as_ref()?, b.transform())))
            .collect()
    }

    /// The moving props as one mesh, posed, for a machine without the
    /// retained pipeline.
    pub fn moving_mesh(&self) -> Option<Mesh> {
        if self.bodies.is_empty() {
            return None;
        }
        let mut builder = MeshBuilder::new();
        for body in &self.bodies {
            let def = &self.defs[body.prop];
            let first = builder.vertices.len() as u16;
            builder.vertices.extend(def.vertices(true).iter().map(|v| {
                let mut v = *v;
                v.position = body.pos + body.rot * v.position;
                v.normal = (body.rot * v.normal.truncate()).extend(v.normal.w);
                v
            }));
            builder
                .indices
                .extend(def.indices.iter().map(|&i| i + first));
        }
        Some(builder.finish())
    }
}
