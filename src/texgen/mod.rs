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
//! - **cave** - miniscent's own rock, for cave walls: `r` its height (which
//!   its colour follows), `g` broad lumps, `b` fine grain, `a` ridges.
//!
//! Each texture is a plain-text recipe, as in miniscent, in
//! `assets/textures/*.recipe` - see [`recipe`] for the language. The recipes
//! are built into the executable, deflated (`build.rs`); a copy of `assets/textures` beside the
//! working directory overrides them, so a recipe can be edited and seen
//! (`--textures` exports the channels as PNGs) without a rebuild.
//!
//! Every operator tiles: the lattice of each noise wraps at a whole number of
//! cells across the tile, so a texture repeats seamlessly under `Repeat`
//! wrapping. Textures are uploaded with mipmaps, so they never shimmer at a
//! distance the way per-pixel shader noise did.

use macroquad::miniquad;
use macroquad::prelude::*;

pub mod recipe;

use crate::embedded::{embedded, Embedded};
use recipe::Recipe;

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
pub(crate) fn fbm(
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
pub(crate) fn worley(u: f32, v: f32, cells: u32, jitter: f32, seed: u32) -> (f32, f32, f32) {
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

pub(crate) fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The recipes built into the executable, compressed, by name.
const BUILT_IN: [(&str, Embedded); 3] = [
    ("ground", embedded!("ground.recipe")),
    ("rock", embedded!("rock.recipe")),
    ("cave", embedded!("cave.recipe")),
];

/// The recipe called `name`: `assets/textures/<name>.recipe` from the
/// working directory if there is one and it reads cleanly, the built-in one
/// otherwise. A broken override is reported and skipped, never fatal.
pub fn load(name: &str) -> Recipe {
    let built_in = BUILT_IN
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, packed)| packed.text())
        .unwrap_or_else(|| panic!("no built-in texture recipe called `{name}`"));
    let path = format!("assets/textures/{name}.recipe");
    if let Ok(text) = std::fs::read_to_string(&path) {
        if text != built_in {
            match recipe::parse(&text) {
                Ok(recipe) => return recipe,
                Err(error) => eprintln!("{path}: {error} - using the built-in recipe"),
            }
        }
    }
    recipe::parse(&built_in).unwrap_or_else(|error| panic!("built-in recipe `{name}`: {error}"))
}

/// Bakes a recipe into RGBA8 bytes, `recipe.size` texels square.
fn bake(recipe: &Recipe) -> Vec<u8> {
    let size = recipe.size;
    let f = |u: f32, v: f32| recipe.texel(u, v);
    let mut bytes = vec![0u8; size * size * 4];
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
                    for y in (t..size).step_by(threads) {
                        let mut row = vec![0u8; size * 4];
                        for x in 0..size {
                            let c = f(x as f32 / size as f32, y as f32 / size as f32);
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
        bytes[y * size * 4..(y + 1) * size * 4].copy_from_slice(&row);
    }
    bytes
}

/// The baked textures, uploaded and ready to bind.
pub struct DetailTextures {
    pub ground: Texture2D,
    pub rock: Texture2D,
    pub cave: Texture2D,
}

/// Uploads RGBA8 `bytes`, `size` texels square, as a mipmapped, repeating
/// texture.
fn upload(bytes: &[u8], size: usize) -> Texture2D {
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
            width: size as u32,
            height: size as u32,
            allocate_mipmaps: true,
            sample_count: 1,
        },
    );
    gl.quad_context.texture_generate_mipmaps(id);
    Texture2D::from_miniquad_texture(id)
}

impl DetailTextures {
    pub fn bake() -> Self {
        let [ground, rock, cave] = ["ground", "rock", "cave"].map(|name| {
            let recipe = load(name);
            upload(&bake(&recipe), recipe.size)
        });
        Self { ground, rock, cave }
    }
}

/// `--textures`: writes the baked textures out as PNGs for inspection.
pub fn export() {
    let _ = std::fs::create_dir_all("screenshots");
    for (name, _) in BUILT_IN {
        let recipe = load(name);
        let (bytes, size) = (bake(&recipe), recipe.size);
        for (k, channel) in ["r", "g", "b", "a"].iter().enumerate() {
            let mut image = Image::gen_image_color(size as u16, size as u16, BLACK);
            for y in 0..size {
                for x in 0..size {
                    let v = bytes[(y * size + x) * 4 + k] as f32 / 255.0;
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
mod tests;
