//! Offscreen render targets and full-screen blits.

use super::*;

// ---------------------------------------------------------------------------
// Offscreen targets
// ---------------------------------------------------------------------------

pub(super) fn screen_size() -> (u32, u32) {
    (
        screen_width().max(1.0) as u32,
        screen_height().max(1.0) as u32,
    )
}

pub(super) fn build_scene_targets(
    (width, height): (u32, u32),
) -> (RenderTarget, [RenderTarget; 2], RenderTarget) {
    // The scene target carries depth and multisampling, and is rendered larger
    // than the window; the bloom targets are plain colour buffers at a fraction
    // of the window size.
    let scene = render_target_ex(
        (width as f32 * SUPERSAMPLE) as u32,
        (height as f32 * SUPERSAMPLE) as u32,
        RenderTargetParams {
            depth: true,
            sample_count: if cfg!(target_os = "android") { 1 } else { 4 },
        },
    );
    scene.texture.set_filter(FilterMode::Linear);

    let bloom = [(); 2].map(|()| {
        let target = render_target(
            (width / BLOOM_DIVISOR).max(1),
            (height / BLOOM_DIVISOR).max(1),
        );
        target.texture.set_filter(FilterMode::Linear);
        target
    });

    // The reflection buffer keeps the window's aspect ratio: the mirrored
    // camera reuses the main camera's projection, which macroquad derives from
    // the window rather than from whatever it is drawing into.
    let reflection = render_target_ex(
        (width / REFLECTION_DIVISOR).max(1),
        (height / REFLECTION_DIVISOR).max(1),
        RenderTargetParams {
            depth: true,
            sample_count: 1,
        },
    );
    reflection.texture.set_filter(FilterMode::Linear);

    (scene, bloom, reflection)
}

/// Runs one full-screen pass: draws `source` through `material` into `target`,
/// or onto the screen when `target` is `None`.
///
/// Render target textures are stored bottom up, so a blit that lands on
/// screen (or otherwise feeds something read at the same UV as a
/// right-way-round texture, like `composite`'s `bloom` sampler) needs
/// `flip` to keep the image the right way round. A blit that only feeds the
/// *next* offscreen pass in a chain (bright pass, blur) should leave `flip`
/// false - it's never displayed on its own, and flipping mid-chain is what
/// used to leave the bloom texture upside down relative to the scene it's
/// composited against, since both are sampled at the same `v_uv` in the
/// composite shader.
pub(super) fn blit(
    source: &Texture2D,
    target: Option<&RenderTarget>,
    material: &Material,
    size: Vec2,
    flip: bool,
) {
    let camera = Camera2D {
        zoom: vec2(2.0 / size.x, 2.0 / size.y),
        target: size * 0.5,
        render_target: target.cloned(),
        ..Default::default()
    };
    set_camera(&camera);

    gl_use_material(material);
    draw_texture_ex(
        source,
        0.0,
        0.0,
        WHITE,
        DrawTextureParams {
            dest_size: Some(size),
            flip_y: flip,
            ..Default::default()
        },
    );
    gl_use_default_material();
}
