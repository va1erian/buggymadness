//! Deterministic noise primitives.
//!
//! Everything the world is built from - terrain shape, course layout, scenery -
//! comes out of these functions, so a given seed always produces the same map on
//! every machine. No floating point state is carried between calls; each sample
//! is a pure function of its coordinates and the seed.

/// SplitMix64: a small, high quality integer mixer.
///
/// Used both as a hash for lattice points and as the core of [`Rng`].
#[inline]
fn mix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Hashes a 2D lattice point to a value in `[-1, 1]`.
#[inline]
fn hash_lattice(x: i32, y: i32, seed: u64) -> f32 {
    let key = (x as i64 as u64).wrapping_mul(0xA24B_AED4_963E_E407)
        ^ (y as i64 as u64).wrapping_mul(0x9FB2_1C65_1E98_DF25)
        ^ seed;
    // Take 24 bits of the mixed value so the result is exactly representable.
    let bits = (mix64(key) >> 40) as u32;
    (bits as f32 / ((1 << 24) as f32 - 1.0)) * 2.0 - 1.0
}

/// Quintic smoothstep `6t^5 - 15t^4 + 10t^3`.
///
/// Its first *and* second derivatives vanish at 0 and 1, so interpolated noise
/// has a continuous slope - important here because the terrain slope is what the
/// suspension actually drives over.
#[inline]
fn smootherstep(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Smoothly interpolated value noise in `[-1, 1]`, one unit per lattice cell.
pub fn value_noise(x: f32, y: f32, seed: u64) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let ix = x0 as i32;
    let iy = y0 as i32;

    let tx = smootherstep(x - x0);
    let ty = smootherstep(y - y0);

    let n00 = hash_lattice(ix, iy, seed);
    let n10 = hash_lattice(ix + 1, iy, seed);
    let n01 = hash_lattice(ix, iy + 1, seed);
    let n11 = hash_lattice(ix + 1, iy + 1, seed);

    let top = n00 + (n10 - n00) * tx;
    let bottom = n01 + (n11 - n01) * tx;
    top + (bottom - top) * ty
}

/// Fractional Brownian motion: `octaves` layers of value noise, each one twice
/// as detailed and `gain` times quieter than the last.
///
/// The result is normalised so it stays roughly within `[-1, 1]` regardless of
/// how many octaves are requested.
pub fn fbm(x: f32, y: f32, seed: u64, octaves: u32, gain: f32) -> f32 {
    let mut sum = 0.0;
    let mut amplitude = 1.0;
    let mut normaliser = 0.0;
    let mut fx = x;
    let mut fy = y;

    for octave in 0..octaves {
        sum += value_noise(fx, fy, seed ^ (octave as u64).wrapping_mul(0x51_7C_C1_B7)) * amplitude;
        normaliser += amplitude;
        amplitude *= gain;
        // A non-integer lacunarity keeps octave features from stacking into
        // visible grid-aligned ridges.
        fx = fx * 2.037 + 71.3;
        fy = fy * 2.037 - 19.7;
    }

    sum / normaliser.max(1e-6)
}

/// A tiny deterministic random number generator for one-off world layout
/// decisions (flag placement, scenery scattering, random seeds).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // Offset so `Rng::new(s)` and terrain sampling with the same seed do not
        // share a stream.
        Self(seed ^ 0xDEAD_BEEF_CAFE_F00D)
    }

    /// Seeds from the system clock, for "give me any map" requests.
    pub fn from_clock() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678);
        Self::new(nanos)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix64(self.0)
    }

    /// Uniform float in `[0, 1)`.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1 << 24) as f32
    }

    /// Uniform float in `[min, max)`.
    pub fn range(&mut self, min: f32, max: f32) -> f32 {
        min + self.next_f32() * (max - min)
    }
}
