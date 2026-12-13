//! Antialiasing for patterns painted in the fragment shader: the pixel's
//! footprint on a surface, and stripes, bands and seams filtered over it.

/// Asks for screen-space derivatives, which GLSL ES 1.00 has only as an
/// extension. Goes straight after `#version`, before anything else; a
/// driver without it only warns, and [`FILTER`] then estimates instead.
pub(super) const DERIVATIVES: &str = "#extension GL_OES_standard_derivatives : enable";

/// The baked textures are mipmapped, but a pattern computed per fragment -
/// brick courses, roof tiles, an awning's stripes, a kerb's - is not: once
/// its period nears a pixel it beats against the pixel grid into moire. The
/// cure is the one a mipmap applies, done by hand: average the pattern over
/// the pixel's footprint, so it fades into its own mean tone exactly as fast
/// as the screen stops being able to draw it, at any distance, resolution or
/// viewing angle.
///
/// `FOOTPRINT(c)` is how far the coordinate `c` moves across one pixel, per
/// axis. Without derivatives it is estimated from depth and the angle the
/// surface is seen at, for a pixel of about a 720p window's angle, the same
/// along both axes. It reads `v_depth`, `v_normal`, `v_world` and
/// `camera_position`, so it is spliced in after those.
pub(super) const FILTER: &str = r#"
#if defined(GL_OES_standard_derivatives) || !defined(GL_ES)
#define FOOTPRINT(c) fwidth(c)
#else
#define FOOTPRINT(c) vec2(v_depth * 0.0016 / max(dot(normalize(v_normal), normalize(camera_position - v_world)), 0.2))
#endif

/// How much of a pattern `period` long is left to draw by a pixel `w` wide:
/// all of it at five pixels to the period, none at two, where it would alias.
float keep(float period, float w) {
    return 1.0 - smoothstep(0.2, 0.5, w / period);
}

/// How much of a pixel `w` wide, centred on `x`, lies in the band `lo..hi`.
float band_aa(float x, float lo, float hi, float w) {
    w = max(w, 0.0001);
    return clamp((min(x + 0.5 * w, hi) - max(x - 0.5 * w, lo)) / w, 0.0, 1.0);
}

/// `step(0.5, fract(x))` - stripes one unit apart, half on and half off -
/// averaged over a pixel `w` units wide, settling to an even half.
float stripe_aa(highp float x, float w) {
    w = max(w, 0.0001);
    highp float a = x - 0.5 * w;
    highp float b = x + 0.5 * w;
    float on = (floor(b) - floor(a)) * 0.5 + max(fract(b) - 0.5, 0.0) - max(fract(a) - 0.5, 0.0);
    return mix(on / w, 0.5, smoothstep(0.5, 1.0, w));
}

/// A seam along the edges of cells `period` wide: `1 - smoothstep(a, b, d)`
/// for a point `d` from the nearest edge, seen by a pixel `w` wide. The seam
/// spreads to the pixel's width and thins to match, then settles to the
/// share of the surface it covers.
float seam_aa(float d, float a, float b, float period, float w) {
    float line = (1.0 - smoothstep(a, b + w, d)) * (a + b) / (a + b + w);
    return mix((a + b) / period, line, keep(period, w));
}
"#;
