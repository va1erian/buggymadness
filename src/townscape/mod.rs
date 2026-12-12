//! The towns along the circuit, as meshes: every building, and the
//! pavements, kerbs, lamps and crossings of each main street, the junk,
//! cars, signs and bales of the outskirts and their car parks' bays - and, batched
//! and drawn alongside them, the circuit's civil works ([`crate::civil`]).
//!
//! Built once per world from [`Terrain::towns`] - the buildings are already
//! placed and standing on their pads by then (see
//! [`crate::world::settlements`]) - on the world generation thread, alongside
//! the trackside furniture, so driving into a town never waits on anything.
//! Each town is cut into a few meshes small enough for one draw call apiece,
//! and only those within sight of the camera are drawn.

use macroquad::models::Mesh;
use macroquad::prelude::*;

use crate::gpu::GpuMesh;
use crate::lights::Light;
use crate::mesh::MeshBuilder;
use crate::props::{PropDef, PropSink};
use crate::terrain::Terrain;

mod building;
mod outskirts;
mod palette;
mod street;

/// Vertices one mesh is allowed before the next is started - under the
/// draw call buffer's capacity (`MAX_BATCH_VERTICES` in `main`) and the `u16`
/// index range.
const MESH_BUDGET: usize = 24_000;
/// Distance beyond which a mesh is not drawn, past its own radius, in metres.
const DRAW_DISTANCE: f32 = 1300.0;

/// One mesh and a sphere round it, for culling.
struct Section {
    centre: Vec3,
    radius: f32,
    mesh: Mesh,
    /// The mesh on the GPU, once [`Townscape::upload`] has put it there.
    gpu: Option<GpuMesh>,
}

/// Collects geometry into meshes of at most [`MESH_BUDGET`] vertices,
/// remembering what each covers.
pub(crate) struct Batcher {
    done: Vec<Section>,
    builder: MeshBuilder,
    points: Vec<Vec3>,
    /// The lamps among what has been added.
    lights: Vec<Light>,
    /// What a car can knock over: the street lamps, the cones.
    pub(crate) props: PropSink,
}

impl Batcher {
    pub(crate) fn new() -> Self {
        Self {
            done: Vec::new(),
            builder: MeshBuilder::new(),
            points: Vec::new(),
            lights: Vec::new(),
            props: PropSink::default(),
        }
    }

    /// Notes a lamp, whose head has been added to the geometry.
    pub(crate) fn light(&mut self, light: Light) {
        self.lights.push(light);
    }

    /// The builder to add one item around `at` to, starting a new mesh first
    /// if the current one is full.
    pub(crate) fn next(&mut self, at: Vec3) -> &mut MeshBuilder {
        if self.builder.vertices.len() > MESH_BUDGET {
            self.flush();
        }
        self.points.push(at);
        &mut self.builder
    }

    pub(crate) fn flush(&mut self) {
        if self.builder.vertices.is_empty() {
            return;
        }
        let builder = std::mem::replace(&mut self.builder, MeshBuilder::new());
        let points = std::mem::take(&mut self.points);
        let centre = points.iter().copied().sum::<Vec3>() / points.len().max(1) as f32;
        let radius = builder
            .vertices
            .iter()
            .map(|v| v.position.distance(centre))
            .fold(0.0f32, f32::max);
        self.done.push(Section {
            centre,
            radius,
            mesh: builder.finish(),
            gpu: None,
        });
    }

    /// The finished meshes' triangles, and how many meshes (draw calls).
    pub(crate) fn triangles(&self) -> (usize, usize) {
        let triangles = self.done.iter().map(|s| s.mesh.indices.len() / 3).sum();
        (triangles, self.done.len())
    }

    /// How many vertices it has collected, finished meshes and all.
    #[cfg(test)]
    pub(crate) fn vertex_count(&self) -> usize {
        self.done
            .iter()
            .map(|s| s.mesh.vertices.len())
            .sum::<usize>()
            + self.builder.vertices.len()
    }

    fn finish(mut self) -> (Vec<Section>, Vec<Light>, Vec<PropDef>) {
        self.flush();
        (self.done, self.lights, self.props.take())
    }
}

/// Every town's meshes.
pub struct Townscape {
    sections: Vec<Section>,
    /// Every tunnel lamp - the street lamps are props, which can fall.
    lights: Vec<Light>,
    uploaded: bool,
    /// The street lamps and cones, until [`Self::take_props`] hands them on.
    props: Vec<PropDef>,
}

impl Townscape {
    pub fn build(terrain: &Terrain) -> Self {
        let mut batch = Batcher::new();
        let models = outskirts::Models::load();
        let buildings = building::Models::load();
        for town in terrain.towns() {
            let palette = palette::Palette::for_town(terrain, town);
            for building in &town.buildings[..town.core] {
                let at = Vec3::new(building.centre.x, building.base, building.centre.y);
                building::build(batch.next(at), building, &palette, &buildings);
            }
            street::build(&mut batch, terrain, town);
            batch.flush();
            outskirts::build(&mut batch, terrain, town, (&models, &buildings), &palette);
            // A town's last part-filled mesh is its own, so one town's
            // meshes never stretch across the open country to the next.
            batch.flush();
        }
        // The circuit's tunnels, bridges and closed side roads are drawn the
        // same way: plain lit surfaces, no facade codes.
        crate::civil::build(&mut batch, terrain);
        let (sections, lights, props) = batch.finish();
        Self {
            sections,
            lights,
            uploaded: false,
            props,
        }
    }

    /// Every lamp that cannot be knocked over: the tunnels' and the caves'.
    pub fn lights(&self) -> &[Light] {
        &self.lights
    }

    /// The knockable furniture, for [`crate::props::Props`]; empty after.
    pub fn take_props(&mut self) -> Vec<PropDef> {
        std::mem::take(&mut self.props)
    }

    /// Puts every mesh on the GPU, once: they never change, so drawing them
    /// from there beats re-sending their vertices every pass.
    pub fn upload(&mut self) {
        if self.uploaded {
            return;
        }
        self.uploaded = true;
        for section in &mut self.sections {
            section.gpu = GpuMesh::upload(&section.mesh, None);
        }
    }

    /// The GPU copies of the meshes near enough to `eye` to be worth drawing.
    pub fn gpu_near(&self, eye: Vec3) -> Vec<&GpuMesh> {
        self.gpu_within(eye, DRAW_DISTANCE)
    }

    /// The GPU copies of the meshes reaching within `distance` of `eye`.
    pub fn gpu_within(&self, eye: Vec3, distance: f32) -> Vec<&GpuMesh> {
        self.sections
            .iter()
            .filter(move |s| s.centre.distance(eye) < distance + s.radius)
            .filter_map(|s| s.gpu.as_ref())
            .collect()
    }

    /// The meshes near enough to `eye` to be worth drawing.
    pub fn meshes_near(&self, eye: Vec3) -> impl Iterator<Item = &Mesh> {
        self.meshes_within(eye, DRAW_DISTANCE)
    }

    /// The meshes reaching within `distance` of `eye`.
    pub fn meshes_within(&self, eye: Vec3, distance: f32) -> impl Iterator<Item = &Mesh> {
        self.sections
            .iter()
            .filter(move |s| s.centre.distance(eye) < distance + s.radius)
            .map(|s| &s.mesh)
    }

    /// How many vertices every town's meshes hold together, for the stats.
    #[cfg(test)]
    pub fn vertex_count(&self) -> usize {
        self.sections.iter().map(|s| s.mesh.vertices.len()).sum()
    }
}

#[cfg(test)]
mod tests;
