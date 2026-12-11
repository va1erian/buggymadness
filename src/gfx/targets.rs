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
    tier: Tier,
) -> (RenderTarget, [RenderTarget; 2], RenderTarget) {
    // The scene target carries depth and multisampling, and is rendered larger
    // than the window; the bloom targets are plain colour buffers at a fraction
    // of the window size.
    let scene = render_target_ex(
        (width as f32 * SUPERSAMPLE) as u32,
        (height as f32 * SUPERSAMPLE) as u32,
        RenderTargetParams {
            depth: true,
            sample_count: tier.scene_samples(),
        },
    );
    scene.texture.set_filter(FilterMode::Linear);
    deepen_scene_depth(&scene, tier.scene_samples());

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
        (width / tier.reflection_divisor()).max(1),
        (height / tier.reflection_divisor()).max(1),
        RenderTargetParams {
            depth: true,
            sample_count: 1,
        },
    );
    reflection.texture.set_filter(FilterMode::Linear);

    (scene, bloom, reflection)
}

/// Gives the scene target, just made, a 24-bit depth buffer in place of the
/// 16-bit one macroquad makes.
///
/// Sixteen bits between a 1 m near plane and a far plane kilometres out
/// resolve about 4 m of depth at 500 m and 60 m at 2 km: the two sides of a
/// distant tree, or of a ridge, land on the same depth, and which one a pixel
/// shows changes as the camera moves - dark, unlit faces crawling over lit
/// ones all across the distance. Twenty-four bits resolve 1.5 cm and 24 cm
/// there.
///
/// macroquad offers no choice of depth format and miniquad no 24-bit one, so
/// the storage is redone behind them: a multisampled target's depth is a
/// renderbuffer, the last one made, which miniquad leaves bound. Only where
/// that holds - desktop OpenGL with multisampling; a handheld keeps the 16
/// bits it has, at its much shorter draw distances.
fn deepen_scene_depth(scene: &RenderTarget, samples: i32) {
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    {
        use macroquad::window::miniquad::{gl, Backend};
        const GL_RENDERBUFFER_BINDING: u32 = 0x8CA7;
        let ctx = unsafe { get_internal_gl() }.quad_context;
        // Without multisampling the depth is not a renderbuffer, and the one
        // bound is someone else's.
        if samples <= 1 || !matches!(ctx.info().backend, Backend::OpenGl) {
            return;
        }
        let (width, height) = (scene.texture.width() as i32, scene.texture.height() as i32);
        unsafe {
            let mut bound = 0;
            gl::glGetIntegerv(GL_RENDERBUFFER_BINDING, &mut bound);
            if bound != 0 {
                gl::glRenderbufferStorageMultisample(
                    gl::GL_RENDERBUFFER,
                    samples,
                    gl::GL_DEPTH_COMPONENT24,
                    width,
                    height,
                );
            }
        }
    }
    #[cfg(any(target_os = "android", target_arch = "wasm32"))]
    let _ = (scene, samples);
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
