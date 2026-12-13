//! Building and prop surfaces for the world shader: plaster, brick, stone,
//! concrete, roof tiles and roofing, timber, corrugated sheet metal, enamel
//! paint, canvas, straw, rust, rubber and window glass, painted
//! procedurally from world position.

/// `facade_shade` and its helpers, spliced into `world_fragment` after the
/// uniforms and the noise snippet it uses.
///
/// A building vertex's alpha is a material code (`townscape::palette`'s
/// `Code`), read as twentieths: `1` corrugated metal, `3` enamel, `4` flat
/// roofing, `5` concrete, `6` timber, `7` canvas, `8` glass, `9` straw, `10`
/// roof tiles, `11` rust, `12` dressed stone, `13` rubber, `14` brick, `16`
/// plaster, and `20` anything left as its own flat paint. Nothing is UV-mapped: each
/// pattern is laid out in the face's own plane - along the wall
/// horizontally, up it vertically, and up the slope on a roof - so a pattern
/// follows a building however it is turned. Glass alone carries a UV, the
/// window's own `0..1` in `texcoord`, with a per-window seed riding in whole
/// steps of two on top of `x`; it frames and splits the pane.
///
/// Fine patterns - mortar, tile lips, glazing bars - are averaged over the
/// pixel's footprint on the face (see `filter`), so each fades to its own
/// mean tone as it gets too small to draw rather than beating into moire.
pub(super) const FACADE: &str = r#"
/// The world as a window sees it along `dir`, faked rather than rendered:
/// haze at the horizon deepening to blue overhead with drifting cloud, a
/// dark skyline of hills and roofs standing up from the horizon, and a dim,
/// warm street below. The skyline is what sells the glass as a mirror -
/// it cuts across each pane at a different height as the view moves.
vec3 facade_environment(vec3 dir) {
    vec3 zenith = sky_ambient * 1.7;
    float up = clamp(dir.y, 0.0, 1.0);
    vec3 sky = mix(fog_color.rgb, zenith, pow(up, 0.5));
    vec2 cloud_at = dir.xz / max(dir.y, 0.08) * 1.6;
    float cloud = smoothstep(0.45, 0.85, surface_noise(cloud_at));
    sky = mix(sky, fog_color.rgb * 1.15 + sun_color * 0.1, cloud * 0.6 * smoothstep(0.02, 0.2, up));
    float heading = atan(dir.z, dir.x);
    float skyline = 0.03 + 0.1 * value_noise(vec2(heading * 5.0, 1.7))
                  + 0.06 * step(0.62, value_noise(vec2(heading * 23.0, 4.1)));
    vec3 hills = mix(ground_ambient * 1.6, fog_color.rgb * 0.7, 0.45);
    sky = mix(hills, sky, smoothstep(skyline - 0.01, skyline + 0.01, dir.y));
    vec3 street = mix(fog_color.rgb * 0.5, ground_ambient * 1.3, clamp(-dir.y * 3.0, 0.0, 1.0));
    return dir.y > 0.0 ? sky : street;
}

/// Shades one facade fragment of material `code`. Paints `albedo`, bumps
/// `normal`, and returns in `glow` light reflected off glass, which is added
/// on top of the lit colour. The return value is how much of the fragment is
/// clear glass rather than frame. On glass the caller also ignores the baked
/// lighting, since its `texcoord` is a UV.
float facade_shade(float code, vec2 tex, vec3 view, inout vec3 albedo,
                   inout vec3 normal, out vec3 glow) {
    glow = vec3(0.0);
    vec2 across = normal.xz;
    float sideways = length(across);
    // Face-plane coordinates: `u` along the face, `v` up it (up the slope on
    // a roof). Flat tops take plain world x and z.
    vec2 face = v_world.xz;
    if (sideways > 0.2) {
        vec2 t = vec2(-across.y, across.x) / sideways;
        face = vec2(dot(v_world.xz, t), v_world.y / sideways);
    }
    // How far a pixel reaches along and up the face.
    vec2 fw = FOOTPRINT(face);
    vec4 grain = texture2D(ground_tex, face * (1.0 / 2.3));
    vec4 stain = texture2D(rock_tex, vec2(face.x / 7.0, face.y / 26.0) + vec2(0.37, 0.12));
    float weather = mix(0.88, 1.05, stain.a);

    if (code < 1.5) {
        // Sheet metal: corrugations running up the face, each crest lit and
        // each trough in shade, streaked by the weather.
        float phase = face.x * (6.2832 / 0.2);
        float ridged = keep(0.2, fw.x);
        albedo *= (0.92 + 0.1 * sin(phase) * ridged) * mix(0.92, 1.05, grain.r) * weather;
        vec3 tangent = sideways > 0.2 ? vec3(-normal.z, 0.0, normal.x) / sideways : vec3(1.0, 0.0, 0.0);
        normal = normalize(normal + tangent * cos(phase) * 0.3 * ridged);
        return 0.0;
    }
    if (code < 3.5) {
        // Enamel: painted metal, a little mottled, chipped down to dark
        // primer here and there and dulled by grime.
        float chip = smoothstep(0.74, 0.84, texture2D(rock_tex, face * (1.0 / 0.8) + vec2(0.31, 0.57)).g);
        albedo *= mix(0.95, 1.04, grain.g) * mix(1.0, weather, 0.6);
        albedo = mix(albedo, vec3(0.28, 0.27, 0.26), chip * 0.7);
        return 0.0;
    }
    if (code < 4.5) {
        // Flat roofing: tar and gravel.
        vec4 g = texture2D(ground_tex, face * (1.0 / 1.4));
        albedo *= mix(0.82, 1.12, g.b) * weather;
        return 0.0;
    }
    if (code < 5.5) {
        // Concrete cast in panels: a fine seam where each shutter met the
        // next, a grid of tie holes, and each pour a slightly other grey.
        vec2 cell = face / vec2(2.4, 1.2);
        vec2 f = fract(cell);
        float seam = max(seam_aa(min(f.x, 1.0 - f.x) * 2.4, 0.01, 0.03, 2.4, fw.x),
                         seam_aa(min(f.y, 1.0 - f.y) * 1.2, 0.01, 0.03, 1.2, fw.y));
        // A tie hole spreads to the pixel and thins, as a seam does.
        float hw = max(fw.x, fw.y) / 0.6;
        float hole = (1.0 - smoothstep(0.025, 0.04 + hw, length(fract(face / 0.6) - 0.5)))
                   * (0.0016 / ((0.04 + hw) * (0.04 + hw))) * keep(1.0, hw);
        float pour = mix(0.98, mix(0.9, 1.06, hash21(floor(cell))), keep(2.4, fw.x) * keep(1.2, fw.y));
        albedo *= pour * mix(0.9, 1.06, grain.r) * weather;
        albedo *= 1.0 - (seam * 0.25 + hole * 0.3);
        return 0.0;
    }
    if (code < 6.5) {
        // Timber: vertical boards with dark joints and a stretched grain.
        float board = face.x / 0.16;
        float joint = seam_aa(min(fract(board), 1.0 - fract(board)), 0.03, 0.09, 1.0, fw.x / 0.16);
        vec4 g = texture2D(rock_tex, vec2(face.x / 1.1, face.y / 9.0));
        float shade = mix(0.99, mix(0.86, 1.12, hash21(vec2(floor(board), 3.0))), keep(0.16, fw.x));
        albedo *= shade * mix(0.82, 1.1, g.r);
        albedo *= 1.0 - joint * 0.45;
        return 0.0;
    }
    if (code < 7.5) {
        // Canvas: stripes along the face, every other one bleached pale,
        // and the weave over all of it.
        float stripe = stripe_aa(face.x / 0.6, fw.x / 0.6);
        albedo = mix(albedo, mix(albedo, vec3(0.92, 0.90, 0.85), 0.75), stripe);
        albedo *= mix(0.93, 1.05, texture2D(ground_tex, face * (1.0 / 0.35)).g) * weather;
        return 0.0;
    }
    if (code < 8.5) {
        // Glass. `tex.x` is the window's own u plus twice its seed.
        float seed = floor(tex.x * 0.5);
        vec2 uv = vec2(tex.x - seed * 2.0, tex.y);
        float h = hash21(vec2(seed, 7.3));
        float edge = min(min(uv.x, 1.0 - uv.x) * 1.25, min(uv.y, 1.0 - uv.y) * 1.6);
        // The window's own footprint: a distant one keeps the share of it
        // that is frame, rather than a frame that flickers in and out.
        vec2 uw = FOOTPRINT(tex);
        float ew = 0.5 * max(uw.x * 1.25, uw.y * 1.6);
        float frame = 1.0 - smoothstep(0.05 - ew, 0.075 + ew, edge);
        float bars = (1.0 - smoothstep(0.018, 0.03 + uw.x, abs(uv.x - 0.5))) * 0.048 / (0.048 + uw.x);
        bars = max(bars, (1.0 - smoothstep(0.018, 0.03 + uw.y, abs(uv.y - 0.7))) * 0.048 / (0.048 + uw.y));
        float wood = max(frame, bars);
        vec3 frame_colour = h > 0.55 ? vec3(0.86, 0.85, 0.81) : vec3(0.36, 0.25, 0.17);

        // Behind the glass: a dark room, or drawn curtains in a few.
        vec3 room = albedo * mix(0.55, 1.0, uv.y);
        if (h < 0.3) {
            room = mix(vec3(0.62, 0.55, 0.42), vec3(0.55, 0.30, 0.25), fract(h * 9.7))
                 * (0.82 + 0.18 * sin(uv.x * 40.0 + h * 17.0) * keep(0.157, uw.x));
        }
        albedo = mix(room, frame_colour, wood);

        // Each pane is set a hair off true, so neighbouring windows
        // reflect a slightly different patch of sky - as real glazing does.
        vec3 tangent = normalize(vec3(-normal.z, 0.0, normal.x));
        vec3 pane = normalize(normal + tangent * (h - 0.5) * 0.08
                                     + vec3(0.0, fract(h * 13.1) - 0.5, 0.0) * 0.06);
        vec3 bounce = reflect(-view, pane);
        float fresnel = 0.04 + 0.96 * pow(1.0 - max(dot(pane, view), 0.0), 5.0);
        float reflectance = mix(0.28, 1.0, fresnel) * (1.0 - wood);
        vec3 sun_glint = sun_color * pow(max(dot(bounce, sun_direction), 0.0), 900.0) * 6.0;
        glow = (facade_environment(bounce) + sun_glint) * reflectance;
        albedo *= 1.0 - reflectance * 0.7;
        // After dark, rooms in two windows of five are lit: warm lamplight
        // behind the glass, dimmer through drawn curtains, brightest low
        // where the lamp stands.
        float lit_room = step(fract(h * 31.7), 0.4) * lamps_on * (1.0 - wood);
        vec3 lamplight = mix(vec3(1.0, 0.66, 0.34), vec3(1.0, 0.86, 0.62), fract(h * 5.3));
        glow += lamplight * lit_room * (h < 0.3 ? 0.45 : 0.9) * mix(1.0, 0.7, uv.y);
        return 1.0 - wood;
    }
    if (code < 9.5) {
        // Straw: stalks laid along the face, in streaks of lighter and
        // darker.
        vec4 streak = texture2D(rock_tex, vec2(face.x / 0.25, face.y / 2.5));
        float stalk = hash21(vec2(floor(face.x / 0.035), floor(face.y / 0.45)));
        albedo *= mix(0.8, 1.15, streak.r) * mix(0.97, mix(0.84, 1.1, stalk), keep(0.035, fw.x) * keep(0.45, fw.y));
        return 0.0;
    }
    if (code < 10.5) {
        // Roof tiles: staggered courses up the slope, each tile's lower lip
        // lit and the strip below it in its shadow.
        float course = face.y / 0.32;
        float row = floor(course);
        float r = fract(course);
        float column = face.x / 0.27 + 0.5 * mod(row, 2.0);
        float side = min(fract(column), 1.0 - fract(column));
        // Courses too fine to draw take the columns' stagger with them.
        float courses = keep(0.32, fw.y);
        float columns = keep(0.27, fw.x) * courses;
        float shade = mix(0.99, mix(0.84, 1.14, hash21(vec2(floor(column), row))), columns);
        float lip = mix(1.016, mix(1.1, 0.68, smoothstep(0.6, 1.0, r)), courses);
        float gap = mix(0.08, seam_aa(side, 0.02, 0.06, 1.0, fw.x / 0.27), courses);
        albedo *= shade * lip * (1.0 - gap * 0.35) * weather;
        // Each course tilts a little further out at its foot.
        normal = normalize(normal + vec3(0.0, -0.25, 0.0) * (r - 0.5) * courses);
        return 0.0;
    }
    if (code < 11.5) {
        // Rust: blooms of orange-brown eating through whatever colour was
        // there, pitted.
        vec4 r = texture2D(rock_tex, face * (1.0 / 1.7) + vec2(0.21, 0.4));
        float bloom = smoothstep(0.3, 0.7, r.a);
        vec3 rusted = vec3(0.45, 0.23, 0.12) * mix(0.7, 1.2, r.r);
        albedo = mix(albedo, rusted, bloom) * mix(0.85, 1.08, grain.b) * weather;
        return 0.0;
    }
    if (code > 12.5 && code < 13.5) {
        // Rubber: dull, scuffed, with fine grooves round it.
        float groove = 1.0 - smoothstep(0.2, 0.5, abs(fract(face.y / 0.06) - 0.5) * 2.0);
        albedo *= mix(0.85, 1.12, grain.g) * (1.0 - mix(0.35, groove, keep(0.06, fw.y)) * 0.3);
        return 0.0;
    }
    if (code < 14.5) {
        // Stone in dressed blocks, or brick in smaller ones, laid in
        // staggered courses with pale mortar between.
        bool brick = code > 13.5;
        vec2 unit = brick ? vec2(0.42, 0.16) : vec2(0.95, 0.46);
        float row = floor(face.y / unit.y);
        float column = face.x / unit.x + 0.5 * mod(row, 2.0);
        vec2 f = vec2(fract(column) * unit.x, fract(face.y / unit.y) * unit.y);
        // Courses too fine to draw take the upright joints' stagger with them.
        float courses = keep(unit.y, fw.y);
        float upright = seam_aa(min(f.x, unit.x - f.x), 0.012, 0.026, unit.x, fw.x);
        float mortar = min(mix(0.038 / unit.x, upright, courses)
                         + seam_aa(min(f.y, unit.y - f.y), 0.012, 0.026, unit.y, fw.y), 1.0);
        float shade = mix(0.98, mix(0.8, 1.16, hash21(vec2(floor(column), row))), keep(unit.x, fw.x) * courses);
        vec3 block = albedo * shade * mix(0.9, 1.06, grain.r);
        vec3 joint = brick ? vec3(0.62, 0.60, 0.56) : albedo * 0.72;
        vec3 laid = mix(block, joint, mortar);
        albedo = laid * weather;
        return 0.0;
    }
    if (code < 16.5) {
        // Plaster: a rough render, with rain streaks down from the eaves.
        float streak = texture2D(rock_tex, vec2(face.x / 2.6, face.y / 30.0)).a;
        albedo *= mix(0.92, 1.05, grain.r) * mix(0.9, 1.04, streak) * weather;
        if (sideways > 0.2) {
            vec2 bump = vec2(grain.g - 0.5, grain.b - 0.5) * 0.12;
            vec3 tangent = vec3(-normal.z, 0.0, normal.x) / sideways;
            normal = normalize(normal + tangent * bump.x + vec3(0.0, bump.y, 0.0));
        }
        return 0.0;
    }
    return 0.0;
}
"#;
