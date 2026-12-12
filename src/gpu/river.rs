//! The retained river pipeline: running water drawn from GPU-resident strips.

use super::*;

/// Uniforms of the retained river pipeline, in block order - the river
/// material's own (`gfx::rivers`), after the two matrices macroquad would
/// have supplied.
pub const RIVER_UNIFORMS: &[(&str, UniformType)] = &[
    ("Projection", UniformType::Mat4),
    ("Model", UniformType::Mat4),
    ("time", UniformType::Float1),
    ("sun_direction", UniformType::Float3),
    ("sun_color", UniformType::Float3),
    ("zenith_color", UniformType::Float3),
    ("fog_color", UniformType::Float4),
    ("fog_range", UniformType::Float2),
    ("camera_position", UniformType::Float3),
    ("shallow_color", UniformType::Float3),
    ("deep_color", UniformType::Float3),
    ("exposure", UniformType::Float1),
    ("light", UniformType::Float1),
];

pub(super) fn build(params: PipelineParams) -> Option<Program> {
    super::build(
        "river",
        &crate::shaders::river_vertex(),
        &crate::shaders::river_fragment(),
        RIVER_UNIFORMS,
        &["Texture"],
        params,
    )
}

impl Retained {
    /// Whether the rivers can be drawn retained.
    pub fn river_available(&self) -> bool {
        self.river.is_some()
    }

    /// Draws river strips in one render pass with one set of uniforms (see
    /// [`RIVER_UNIFORMS`]).
    pub fn draw_rivers<'a>(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        uniforms: Block,
        meshes: impl Iterator<Item = &'a GpuMesh>,
    ) {
        let Some(program) = &self.river else { return };
        self.draw(
            program,
            pass,
            uniforms,
            vec![self.white],
            meshes.map(|mesh| (mesh, None)),
        );
    }
}
