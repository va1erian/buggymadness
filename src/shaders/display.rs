//! Final colour in the scene shaders, for a handheld where the composite pass is too costly to run.

/// Whether the scene shaders write display-ready colour straight to the screen
/// (tone mapped, saturated, vignetted) instead of linear colour for the
/// composite pass to finish. A handheld's driver charges heavily for a render
/// pass, and the composite is one that only does arithmetic the scene shaders
/// can do as they go - at the price of the speed blur and the bloom, which are
/// left out there. Set by the quality tier (`gfx::Tier::direct_display`).
pub fn direct() -> bool {
    crate::gfx::tier().direct_display()
}

/// [`COMPOSITE_FRAGMENT`](super::COMPOSITE_FRAGMENT)'s exposure, tone
/// mapping, saturation and vignette, with the same constants. `ndc` is the pixel's
/// position in normalised device coordinates, `-1..1` across the screen.
const DISPLAY: &str = r#"
uniform float exposure;

vec3 display(vec3 x, vec2 ndc) {
    x *= exposure;
    vec3 c = clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0);
    float luma = dot(c, vec3(0.2126, 0.7152, 0.0722));
    c = clamp(mix(vec3(luma), c, 1.08), 0.0, 1.0);
    vec2 o = ndc * 0.5;
    return c * clamp(1.0 - 0.38 * dot(o, o) * 2.4, 0.0, 1.0);
}
"#;

/// The `name` scene shader pair rewritten to finish its own colour: the vertex
/// stage hands the fragment stage its clip-space position (so the vignette
/// needs no screen size), and the fragment stage ends in [`DISPLAY`].
///
/// A pass that writes linear colour for something to sample later - the water
/// reflection - must not be finished twice: the world shader tells it apart by
/// its `clip_height`, the sky by a `display_on` uniform the renderer sets.
/// Shaders other than the scene's are returned as they are.
pub fn to_display(name: &str, vertex: &str, fragment: &str) -> (String, String) {
    if !direct() {
        return (vertex.to_owned(), fragment.to_owned());
    }
    finish_in_shader(name, vertex, fragment)
}

/// [`to_display`]'s rewrite, whatever the tier.
fn finish_in_shader(name: &str, vertex: &str, fragment: &str) -> (String, String) {
    // Variants of a shader are named after it: "world solid".
    let name = name.split(' ').next().unwrap_or(name);
    if !matches!(name, "world" | "sky" | "water" | "river") {
        return (vertex.to_owned(), fragment.to_owned());
    }
    let mut vs = vertex.replacen(
        "#version 100\n",
        "#version 100\nvarying highp vec3 v_clip;\n",
        1,
    );
    let at = vs
        .rfind("gl_Position")
        .expect("a vertex shader sets gl_Position");
    let end = at + vs[at..].find(';').expect("a statement ends") + 1;
    vs.insert_str(end, "\n    v_clip = gl_Position.xyw;");

    let (gate, uniform) = match name {
        "world" => ("clip_height < -1.0e6", ""),
        "sky" => ("display_on > 0.5", "uniform float display_on;\n"),
        _ => ("true", ""),
    };
    let mut fs = fragment.to_owned();
    let after = fs.find("precision highp float;").expect("a precision line")
        + "precision highp float;".len();
    fs.insert_str(
        after,
        &format!("\nvarying highp vec3 v_clip;\n{uniform}{DISPLAY}"),
    );
    let last = fs.rfind('}').expect("main ends");
    fs.insert_str(
        last,
        &format!("    if ({gate}) {{\n        gl_FragColor.rgb = display(gl_FragColor.rgb, v_clip.xy / v_clip.z);\n    }}\n"),
    );
    (vs, fs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VS: &str = "#version 100\nattribute vec3 position;\nvoid main() {\n    gl_Position = vec4(position, 1.0);\n}";
    const FS: &str = "#version 100\nprecision highp float;\nuniform float clip_height;\nvoid main() {\n    gl_FragColor = vec4(1.0);\n}";

    #[test]
    fn other_shaders_are_left_alone() {
        assert_eq!(
            finish_in_shader("depth", VS, FS),
            (VS.to_owned(), FS.to_owned())
        );
    }

    #[test]
    fn a_scene_shader_ends_in_the_display_step() {
        let (vs, fs) = finish_in_shader("world", VS, FS);
        assert!(vs.contains("v_clip = gl_Position.xyw;"));
        assert!(fs.contains("clip_height < -1.0e6"));
        assert!(fs.trim_end().ends_with('}'));
        // The display step comes after the colour is written.
        assert!(fs.find("display(gl_FragColor").unwrap() > fs.find("gl_FragColor = vec4").unwrap());
    }
}
