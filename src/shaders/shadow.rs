//! The world shader's shadow-map lookup: soft percentage-closer filtering.

/// `shadow_factor`, spliced into `world_fragment` after its varyings,
/// uniforms and the depth packing it unpacks with.
pub(super) const SHADOW: &str = r#"
/// Percentage-closer filtering over a widely spaced 3x3 grid of taps.
///
/// A 3x3 kernel on a shadow map this size still shows the texel grid on the
/// long shadows a low sun throws; widening the kernel and spreading the taps
/// over a couple of texels each turns that staircase into a soft edge.
float shadow_factor(vec3 surface_normal) {
    vec3 projected = v_light_space.xyz / v_light_space.w;
    vec2 uv = projected.xy * 0.5 + 0.5;
    float depth = projected.z * 0.5 + 0.5;

    // Outside the shadow map, or past the far plane: fully lit. The baked
    // terrain shadowing covers everything beyond this volume.
    if (uv.x < 0.005 || uv.x > 0.995 || uv.y < 0.005 || uv.y > 0.995 || depth > 1.0) {
        return 1.0;
    }

    // A small constant bias is enough now that the lookup is normal-offset.
    float bias = 0.0009;

    // Nine taps, spread wider than a 3x3 block so the edge stays soft: about
    // as smooth as the 5x5 kernel this replaced, at a third of the fetches.
    float lit = 0.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            vec2 tap = uv + vec2(float(x), float(y)) * shadow_texel * 2.4;
            float occluder = unpack_depth(texture2D(shadow_map, tap).rg);
            lit += (depth - bias > occluder) ? 0.0 : 1.0;
        }
    }
    lit /= 9.0;

    // Fade the map out at its edges so the boundary of the shadow volume is not
    // a visible line across the ground.
    vec2 edge = abs(uv - 0.5) * 2.0;
    float falloff = 1.0 - smoothstep(0.80, 0.98, max(edge.x, edge.y));
    return mix(1.0, lit, falloff);
}
"#;
