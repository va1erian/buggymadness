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
/// the relief baked beside it (the height lit from above, which on a wall's
/// two projections is up the wall), both about `1` on average: it shades
/// the rock without changing how bright a cave is overall. The world
/// shader applies it to the rock's colour *and* to the lamp light baked into
/// its vertices, which otherwise covers most of what is lit.
pub(super) const CAVE: &str = r#"
vec3 cave_rock(highp vec3 p, vec3 n) {
    vec3 w = n * n;
    w = w * w;
    w /= w.x + w.y + w.z;
    highp vec3 q = p * (1.0 / 4.5);
    vec2 t = texture2D(cave_tex, q.zy).rb * w.x
           + texture2D(cave_tex, q.xz).rb * w.y
           + texture2D(cave_tex, q.xy).rb * w.z;
    float grey = mix(0.3, 0.65, t.x) / 0.49;
    float relief = 0.65 + 0.7 * t.y;
    return grey * relief * vec3(1.06, 1.0, 0.92);
}
"#;
