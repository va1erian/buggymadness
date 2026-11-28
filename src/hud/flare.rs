//! Screen-space lens flare over the sun.

use super::*;

/// A basic screen-space lens flare: a bright core over the sun's projected
/// position, a soft corona around it, and a handful of ghost circles strung
/// out along the line to the screen centre - the classic look of light
/// bouncing around inside a camera lens.
///
/// There is no occlusion test against the terrain or the buggy, so the flare
/// stays visible even when the sun itself is behind a hill. That is the
/// "basic" in the name: a proper flare would sample visibility the way the
/// shadow map does, but that is a lot of machinery for a cosmetic glint that
/// is on screen for a couple of seconds either side of a strong bank.
pub fn draw_sun_flare(camera: &Camera3D, sun_direction: Vec3, sun_color: Vec3) {
    // Far enough that the flare's own position never matters, only its
    // direction from the camera - the point of a sun.
    let far_point = camera.position + sun_direction * 900.0;
    let Some((nx, ny)) = project(camera, far_point) else {
        return;
    };
    // A little slack past the edges: a flare half off-screen still throws
    // ghosts across the visible half, so clipping it at the frame edge would
    // cut the effect off just as it starts to matter.
    if !(-0.2..1.2).contains(&nx) || !(-0.2..1.2).contains(&ny) {
        return;
    }

    let width = screen_width();
    let height = screen_height();
    let sun = Vec2::new(nx * width, ny * height);
    let centre = Vec2::new(width * 0.5, height * 0.5);
    let colour = Color::new(
        sun_color.x.min(2.0) / 2.0,
        sun_color.y.min(2.0) / 2.0,
        sun_color.z.min(2.0) / 2.0,
        1.0,
    );

    // Fades out as the sun nears the screen edge, so it does not pop in and
    // out as the camera pans past its projected position.
    let edge = ((nx - 0.5).abs() * 2.0).max((ny - 0.5).abs() * 2.0);
    let visibility = 1.0 - smoothstep(0.75, 1.15, edge);
    if visibility <= 0.0 {
        return;
    }

    // Corona, widest and dimmest first so the layers blend instead of
    // stacking into a hard-edged blob.
    for (radius, alpha) in [(140.0, 0.05), (70.0, 0.10), (34.0, 0.22)] {
        draw_circle(
            sun.x,
            sun.y,
            radius,
            Color::new(colour.r, colour.g, colour.b, alpha * visibility),
        );
    }
    // Bright core.
    draw_circle(
        sun.x,
        sun.y,
        11.0,
        Color::new(1.0, 0.98, 0.92, 0.9 * visibility),
    );

    // Ghost circles: ordinary lens flare artefacts, strung out along the line
    // through the screen centre at fractions of the sun's own offset from it.
    let to_centre = centre - sun;
    for (t, radius, alpha) in [
        (0.35, 18.0, 0.16),
        (0.55, 10.0, 0.14),
        (0.80, 26.0, 0.10),
        (1.15, 14.0, 0.12),
    ] {
        let pos = sun + to_centre * t;
        draw_circle(
            pos.x,
            pos.y,
            radius,
            Color::new(colour.r, colour.g, colour.b, alpha * visibility),
        );
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
