//! One mesh uploaded to the GPU, and whether it can be drawn opaque.

use macroquad::models::Mesh;
use macroquad::prelude::*;
use macroquad::window::miniquad::*;

use super::{MorphVertex, ZERO_MORPHS};

/// One mesh living on the GPU. Dropping it frees its buffers, so it must
/// only ever be created and dropped on the main thread.
pub struct GpuMesh {
    pub(super) vertices: BufferId,
    /// What its vertices morph into, for a mesh that has any that do: the
    /// rest share [`super::Retained`]'s buffer of zeroes.
    pub(super) morph: Option<BufferId>,
    pub(super) indices: BufferId,
    pub(super) count: i32,
    /// Whether every pixel of it is opaque - see [`solid`].
    pub(super) solid: bool,
}

/// Whether `mesh` is opaque all over. The world shader gives a lit surface
/// an alpha of one whatever its colour's alpha (a material code) holds, and
/// an emissive one its colour's alpha: so a mesh is see-through only where a
/// triangle has an emissive corner and a corner whose alpha is not full.
pub(super) fn solid(mesh: &Mesh) -> bool {
    mesh.indices.as_chunks::<3>().0.iter().all(|triangle| {
        let corners = || triangle.iter().map(|&i| &mesh.vertices[i as usize]);
        !corners().any(|v| v.normal.w > 0.0) || corners().all(|v| v.color[3] == 255)
    })
}

impl GpuMesh {
    /// How many thousand triangles `meshes` hold together, for the profiler.
    pub fn thousand_triangles<'a>(meshes: impl Iterator<Item = &'a &'a GpuMesh>) -> f64 {
        meshes.map(|m| m.count as f64 / 3.0).sum::<f64>() / 1000.0
    }

    /// Uploads `mesh`, with what each vertex morphs into if anything
    /// (nothing where `morph` is `None` or shorter than the vertex list).
    /// `None` for an empty mesh, which there is nothing to draw of.
    ///
    /// Cheap enough to do every frame for a mesh that changes every frame
    /// (the cars' suspension, the gates): two buffers of exactly the mesh's
    /// size, dropped with it. Drawing such a mesh through macroquad instead
    /// costs far more than its size - see `main.rs` on the batch capacity.
    pub fn upload(mesh: &Mesh, morph: Option<&[MorphVertex]>) -> Option<Self> {
        if mesh.indices.is_empty() || mesh.vertices.is_empty() {
            return None;
        }
        debug_assert!(mesh.vertices.len() <= ZERO_MORPHS);
        let ctx = unsafe { get_internal_gl() }.quad_context;
        let morph = morph.filter(|m| !m.is_empty()).map(|morph| {
            let mut targets = vec![MorphVertex::default(); mesh.vertices.len()];
            let n = morph.len().min(targets.len());
            targets[..n].copy_from_slice(&morph[..n]);
            ctx.new_buffer(
                BufferType::VertexBuffer,
                BufferUsage::Immutable,
                BufferSource::slice(&targets),
            )
        });
        let vertices = ctx.new_buffer(
            BufferType::VertexBuffer,
            BufferUsage::Immutable,
            BufferSource::slice(&mesh.vertices),
        );
        let indices = ctx.new_buffer(
            BufferType::IndexBuffer,
            BufferUsage::Immutable,
            BufferSource::slice(&mesh.indices),
        );
        Some(Self {
            vertices,
            morph,
            indices,
            count: mesh.indices.len() as i32,
            solid: solid(mesh),
        })
    }
}

impl GpuMesh {
    /// Uploads `meshes` joined into as few meshes as their 16-bit indices
    /// allow - one, unless they hold more than 65 536 vertices together.
    pub fn upload_joined<'a>(meshes: impl Iterator<Item = &'a Mesh>) -> Vec<Self> {
        let mut joined = Vec::new();
        let mut all = Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            texture: None,
        };
        for mesh in meshes {
            if all.vertices.len() + mesh.vertices.len() > ZERO_MORPHS {
                joined.extend(Self::upload(&all, None));
                all.vertices.clear();
                all.indices.clear();
            }
            let first = all.vertices.len() as u16;
            all.vertices.extend_from_slice(&mesh.vertices);
            all.indices.extend(mesh.indices.iter().map(|i| i + first));
        }
        joined.extend(Self::upload(&all, None));
        joined
    }
}

impl Drop for GpuMesh {
    fn drop(&mut self) {
        let ctx = unsafe { get_internal_gl() }.quad_context;
        ctx.delete_buffer(self.vertices);
        if let Some(morph) = self.morph {
            ctx.delete_buffer(morph);
        }
        ctx.delete_buffer(self.indices);
    }
}
