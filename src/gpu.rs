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

/// What one vertex becomes at the outer edge of the near terrain ring - the
/// second vertex stream, read by `shaders::world_vertex_retained`. All zero
/// for a vertex that never changes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MorphVertex {
    /// `w` is the kind of vertex, one of the constants below. For ground:
    /// how far up the far ring's surface is (`x`), and the far ring's baked
    /// sky openness and sun visibility there (`y`, `z`). For scenery: where
    /// the vertex sits from its prop's foot (`xyz`).
    pub offset: [f32; 4],
    /// Ground: the far ring's normal. Scenery: in `x`, how far up the far
    /// ring's surface is at the prop's foot.
    pub normal: [f32; 3],
    /// Ground: the far ring's albedo.
    pub color: [u8; 4],
}

impl MorphVertex {
    /// Ground, taking the far ring's height, colour, normal and light.
    pub const GROUND: f32 = 1.0;
    /// Ground whose colour and texture coordinate are not paint and light
    /// (the race track's): only its height follows the far ring.
    pub const HEIGHT_ONLY: f32 = 2.0;
    /// Scenery: shrinks into its foot as it nears the end of its range.
    pub const PROP: f32 = 3.0;
    /// A tree the far ring carries on with a stand-in for (or the stand-in):
    /// scenery with a range of its own, far past the rest.
    pub const TREE: f32 = 4.0;
}

/// Most vertices a mesh can hold, its indices being `u16`.
const MAX_VERTICES: usize = 1 << 16;

thread_local! {
    /// The stream of zeroes shared by every mesh that does not morph.
    static NO_MORPH: std::cell::Cell<Option<BufferId>> = const { std::cell::Cell::new(None) };
}

fn no_morph(ctx: &mut dyn RenderingBackend) -> BufferId {
    NO_MORPH.with(|cell| {
        cell.get().unwrap_or_else(|| {
            let zeroes = vec![MorphVertex::default(); MAX_VERTICES];
            let buffer = ctx.new_buffer(
                BufferType::VertexBuffer,
                BufferUsage::Immutable,
                BufferSource::slice(&zeroes),
            );
            cell.set(Some(buffer));
            buffer
        })
    })
}

/// One mesh living on the GPU. Dropping it frees its buffers, so it must
/// only ever be created and dropped on the main thread.
pub struct GpuMesh {
    vertices: BufferId,
    /// Its own morph stream, or `None` to use the shared zeroes.
    morph: Option<BufferId>,
    indices: BufferId,
    count: i32,
}

impl GpuMesh {
    /// How many thousand triangles `meshes` hold together, for the profiler.
    pub fn thousand_triangles<'a>(meshes: impl Iterator<Item = &'a &'a GpuMesh>) -> f64 {
        meshes.map(|m| m.count as f64 / 3.0).sum::<f64>() / 1000.0
    }

    /// Uploads `mesh`, with what each vertex morphs into if anything
    /// (nothing where `morph` is `None` or shorter than the vertex list).
    /// `None` for an empty mesh, which there is nothing to draw of.
    pub fn upload(mesh: &Mesh, morph: Option<&[MorphVertex]>) -> Option<Self> {
        if mesh.indices.is_empty() || mesh.vertices.is_empty() {
            return None;
        }
        let ctx = unsafe { get_internal_gl() }.quad_context;
        let vertices = ctx.new_buffer(
            BufferType::VertexBuffer,
            BufferUsage::Immutable,
            BufferSource::slice(&mesh.vertices),
        );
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
        })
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

/// Uniforms of the retained world pipeline, in block order. The vertex
/// stage's come first; see `shaders::world_vertex_retained`.
pub const WORLD_UNIFORMS: &[(&str, UniformType)] = &[
    ("Projection", UniformType::Mat4),
    ("Model", UniformType::Mat4),
    ("light_matrix", UniformType::Mat4),
    ("shadow_normal_offset", UniformType::Float1),
    ("morph_centre", UniformType::Float2),
    ("morph_band", UniformType::Float4),
    ("tree_fade", UniformType::Float2),
    ("track_start", UniformType::Float1),
    ("track_grid", UniformType::Float3),
    ("sun_direction", UniformType::Float3),
    ("sun_color", UniformType::Float3),
    ("sky_ambient", UniformType::Float3),
    ("ground_ambient", UniformType::Float3),
    ("camera_position", UniformType::Float3),
    ("fog_color", UniformType::Float4),
    ("fog_range", UniformType::Float2),
    ("shadow_texel", UniformType::Float2),
    ("specular_strength", UniformType::Float1),
    ("detail_strength", UniformType::Float1),
    ("clip_height", UniformType::Float1),
    ("far_cut", UniformType::Float4),
    ("facade", UniformType::Float1),
];

/// Where `Model` sits in both blocks, in floats: straight after `Projection`.
const MODEL: usize = 16;

const DEPTH_UNIFORMS: &[(&str, UniformType)] = &[
    ("Projection", UniformType::Mat4),
    ("Model", UniformType::Mat4),
];

/// Builds a uniform block float by float, in the order of the layout it is
/// for.
#[derive(Default)]
pub struct Block(Vec<f32>);

impl Block {
    pub fn mat4(mut self, m: Mat4) -> Self {
        self.0.extend_from_slice(&m.to_cols_array());
        self
    }
    pub fn f1(mut self, v: f32) -> Self {
        self.0.push(v);
        self
    }
    pub fn f2(mut self, v: Vec2) -> Self {
        self.0.extend_from_slice(&[v.x, v.y]);
        self
    }
    pub fn f3(mut self, v: Vec3) -> Self {
        self.0.extend_from_slice(&[v.x, v.y, v.z]);
        self
    }
    pub fn f4(mut self, v: Vec4) -> Self {
        self.0.extend_from_slice(&[v.x, v.y, v.z, v.w]);
        self
    }
}

/// Meshes drawn with one set of uniforms, each at its own model matrix if
/// it has one.
type Group<'a> = (Block, Vec<(&'a GpuMesh, Option<Mat4>)>);

/// The retained pipelines: the lit world, and the depth-only shadow pass.
pub struct Retained {
    world: Option<Program>,
    depth: Option<Program>,
    white: TextureId,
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
            ..Default::default()
        };
        let world = build(
            "world",
            &crate::shaders::world_vertex_retained(),
            &crate::shaders::world_fragment(),
            WORLD_UNIFORMS,
            &["Texture", "shadow_map", "ground_tex", "rock_tex"],
            params,
        );
        let depth = build(
            "depth",
            crate::shaders::DEPTH_VERTEX,
            &crate::shaders::depth_fragment(),
            DEPTH_UNIFORMS,
            &["Texture"],
            params,
        );
        let ctx = unsafe { get_internal_gl() }.quad_context;
        let white = ctx.new_texture_from_rgba8(1, 1, &[255, 255, 255, 255]);
        Self {
            world,
            depth,
            white,
        }
    }

    pub fn available(&self) -> bool {
        self.world.is_some() && self.depth.is_some()
    }

    /// Draws several groups of meshes lit, in one render pass,
    /// each group with its own uniforms - the far ring with its cut-out
    /// under the near ring, then the near ring without one.
    pub fn draw_world_groups(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        groups: Vec<(Block, Vec<&GpuMesh>)>,
        textures: [TextureId; 3],
    ) {
        let Some(program) = &self.world else { return };
        let images = vec![self.white, textures[0], textures[1], textures[2]];
        let groups = groups
            .into_iter()
            .map(|(block, meshes)| (block, meshes.into_iter().map(|m| (m, None)).collect()))
            .collect();
        self.draw_groups(program, pass, images, groups);
    }

    /// [`Self::draw_world_groups`] for meshes that each carry their own model
    /// matrix - one rigid template drawn in many places, like the buggies'
    /// bodies and wheels.
    pub fn draw_world_placed<'a>(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        uniforms: Block,
        textures: [TextureId; 3],
        placed: impl Iterator<Item = (&'a GpuMesh, Mat4)>,
    ) {
        let Some(program) = &self.world else { return };
        let images = vec![self.white, textures[0], textures[1], textures[2]];
        self.draw(
            program,
            pass,
            uniforms,
            images,
            placed.map(|(m, at)| (m, Some(at))),
        );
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
        let no_morph = no_morph(ctx);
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
            debug_assert_eq!(uniforms.0.len(), program.uniform_floats);
            let mut uniforms_applied = false;
            for (mesh, model) in meshes {
                ctx.apply_bindings(&Bindings {
                    vertex_buffers: vec![mesh.vertices, mesh.morph.unwrap_or(no_morph)],
                    index_buffer: mesh.indices,
                    images: images.clone(),
                });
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
