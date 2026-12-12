//! Cave rock for the world shader: miniscent's rock texture, laid on from three sides.

/// `cave_rock`, spliced into `world_fragment` after its uniforms.
///
/// A cave's rock is a surface-nets mesh with no UVs, so the texture
/// (`cave_tex`, baked from `assets/textures/cave.recipe`) is projected along
/// each world axis and the three blended by how squarely the surface faces
/// each one - sharpened, so the blend is a narrow band, not a smear. World
/// space, so the rock's meshes meet with no seam.
///
/// The factor it returns follows miniscent's own colour ramp for this rock -
/// height to a `0.3..0.65` grey, warmed - divided by that ramp's mean, times
/// the relief baked beside it (the rock's lumps lit from above, up the wall
/// on a wall's two projections), both about `1` on average: it shades
/// the rock without changing how bright a cave is overall. The world
/// shader applies it to the rock's colour *and* to the lamp light baked into
/// its vertices, which otherwise covers most of what is lit.
pub(super) const CAVE: &str = r#"
vec3 cave_rock(highp vec3 p, vec3 n) {
    vec3 w = n * n;
    w = w * w;
    w /= w.x + w.y + w.z;
    highp vec3 q = p * (1.0 / 4.5);
    vec4 x = texture2D(cave_tex, q.zy);
    vec4 y = texture2D(cave_tex, q.xz);
    vec4 z = texture2D(cave_tex, q.xy);
    float h = x.r * w.x + y.r * w.y + z.r * w.z;
    // Lit from above means nothing on a floor or a roof: relief on the
    // walls' two projections only.
    float lit = 0.5 + (x.b - 0.5) * w.x + (z.b - 0.5) * w.z;
    float grey = mix(0.3, 0.65, h) / 0.49;
    return grey * (0.65 + 0.7 * lit) * vec3(1.06, 1.0, 0.92);
}
"#;
