//! Procedural detail textures, baked on the CPU once at start-up.
//!
//! The world has no image assets. Surface detail used to be value noise
//! evaluated per pixel in the fragment shader - a dozen hashes per octave,
//! three octaves, five times over for the bump - which is both expensive and
//! limited to one kind of blotch. Following the approach of the miniscent
//! texture generator (stacked operators over tiling noise, baked once, sampled
//! cheaply), this module bakes a few small tiling RGBA textures instead, each
//! channel a different kind of detail, and the shader mixes channels per
//! material:
//!
//! - **ground** - `r` fine soil grain, `g` grass tufts, `b` pebbles (inverted
//!   Worley F1 with a shade per stone), `a` cracks (Worley F2 - F1 edges).
//! - **rock** - `r` horizontal strata, `g` asphalt aggregate, `b` sand ripples,
//!   `a` large stains.
//!
//! Every operator tiles: the lattice of each noise wraps at a whole number of
//! cells across the tile, so a texture repeats seamlessly under `Repeat`
//! wrapping. Textures are uploaded with mipmaps, so they never shimmer at a
//! distance the way per-pixel shader noise did.

use macroquad::miniquad;
use macroquad::prelude::*;

/// Side of every baked texture, in texels. A power of two, for mipmaps.
pub const SIZE: usize = 256;

/// Stateless integer hash of a lattice point, the same mix miniscent uses.
fn hash(ix: u32, iy: u32, seed: u32) -> u32 {
    let mut h = ix
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(iy.wrapping_mul(0x85EB_CA77))
        .wrapping_add(seed.wrapping_mul(0xC2B2_AE3D));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2767_79B1);
    h ^= h >> 13;
    h = h.wrapping_mul(0x1656_67B1);
    h ^= h >> 16;
    h
}

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

const GRADIENTS: [(f32, f32); 8] = [
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.70710677, 0.70710677),
    (-0.70710677, 0.70710677),
    (0.70710677, -0.70710677),
    (-0.70710677, -0.70710677),
];

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// One octave of tiling gradient noise at `(u, v)` in `0..1`, with `cells`
/// lattice cells across the tile on each axis. Roughly `-1..1`.
fn gradient(u: f32, v: f32, cells: (u32, u32), seed: u32) -> f32 {
    let (cx, cy) = (cells.0.max(1), cells.1.max(1));
    let (x, y) = (u * cx as f32, v * cy as f32);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let corner = |dx: u32, dy: u32| {
        let ix = (x0 as i64 + dx as i64).rem_euclid(cx as i64) as u32;
        let iy = (y0 as i64 + dy as i64).rem_euclid(cy as i64) as u32;
        let g = GRADIENTS[(hash(ix, iy, seed) >> 29) as usize];
        g.0 * (fx - dx as f32) + g.1 * (fy - dy as f32)
    };
    let (sx, sy) = (fade(fx), fade(fy));
    let top = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * sx;
    let bottom = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * sx;
    (top + (bottom - top) * sy) * std::f32::consts::SQRT_2
}

/// Fractal sum of [`gradient`] octaves, doubling the cell count each time.
/// `ridged` folds each octave to `1 - 2|n|`, for sharp crests and cracks.
fn fbm(
    u: f32,
    v: f32,
    cells: (u32, u32),
    octaves: u32,
    persistence: f32,
    ridged: bool,
    seed: u32,
) -> f32 {
    let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
    let mut c = cells;
    for o in 0..octaves {
        let n = gradient(u, v, c, seed.wrapping_add(o * 101));
        sum += amp * if ridged { 1.0 - 2.0 * n.abs() } else { n };
        norm += amp;
        amp *= persistence;
        c = (c.0 * 2, c.1 * 2);
    }
    sum / norm
}

/// Tiling Worley noise with one jittered point per cell: distance to the
/// nearest point (F1), to the second nearest (F2), both in cell units, and a
/// random value for the nearest point's cell.
fn worley(u: f32, v: f32, cells: u32, jitter: f32, seed: u32) -> (f32, f32, f32) {
    let (x, y) = (u * cells as f32, v * cells as f32);
    let (cx, cy) = (x.floor() as i64, y.floor() as i64);
    let (mut f1, mut f2, mut id) = (f32::INFINITY, f32::INFINITY, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (gx, gy) = (cx + dx, cy + dy);
            let (wx, wy) = (
                gx.rem_euclid(cells as i64) as u32,
                gy.rem_euclid(cells as i64) as u32,
            );
            let h = hash(wx, wy, seed);
            let px = gx as f32 + 0.5 + (unit(h) - 0.5) * jitter;
            let py = gy as f32 + 0.5 + (unit(hash(h, 7, seed)) - 0.5) * jitter;
            let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
            if d < f1 {
                f2 = f1;
                f1 = d;
                id = unit(hash(h, 13, seed));
            } else if d < f2 {
                f2 = d;
            }
        }
    }
    (f1, f2, id)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Bakes `f(u, v) -> [r, g, b, a]` (each `0..1`) into RGBA8 bytes.
fn bake(f: impl Fn(f32, f32) -> [f32; 4] + Sync) -> Vec<u8> {
    let mut bytes = vec![0u8; SIZE * SIZE * 4];
    // Rows in parallel: the bake is a few tens of milliseconds per texture
    // single-threaded, and start-up is already paying for world generation.
    let rows: Vec<(usize, Vec<u8>)> = std::thread::scope(|scope| {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(16);
        let f = &f;
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let mut out = Vec::new();
                    for y in (t..SIZE).step_by(threads) {
                        let mut row = vec![0u8; SIZE * 4];
                        for x in 0..SIZE {
                            let c = f(x as f32 / SIZE as f32, y as f32 / SIZE as f32);
                            for k in 0..4 {
                                row[x * 4 + k] = (c[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                            }
                        }
                        out.push((y, row));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("texture bake thread panicked"))
            .collect()
    });
    for (y, row) in rows {
        bytes[y * SIZE * 4..(y + 1) * SIZE * 4].copy_from_slice(&row);
    }
    bytes
}

/// The ground texture's channels at `(u, v)`.
pub fn ground_texel(u: f32, v: f32) -> [f32; 4] {
    // Soil grain: busy fbm, a little contrast.
    let grain = fbm(u, v, (16, 16), 5, 0.55, false, 11) * 0.5 + 0.5;
    let grain = smoothstep(0.15, 0.85, grain);

    // Grass tufts: clumps (ridged, fine) gated by a coarser clump mask, so
    // there are thick patches and thin ones.
    let clumps = fbm(u, v, (6, 6), 2, 0.5, false, 23) * 0.5 + 0.5;
    let blades = fbm(u, v, (48, 48), 2, 0.5, true, 29) * 0.5 + 0.5;
    let tufts = (blades * 0.7 + clumps * 0.6 - 0.25).clamp(0.0, 1.0);

    // Pebbles: inverted F1, so each stone is a dome; per-stone shade so
    // gravel reads as many stones rather than one bumpy sheet.
    let (f1, _, id) = worley(u, v, 40, 0.9, 37);
    let dome = (1.0 - f1 * 1.6).clamp(0.0, 1.0);
    let pebbles = dome.sqrt() * (0.55 + 0.45 * id);

    // Cracks: thin dark lines where two Worley cells meet, warped a little
    // by noise so they wander.
    let wu = u + fbm(u, v, (8, 8), 2, 0.5, false, 41) * 0.012;
    let wv = v + fbm(u, v, (8, 8), 2, 0.5, false, 43) * 0.012;
    let (c1, c2, _) = worley(wu, wv, 9, 0.85, 47);
    let cracks = 1.0 - smoothstep(0.0, 0.09, c2 - c1);

    [grain, tufts, pebbles, cracks]
}

/// The rock texture's channels at `(u, v)`.
pub fn rock_texel(u: f32, v: f32) -> [f32; 4] {
    // Strata: noise stretched far along `u`, so it forms layers across
    // `v` (the shader maps `v` to height on a cliff), plus ridged cracks.
    let layers = fbm(u, v, (2, 14), 4, 0.55, false, 53) * 0.5 + 0.5;
    let chips = fbm(u, v, (8, 8), 4, 0.5, true, 59) * 0.5 + 0.5;
    let strata = (layers * 0.75 + chips * 0.35 - 0.05).clamp(0.0, 1.0);

    // Asphalt: a mix of light and dark aggregate on a fine base.
    let (f1, _, id) = worley(u, v, 96, 1.0, 61);
    let stone = if id > 0.82 {
        1.0 - smoothstep(0.25, 0.45, f1)
    } else if id < 0.15 {
        -(1.0 - smoothstep(0.2, 0.4, f1))
    } else {
        0.0
    };
    let base = fbm(u, v, (64, 64), 2, 0.5, false, 67) * 0.5 + 0.5;
    let asphalt = (0.5 + stone * 0.35 + (base - 0.5) * 0.3).clamp(0.0, 1.0);

    // Sand ripples: a warped sine across `v`, crests sharpened.
    let warp = fbm(u, v, (3, 3), 3, 0.5, false, 71) * 0.9;
    let phase = (v * 22.0 + warp * 3.0) * std::f32::consts::TAU;
    let ripple = (phase.sin() * 0.5 + 0.5).powf(1.6);
    let ripples = ripple * 0.8 + (fbm(u, v, (32, 32), 2, 0.5, false, 73) * 0.5 + 0.5) * 0.2;

    // Stains: soft, large, low contrast.
    let stains = fbm(u, v, (3, 3), 4, 0.6, false, 79) * 0.5 + 0.5;

    [strata, asphalt, ripples, stains]
}

/// The baked textures, uploaded and ready to bind.
pub struct DetailTextures {
    pub ground: Texture2D,
    pub rock: Texture2D,
}

/// Uploads RGBA8 `bytes` as a mipmapped, repeating texture.
fn upload(bytes: &[u8]) -> Texture2D {
    let gl = unsafe { get_internal_gl() };
    let id = gl.quad_context.new_texture(
        miniquad::TextureAccess::Static,
        miniquad::TextureSource::Bytes(bytes),
        miniquad::TextureParams {
            kind: miniquad::TextureKind::Texture2D,
            format: miniquad::TextureFormat::RGBA8,
            wrap: miniquad::TextureWrap::Repeat,
            min_filter: miniquad::FilterMode::Linear,
            mag_filter: miniquad::FilterMode::Linear,
            mipmap_filter: miniquad::MipmapFilterMode::Linear,
            width: SIZE as u32,
            height: SIZE as u32,
            allocate_mipmaps: true,
            sample_count: 1,
        },
    );
    gl.quad_context.texture_generate_mipmaps(id);
    Texture2D::from_miniquad_texture(id)
}

impl DetailTextures {
    pub fn bake() -> Self {
        Self {
            ground: upload(&bake(ground_texel)),
            rock: upload(&bake(rock_texel)),
        }
    }
}

/// `--textures`: writes the baked textures out as PNGs for inspection.
pub fn export() {
    let _ = std::fs::create_dir_all("screenshots");
    for (name, f) in [
        ("ground", ground_texel as fn(f32, f32) -> [f32; 4]),
        ("rock", rock_texel),
    ] {
        let bytes = bake(f);
        for (k, channel) in ["r", "g", "b", "a"].iter().enumerate() {
            let mut image = Image::gen_image_color(SIZE as u16, SIZE as u16, BLACK);
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let v = bytes[(y * SIZE + x) * 4 + k] as f32 / 255.0;
                    image.set_pixel(x as u32, y as u32, Color::new(v, v, v, 1.0));
                }
            }
            let path = format!("screenshots/tex_{name}_{channel}.png");
            image.export_png(&path);
            println!("saved {path}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every channel tiles: shifting a lookup by one whole tile, either way
    /// on either axis, gives the same value - so the right edge continues
    /// into the left with no seam.
    #[test]
    fn the_textures_tile() {
        for f in [ground_texel as fn(f32, f32) -> [f32; 4], rock_texel] {
            for i in 0..24 {
                for j in 0..24 {
                    let (u, v) = (i as f32 / 24.0 + 0.013, j as f32 / 24.0 + 0.007);
                    let here = f(u, v);
                    for (du, dv) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
                        let there = f(u + du, v + dv);
                        for k in 0..4 {
                            assert!(
                                (here[k] - there[k]).abs() < 0.01,
                                "channel {k} at ({u}, {v}) shifted by ({du}, {dv}): {} vs {}",
                                here[k],
                                there[k]
                            );
                        }
                    }
                }
            }
        }
    }
}
