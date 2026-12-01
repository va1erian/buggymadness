//! The world vertex shader for retained geometry: the near ring's morph into
//! the far ring, and scenery shrinking away at the end of its range.

use super::WORLD_VERTEX;

/// [`WORLD_VERTEX`] for retained geometry (see [`crate::gpu`]), which hands
/// the near terrain ring over to the far one without a seam. Each vertex
/// carries in `morph` what it turns into (`gpu::MorphVertex`):
///
/// - Ground blends into the far ring's coarser surface - its height, and
///   unless it is the race track, its colour, normal and baked light - by
///   how deep it lies into the band at the near ring's outer edge. The band
///   is a square round `morph_centre`, starting `morph_band.x` metres out
///   and `morph_band.y` wide, ending where the far ring's cut-out begins. At
///   its end a near vertex is exactly what the far ring draws there, so
///   nothing shows as tiles change hands.
/// - Scenery shrinks into its own foot between `morph_band.z` and
///   `morph_band.z + morph_band.w` metres from `morph_centre`, and has
///   vanished before the tile it belongs to is dropped or rebuilt bare. Its
///   foot rides the ground's morph, so it never floats. A tree the far
///   ring carries on with a stand-in for, and the stand-in itself, shrink
///   over `tree_fade` instead, much further out.
pub fn world_vertex_retained() -> String {
    let shader = WORLD_VERTEX
        .replace(
            "attribute vec4 normal;
",
            "attribute vec4 normal;
             attribute vec4 morph;
             attribute vec3 morph_normal;
             attribute vec4 morph_color;
             uniform vec2 morph_centre;
             uniform vec4 morph_band;
             uniform vec2 tree_fade;
",
        )
        .replace(
            "    highp vec4 world = Model * vec4(position, 1.0);",
            "    float is_prop = step(2.5, morph.w);
             float is_ground = step(0.5, morph.w) - is_prop;
             float takes_look = is_ground * step(morph.w, 1.5);
             highp vec2 foot = position.xz - morph.xz * is_prop - morph_centre;
             highp vec2 off = abs(foot);
             highp float blend = clamp((max(off.x, off.y) - morph_band.x) / morph_band.y, 0.0, 1.0);
             blend = blend * blend * (3.0 - 2.0 * blend);
             highp vec2 fade = mix(morph_band.zw, tree_fade, step(3.5, morph.w));
             highp float gone = clamp((length(foot) - fade.x) / fade.y, 0.0, 1.0) * is_prop;
             highp vec3 placed = position - morph.xyz * gone;
             placed.y += blend * (morph.x * is_ground + morph_normal.x * is_prop);
             highp vec4 world = Model * vec4(placed, 1.0);",
        )
        .replace(
            "    v_color = color0 / 255.0;",
            "    v_color = color0 / 255.0;
             float look = blend * takes_look;
             v_color.rgb = mix(v_color.rgb, morph_color.rgb / 255.0, look);
             v_baked = mix(v_baked, morph.yz, look);
             v_normal = normalize(mix(v_normal, morph_normal, look));",
        );
    debug_assert!(
        shader.contains("morph_color.rgb"),
        "the world vertex shader changed shape"
    );
    shader
}
