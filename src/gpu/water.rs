//! The retained water pipeline: the lake surface drawn from GPU-resident grids.

use super::*;

/// Uniforms of the retained water pipeline, in block order - the water
/// material's own (`gfx::materials`), after the two matrices macroquad
/// would have supplied.
pub const WATER_UNIFORMS: &[(&str, UniformType)] = &[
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
    ("reflection_amount", UniformType::Float1),
    ("reflection_reach", UniformType::Float1),
    ("exposure", UniformType::Float1),
    ("light", UniformType::Float1),
    ("view_projection", UniformType::Mat4),
    ("grid_box", UniformType::Float3),
    ("far_sheet", UniformType::Float1),
];

pub(super) fn build(params: PipelineParams) -> Option<Program> {
    super::build(
        "water",
        &crate::shaders::water_vertex(),
        &crate::shaders::water_fragment(),
        WATER_UNIFORMS,
        &["Texture", "reflection"],
        params,
    )
}

impl Retained {
    /// Whether the water can be drawn retained.
    pub fn water_available(&self) -> bool {
        self.water.is_some()
    }

    /// Draws water sheets in one render pass, each with its own uniforms
    /// (see [`WATER_UNIFORMS`]), sampling `reflection`.
    pub fn draw_water(
        &self,
        pass: Option<macroquad::window::miniquad::RenderPass>,
        sheets: Vec<(Block, &GpuMesh)>,
        reflection: TextureId,
    ) {
        let Some(program) = &self.water else { return };
        let groups = sheets
            .into_iter()
            .map(|(block, mesh)| (block, vec![(mesh, None)]))
            .collect();
        self.draw_groups(program, pass, vec![self.white, reflection], groups);
    }
}
