//! Shader materials and their pipeline state.

use super::*;

// ---------------------------------------------------------------------------
// Materials
// ---------------------------------------------------------------------------

/// Standard pipeline for depth-tested geometry with alpha blending.
///
/// miniquad ties the depth *test* to `depth_write`: turning writes off disables
/// testing altogether. So there is no "test but do not write" pass available
/// here - transparent surfaces write depth like everything else and are simply
/// drawn last.
pub(super) fn pipeline(depth: bool) -> PipelineParams {
    PipelineParams {
        depth_test: if depth {
            Comparison::LessOrEqual
        } else {
            Comparison::Always
        },
        depth_write: depth,
        color_blend: Some(BlendState::new(
            Equation::Add,
            BlendFactor::Value(BlendValue::SourceAlpha),
            BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
        )),
        // Blending leaves the target's alpha whole: a handheld draws
        // straight to the screen, where a pixel a halo or a puff of dust
        // made part-transparent would let what is behind the window through.
        alpha_blend: Some(keep_alpha()),
        ..Default::default()
    }
}

/// Blends that leave the target's alpha as it was, so a see-through surface
/// never makes the screen itself see-through.
pub(crate) fn keep_alpha() -> BlendState {
    BlendState::new(Equation::Add, BlendFactor::Zero, BlendFactor::One)
}

/// Compiles a material, reporting rather than panicking on failure so a driver
/// that dislikes one shader does not take the whole game down.
pub(super) fn compile(
    name: &str,
    vertex: &str,
    fragment: &str,
    params: MaterialParams,
) -> Option<Material> {
    if !matches!(
        unsafe { get_internal_gl() }.quad_context.info().backend,
        Backend::OpenGl
    ) {
        return None;
    }
    let (vertex, fragment) = crate::shaders::to_display(name, vertex, fragment);
    let (vertex, fragment) = (vertex.as_str(), fragment.as_str());
    match load_material(ShaderSource::Glsl { vertex, fragment }, params) {
        Ok(material) => Some(material),
        Err(error) => {
            macroquad::miniquad::error!("shader '{}' failed to compile: {}", name, error);
            None
        }
    }
}

pub(super) fn build_world_material() -> Option<Material> {
    compile(
        "world",
        crate::shaders::WORLD_VERTEX,
        &crate::shaders::world_fragment(),
        MaterialParams {
            pipeline_params: pipeline(true),
            textures: vec![
                "shadow_map".to_string(),
                "ground_tex".to_string(),
                "rock_tex".to_string(),
                "cave_tex".to_string(),
                "lamp_grid".to_string(),
            ],
            uniforms: vec![
                UniformDesc::new("track_start", UniformType::Float1),
                UniformDesc::new("track_grid", UniformType::Float3),
                UniformDesc::new("light_matrix", UniformType::Mat4),
                UniformDesc::new("sun_direction", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("sky_ambient", UniformType::Float3),
                UniformDesc::new("ground_ambient", UniformType::Float3),
                UniformDesc::new("camera_position", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float4),
                UniformDesc::new("fog_range", UniformType::Float2),
                UniformDesc::new("shadow_texel", UniformType::Float2),
                UniformDesc::new("specular_strength", UniformType::Float1),
                UniformDesc::new("detail_strength", UniformType::Float1),
                UniformDesc::new("shadow_normal_offset", UniformType::Float1),
                UniformDesc::new("clip_height", UniformType::Float1),
                UniformDesc::new("exposure", UniformType::Float1),
                UniformDesc::new("lamps_on", UniformType::Float1),
                UniformDesc::new("beam_pos", UniformType::Float4).array(BEAM_SLOTS),
                UniformDesc::new("beam_colour", UniformType::Float4).array(BEAM_SLOTS),
                UniformDesc::new("beam_aim", UniformType::Float4).array(BEAM_SLOTS),
                UniformDesc::new("beam_count", UniformType::Float1),
                UniformDesc::new("lamp_grid_origin", UniformType::Float2),
                UniformDesc::new("far_cut", UniformType::Float4),
                UniformDesc::new("facade", UniformType::Float1),
            ],
        },
    )
}

pub(super) fn build_depth_material() -> Option<Material> {
    compile(
        "depth",
        crate::shaders::DEPTH_VERTEX,
        &crate::shaders::depth_fragment(),
        MaterialParams {
            pipeline_params: pipeline(true),
            ..Default::default()
        },
    )
}

pub(super) fn build_sky_material() -> Option<Material> {
    compile(
        "sky",
        crate::shaders::SKY_VERTEX,
        crate::shaders::SKY_FRAGMENT,
        MaterialParams {
            // Drawn after the solid world, on the far plane (see the vertex
            // shader), so it is only shaded where nothing covers it.
            pipeline_params: pipeline(true),
            uniforms: vec![
                UniformDesc::new("sun_direction", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("zenith_color", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float4),
                UniformDesc::new("camera_position", UniformType::Float3),
                UniformDesc::new("exposure", UniformType::Float1),
                UniformDesc::new("night", UniformType::Float1),
            ]
            .into_iter()
            // The dome finishes its own colour only in the main pass.
            .chain(
                crate::shaders::direct()
                    .then(|| UniformDesc::new("display_on", UniformType::Float1)),
            )
            .collect(),
            ..Default::default()
        },
    )
}

pub(super) fn build_bright_material() -> Option<Material> {
    compile(
        "bright",
        crate::shaders::POST_VERTEX,
        crate::shaders::BRIGHT_FRAGMENT,
        MaterialParams {
            pipeline_params: pipeline(false),
            uniforms: vec![UniformDesc::new("threshold", UniformType::Float1)],
            ..Default::default()
        },
    )
}

pub(super) fn build_blur_material() -> Option<Material> {
    compile(
        "blur",
        crate::shaders::POST_VERTEX,
        crate::shaders::BLUR_FRAGMENT,
        MaterialParams {
            pipeline_params: pipeline(false),
            uniforms: vec![UniformDesc::new("direction", UniformType::Float2)],
            ..Default::default()
        },
    )
}

pub(super) fn build_composite_material() -> Option<Material> {
    compile(
        "composite",
        crate::shaders::POST_VERTEX,
        crate::shaders::COMPOSITE_FRAGMENT,
        MaterialParams {
            pipeline_params: pipeline(false),
            textures: vec!["bloom".to_string()],
            uniforms: vec![
                UniformDesc::new("bloom_strength", UniformType::Float1),
                UniformDesc::new("speed_blur", UniformType::Float1),
                UniformDesc::new("vignette_strength", UniformType::Float1),
                UniformDesc::new("exposure", UniformType::Float1),
                UniformDesc::new("saturation", UniformType::Float1),
            ],
        },
    )
}

pub(super) fn build_water_material() -> Option<Material> {
    compile(
        "water",
        &crate::shaders::water_vertex(),
        &crate::shaders::water_fragment(),
        MaterialParams {
            pipeline_params: pipeline(true),
            textures: vec!["reflection".to_string()],
            uniforms: vec![
                UniformDesc::new("time", UniformType::Float1),
                UniformDesc::new("sun_direction", UniformType::Float3),
                UniformDesc::new("sun_color", UniformType::Float3),
                UniformDesc::new("zenith_color", UniformType::Float3),
                UniformDesc::new("fog_color", UniformType::Float4),
                UniformDesc::new("fog_range", UniformType::Float2),
                UniformDesc::new("camera_position", UniformType::Float3),
                UniformDesc::new("shallow_color", UniformType::Float3),
                UniformDesc::new("deep_color", UniformType::Float3),
                UniformDesc::new("reflection_amount", UniformType::Float1),
                UniformDesc::new("reflection_reach", UniformType::Float1),
                UniformDesc::new("view_projection", UniformType::Mat4),
                UniformDesc::new("grid_box", UniformType::Float3),
                UniformDesc::new("far_sheet", UniformType::Float1),
                UniformDesc::new("exposure", UniformType::Float1),
                UniformDesc::new("light", UniformType::Float1),
            ],
        },
    )
}
