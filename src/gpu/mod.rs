//! Retained geometry: meshes uploaded to the GPU once and drawn straight
//! through miniquad, bypassing macroquad's immediate-mode batcher.
//!
//! macroquad's `draw_mesh` copies every vertex into a streaming buffer and
//! uploads it again on every call, every frame, and ends a render pass after
//! each batch, so the multisampled scene target is resolved again each time.
//! For the terrain, which is hundreds of thousands of vertices that never
//! change once built, that copying dominated the frame. Here a chunk's
//! vertices go up once into an immutable buffer, and all of a pass's
//! retained meshes are drawn inside a single render pass.
//!
//! Each mesh has a second vertex stream next to macroquad's own `Vertex`
//! layout: a [`MorphVertex`] per vertex, saying what it turns into towards
//! the edge of the near terrain ring. Meshes that never morph share one
//! buffer of zeroes.

use macroquad::models::Mesh;
use macroquad::prelude::*;
use macroquad::window::miniquad::*;

mod block;
mod morph;
mod river;
#[cfg(test)]
mod tests;
mod water;
pub use block::{Block, WORLD_UNIFORMS};
use block::{DEPTH_UNIFORMS, MODEL, WORLD_SAMPLERS};
pub use morph::MorphVertex;
pub use river::RIVER_UNIFORMS;

/// One mesh living on the GPU. Dropping it frees its buffers, so it must
/// only ever be created and dropped on the main thread.
pub struct GpuMesh {
    vertices: BufferId,
    /// What its vertices morph into, for a mesh that has any that do: the
    /// rest share [`Retained`]'s buffer of zeroes.
    morph: Option<BufferId>,
    indices: BufferId,
    count: i32,
    /// Whether every pixel of it is opaque - see [`solid`].
    solid: bool,
}

/// Whether `mesh` is opaque all over. The world shader gives a lit surface
/// an alpha of one whatever its colour's alpha (a material code) holds, and
/// an emissive one its colour's alpha: so a mesh is see-through only where a
/// triangle has an emissive corner and a corner whose alpha is not full.
fn solid(mesh: &Mesh) -> bool {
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

/// Length of the shared buffer of vertices that do not morph: as many as a
/// mesh's 16-bit indices can reach.
const ZERO_MORPHS: usize = 1 << 16;

/// The vertex layout every retained pipeline shares: macroquad's own
/// `Vertex` in buffer 0, its [`MorphVertex`] in buffer 1.
fn layout() -> ([BufferLayout; 2], [VertexAttribute; 7]) {
    (
        [BufferLayout::default(), BufferLayout::default()],
        [
            VertexAttribute::with_buffer("position", VertexFormat::Float3, 0),
            VertexAttribute::with_buffer("texcoord", VertexFormat::Float2, 0),
            VertexAttribute::with_buffer("color0", VertexFormat::Byte4, 0),
            VertexAttribute::with_buffer("normal", VertexFormat::Float4, 0),
            VertexAttribute::with_buffer("morph", VertexFormat::Float4, 1),
            VertexAttribute::with_buffer("morph_normal", VertexFormat::Float3, 1),
            VertexAttribute::with_buffer("morph_color", VertexFormat::Byte4, 1),
        ],
    )
}

/// One compiled retained pipeline and what it expects to be fed.
struct Program {
    pipeline: Pipeline,
    /// Number of floats the uniform block takes, for a sanity check.
    uniform_floats: usize,
    images: usize,
}

fn uniform_floats(uniforms: &[(&str, UniformType)]) -> usize {
    uniforms.iter().map(|(_, t)| t.size() / 4).sum()
}

fn build(
    name: &str,
    vertex: &str,
    fragment: &str,
    uniforms: &[(&str, UniformType)],
    images: &[&str],
    params: PipelineParams,
) -> Option<Program> {
    let ctx = unsafe { get_internal_gl() }.quad_context;
    if !matches!(ctx.info().backend, Backend::OpenGl) {
        return None;
    }
    let meta = ShaderMeta {
        uniforms: UniformBlockLayout {
            uniforms: uniforms
                .iter()
                .map(|(n, t)| UniformDesc::new(n, *t))
                .collect(),
        },
        images: images.iter().map(|s| s.to_string()).collect(),
    };
    let (vertex, fragment) = crate::shaders::to_display(name, vertex, fragment);
    let (vertex, fragment) = (vertex.as_str(), fragment.as_str());
    let shader = match ctx.new_shader(ShaderSource::Glsl { vertex, fragment }, meta) {
        Ok(shader) => shader,
        Err(error) => {
            macroquad::miniquad::error!("retained shader '{}' failed to compile: {}", name, error);
            return None;
        }
    };
    let (buffers, attributes) = layout();
    let pipeline = ctx.new_pipeline(&buffers, &attributes, shader, params);
    Some(Program {
        pipeline,
        uniform_floats: uniform_floats(uniforms),
        images: images.len(),
    })
}

/// Meshes drawn with one set of uniforms, each at its own model matrix if
/// it has one.
type Group<'a> = (Block, Vec<(&'a GpuMesh, Option<Mat4>)>);

/// The retained pipelines: the lit world, the depth-only shadow pass and
/// the water surface.
pub struct Retained {
    world: Option<Program>,
    /// The world without blending or `discard`, for opaque geometry in the
    /// main pass - see `shaders::world_fragment_solid`.
    world_solid: Option<Program>,
    /// The world for what is drawn after the ground it must not win a tie
    /// with: the far ring, behind the near one - see
    /// [`Retained::draw_world_behind`].
    world_behind: Option<Program>,
    depth: Option<Program>,
    water: Option<Program>,
    river: Option<Program>,
    white: TextureId,
    /// The morph stream of every mesh that has none of its own.
    zero_morph: BufferId,
}

impl Retained {
    pub fn new() -> Self {
        let params = PipelineParams {
            depth_test: Comparison::LessOrEqual,
            depth_write: true,
            color_blend: Some(BlendState::new(
                Equation::Add,
                BlendFactor::Value(BlendValue::SourceAlpha),
                BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
            )),
            // The target's alpha stays whole - see `gfx::materials::pipeline`.
            alpha_blend: Some(crate::gfx::keep_alpha()),
            ..Default::default()
        };
        let world = build(
            "world",
            &crate::shaders::world_vertex_retained(),
            &crate::shaders::world_fragment(),
            WORLD_UNIFORMS,
            WORLD_SAMPLERS,
            params,
        );
        let world_solid = build(
            "world solid",
            &crate::shaders::world_vertex_retained(),
            &crate::shaders::world_fragment_solid(),
            WORLD_UNIFORMS,
            WORLD_SAMPLERS,
            PipelineParams {
                color_blend: None,
                alpha_blend: None,
                ..params
            },
        );
        let world_behind = build(
            "world behind",
            &crate::shaders::world_vertex_retained(),
            &crate::shaders::world_fragment(),
            WORLD_UNIFORMS,
            WORLD_SAMPLERS,
            PipelineParams {
                depth_test: Comparison::Less,
                ..params
            },
        );
        let depth = build(
            "depth",
            crate::shaders::DEPTH_VERTEX,
            &crate::shaders::depth_fragment(),
            DEPTH_UNIFORMS,
            &["Texture"],
            params,
        );
        let water = water::build(params);
        let river = river::build(params);
        let ctx = unsafe { get_internal_gl() }.quad_context;
        let white = ctx.new_texture_from_rgba8(1, 1, &[255, 255, 255, 255]);
        let zero_morph = ctx.new_buffer(
            BufferType::VertexBuffer,
            BufferUsage::Immutable,
            BufferSource::slice(&vec![MorphVertex::default(); ZERO_MORPHS]),
        );
        Self {
            world,
            world_solid,
            world_behind,
            depth,
            water,
            river,
            white,
            zero_morph,
        }
    }

    pub fn available(&self) -> bool {
        self.world.is_some() && self.depth.is_some()
    }

    /// Draws several groups of meshes lit, in one render pass,
    /// each group with its own uniforms - the far ring with its cut-out
    /// under the near ring, then the near ring without one.
    ///
    /// `whole` says nothing drawn here is clipped or cut away, so the opaque
    /// meshes can go through the pipeline that neither blends nor discards.
    pub fn draw_world_groups(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        groups: Vec<(Block, Vec<&GpuMesh>)>,
        textures: [TextureId; 4],
        whole: bool,
    ) {
        let groups = groups
            .into_iter()
            .map(|(block, meshes)| (block, meshes.into_iter().map(|m| (m, None)).collect()))
            .collect();
        self.draw_world(pass, groups, textures, whole);
    }

    /// [`Self::draw_world_groups`] for ground drawn after ground it used to
    /// be drawn before: it passes the depth test only where it is strictly
    /// nearer, so a tie still goes to what was drawn first - as it did when
    /// that was drawn second, over this. It can discard, which what goes
    /// through the solid pipeline cannot: the far ring, and the near ring's
    /// outermost tiles, each cut to fit the other.
    pub fn draw_world_behind(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        groups: Vec<(Block, Vec<&GpuMesh>)>,
        textures: [TextureId; 4],
    ) {
        let Some(program) = self.world_behind.as_ref().or(self.world.as_ref()) else {
            return;
        };
        let images = [self.white].into_iter().chain(textures).collect();
        let groups = groups
            .into_iter()
            .map(|(block, meshes)| (block, meshes.into_iter().map(|m| (m, None)).collect()))
            .collect();
        self.draw_groups(program, pass, images, groups);
    }

    /// Draws `groups` lit: the opaque meshes first, through the solid
    /// pipeline if nothing here is clipped (`whole`), then the rest blended.
    fn draw_world(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        groups: Vec<Group>,
        textures: [TextureId; 4],
        whole: bool,
    ) {
        let Some(program) = &self.world else { return };
        let images = [self.white].into_iter().chain(textures).collect();
        let Some(solid) = self.world_solid.as_ref().filter(|_| whole) else {
            self.draw_groups(program, pass, images, groups);
            return;
        };
        let (mut opaque, mut blended) = (Vec::new(), Vec::new());
        for (block, meshes) in groups {
            let (hard, soft): (Vec<_>, Vec<_>) = meshes.into_iter().partition(|(m, _)| m.solid);
            if !soft.is_empty() {
                blended.push((Block(block.0.clone()), soft));
            }
            opaque.push((block, hard));
        }
        self.draw_groups(solid, pass, images.clone(), opaque);
        if !blended.is_empty() {
            self.draw_groups(program, pass, images, blended);
        }
    }

    /// [`Self::draw_world_groups`] for meshes that each carry their own model
    /// matrix - one rigid template drawn in many places, like the buggies'
    /// bodies and wheels.
    pub fn draw_world_placed<'a>(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        uniforms: Block,
        textures: [TextureId; 4],
        placed: impl Iterator<Item = (&'a GpuMesh, Mat4)>,
        whole: bool,
    ) {
        let placed = placed.map(|(m, at)| (m, Some(at))).collect();
        self.draw_world(pass, vec![(uniforms, placed)], textures, whole);
    }

    /// Draws `meshes` depth-only into `pass` with `projection`.
    pub fn draw_depth<'a>(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        projection: Mat4,
        meshes: impl Iterator<Item = &'a GpuMesh>,
    ) {
        let Some(program) = &self.depth else { return };
        let uniforms = Block::default().mat4(projection).mat4(Mat4::IDENTITY);
        self.draw(
            program,
            pass,
            uniforms,
            vec![self.white],
            meshes.map(|m| (m, None)),
        );
    }

    /// [`Self::draw_depth`] for meshes that each carry their own model matrix.
    pub fn draw_depth_placed<'a>(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        projection: Mat4,
        placed: impl Iterator<Item = (&'a GpuMesh, Mat4)>,
    ) {
        let Some(program) = &self.depth else { return };
        let uniforms = Block::default().mat4(projection).mat4(Mat4::IDENTITY);
        let placed = placed.map(|(m, at)| (m, Some(at)));
        self.draw(program, pass, uniforms, vec![self.white], placed);
    }

    fn draw<'a>(
        &self,
        program: &Program,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        uniforms: Block,
        images: Vec<TextureId>,
        meshes: impl Iterator<Item = (&'a GpuMesh, Option<Mat4>)>,
    ) {
        self.draw_groups(program, pass, images, vec![(uniforms, meshes.collect())]);
    }

    fn draw_groups(
        &self,
        program: &Program,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        images: Vec<TextureId>,
        groups: Vec<Group>,
    ) {
        debug_assert_eq!(images.len(), program.images);
        let mut gl = unsafe { get_internal_gl() };
        // Whatever macroquad has batched so far is drawn first, so the
        // order of the frame is kept: the sky before the ground, say.
        gl.flush();
        let ctx = gl.quad_context;
        let (width, height) = match pass {
            Some(pass) => ctx.texture_size(ctx.render_pass_texture(pass)),
            None => {
                let (w, h) = window::screen_size();
                (w as u32, h as u32)
            }
        };
        ctx.begin_pass(pass, PassAction::Nothing);
        ctx.apply_pipeline(&program.pipeline);
        ctx.apply_viewport(0, 0, width as i32, height as i32);
        ctx.apply_scissor_rect(0, 0, width as i32, height as i32);
        for (mut uniforms, meshes) in groups {
            // A block a float out shifts every uniform after it: the ground
            // goes black or is cut away, with nothing to say why. One
            // comparison a group, so it is checked in release builds too.
            assert_eq!(
                uniforms.0.len(),
                program.uniform_floats,
                "uniform block does not match its layout"
            );
            let mut uniforms_applied = false;
            for (mesh, model) in meshes {
                ctx.apply_bindings_from_slice(
                    &[mesh.vertices, mesh.morph.unwrap_or(self.zero_morph)],
                    mesh.indices,
                    &images,
                );
                if let Some(model) = model {
                    uniforms.0[MODEL..MODEL + 16].copy_from_slice(&model.to_cols_array());
                    uniforms_applied = false;
                }
                if !uniforms_applied {
                    ctx.apply_uniforms_from_bytes(
                        uniforms.0.as_ptr() as *const u8,
                        uniforms.0.len() * 4,
                    );
                    uniforms_applied = true;
                }
                ctx.draw(0, mesh.count, 1);
            }
        }
        ctx.end_render_pass();
    }
}
