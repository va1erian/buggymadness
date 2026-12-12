//! A bore's density field: rock where it is positive, open where negative.

use macroquad::math::{Vec2, Vec3};

use super::{Frames, Light, Style, STUB};
use crate::world::structures::{Wall, HALF_WIDTH};

/// Spacing of the grid the field is sampled on - along, across and up - in
/// metres: the mesh's cell size, and the walls' and floor's resolution.
pub(crate) const GRID_S: f32 = 3.0;
pub(crate) const GRID_L: f32 = 2.5;
pub(crate) const GRID_Y: f32 = 2.5;
/// How far the floor beside the road stands under the road's own surface,
/// in metres - and how far further the mesh's floor dips under the
/// carriageway, where the road's own ribbon covers it.
const FLOOR_DROP: f32 = 0.12;
const UNDER_ROAD: f32 = 0.35;
/// The channel always kept open round the road: across it, out to the
/// carriageway and a little more, and up from it, in metres.
const CHANNEL_HALF_WIDTH: f32 = HALF_WIDTH + 0.7;
const CHANNEL_CLEAR: f32 = 6.0;
/// Where the floor and the bore end, under the road: deep enough that the
/// mesh closes under the carriageway.
const BELOW: f32 = 3.0;
/// The bore's shape in the lined stubs: just round the lining's outer face.
const STUB_SHAPE: (f32, f32) = (HALF_WIDTH + 1.1, 7.2);
/// Over how far past each stub the bore widens and roughens to its own
/// shape, in metres.
const FLARE: f32 = 14.0;

/// One cavern: an ellipsoid centred `y` over the road at `(s, l)`, with its
/// half-extents along, across and up.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Chamber {
    pub(crate) s: f32,
    pub(crate) l: f32,
    pub(crate) y: f32,
    pub(crate) radii: Vec3,
}

impl Chamber {
    /// Height of its crown over the road, in metres.
    pub(crate) fn top(&self) -> f32 {
        self.y + self.radii.z
    }
}

/// A column of rock left standing in a chamber.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pillar {
    pub(crate) s: f32,
    pub(crate) l: f32,
    pub(crate) radius: f32,
}

/// An underground pool beside the road: an elliptic basin, its half-extents
/// along and across, with water standing `level` under the road.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pool {
    pub(crate) s: f32,
    pub(crate) l: f32,
    pub(crate) half: Vec2,
    pub(crate) depth: f32,
    pub(crate) level: f32,
}

impl Pool {
    /// `0` at the pool's centre, `1` on its rim.
    pub(crate) fn rim(&self, s: f32, l: f32) -> f32 {
        Vec2::new((s - self.s) / self.half.x, (l - self.l) / self.half.y).length()
    }
}

/// What a [`Fixture`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fitting {
    /// A lamp on a post at the road's edge, its arm over the road.
    Post,
    /// A floodlight bolted to a chamber's wall.
    Flood,
    /// A cluster of glowing crystals growing out of the rock.
    Crystals,
}

/// Something fixed on the rock or by the road, in the tunnel's frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fixture {
    pub(crate) fitting: Fitting,
    pub(crate) at: Vec3,
    /// The way it faces, out of the rock, in the tunnel's frame.
    pub(crate) facing: Vec3,
    /// How big, `0..1`.
    pub(crate) size: f32,
}

/// A tunnel's inside: see the module doc of [`super`].
#[derive(Clone, Debug)]
pub(crate) struct Bore {
    pub(crate) style: Style,
    pub(crate) light: Light,
    pub(crate) seed: u64,
    pub(crate) frames: Frames,
    /// Half-width and crown of the plain bore between chambers, in metres.
    pub(crate) half_width: f32,
    pub(crate) crown: f32,
    pub(crate) chambers: Vec<Chamber>,
    pub(crate) pillars: Vec<Pillar>,
    pub(crate) pool: Option<Pool>,
    pub(crate) fixtures: Vec<Fixture>,
    /// How far across either side the grid the field is meshed on reaches.
    pub(crate) lateral: f32,
    /// How high over the road it reaches.
    pub(crate) height: f32,
    /// The hill's surface less [`super::ROOF`] over the road, every
    /// [`GRID_S`] along and [`GRID_L`] across from `-lateral`: the ceiling no
    /// cavern may rise through.
    pub(crate) ceiling: Vec<f32>,
    /// Every [`GRID_S`] along: how far the open floor reaches either side
    /// of the road at road height (the nearer side negative), and how much
    /// headroom the carriageway has.
    pub(crate) reach: Vec<(f32, f32)>,
    pub(crate) clear: Vec<f32>,
    /// The bore's slice at road height, as walls.
    pub(crate) walls: Vec<Wall>,
}

/// `t` eased from 0 to 1, clamped.
fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The smooth union of two distances, rounded over `k`.
fn smooth_min(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Distance outside a box across `l` and up `y` - from `-BELOW` to `top`,
/// `half` either side - with corners rounded off over `round`.
fn rounded_box(l: f32, y: f32, half: f32, top: f32, round: f32) -> f32 {
    let centre = (top - BELOW) * 0.5;
    let half_height = (top + BELOW) * 0.5;
    let q = Vec2::new(
        l.abs() - half + round,
        (y - centre).abs() - half_height + round,
    );
    q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - round
}

fn hash3(x: i32, y: i32, z: i32, seed: u64) -> f32 {
    let mut h = seed
        ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// Smooth value noise in 3D, `0..1`.
pub(crate) fn noise3(p: Vec3, seed: u64) -> f32 {
    let f = p.floor();
    let t = p - f;
    let t = t * t * (Vec3::splat(3.0) - 2.0 * t);
    let (x, y, z) = (f.x as i32, f.y as i32, f.z as i32);
    let corner = |dx: i32, dy: i32, dz: i32| hash3(x + dx, y + dy, z + dz, seed);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), t.x);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), t.x);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), t.x);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), t.x);
    lerp(lerp(x00, x10, t.y), lerp(x01, x11, t.y), t.z)
}

impl Bore {
    pub(crate) fn length(&self) -> f32 {
        self.frames.length()
    }

    /// How far `s` is into the rock proper, `0` in the lined stubs and `1`
    /// once the bore has flared to its own shape.
    pub(crate) fn inside(&self, s: f32) -> f32 {
        let from_end = s.min(self.length() - s);
        smoothstep((from_end - STUB) / FLARE)
    }

    /// The ceiling over `(s, l)`, read from [`Self::ceiling`].
    pub(crate) fn ceiling_at(&self, s: f32, l: f32) -> f32 {
        let cols = self.columns();
        let rows = self.ceiling.len() / cols;
        let fs = (s / GRID_S).clamp(0.0, (rows - 1) as f32);
        let fl = ((l + self.lateral) / GRID_L).clamp(0.0, (cols - 1) as f32);
        let (r, c) = ((fs as usize).min(rows - 2), (fl as usize).min(cols - 2));
        let (ts, tl) = (fs - r as f32, fl - c as f32);
        let at = |r: usize, c: usize| self.ceiling[r * cols + c];
        let near = at(r, c) + (at(r, c + 1) - at(r, c)) * tl;
        let far = at(r + 1, c) + (at(r + 1, c + 1) - at(r + 1, c)) * tl;
        near + (far - near) * ts
    }

    /// Columns of [`Self::ceiling`] across.
    pub(crate) fn columns(&self) -> usize {
        (2.0 * self.lateral / GRID_L).round() as usize + 1
    }

    /// The floor's height at `(s, l)` over the road, as stamped: just under
    /// the road beside it, a little uneven further out, down into the pool.
    pub(crate) fn floor(&self, s: f32, l: f32) -> f32 {
        let out = l.abs() - HALF_WIDTH - 1.0;
        let bump = noise3(Vec3::new(s / 6.0, l / 6.0, 0.5), self.seed ^ 0xF100) * 0.6;
        let mut floor = -FLOOR_DROP + bump * smoothstep(out / 5.0);
        if let Some(pool) = &self.pool {
            let k = pool.rim(s, l);
            // A low lip round the water, then the basin.
            floor += 0.45 * (1.0 - smoothstep((k - 1.05).abs() / 0.2));
            floor -= pool.depth * (1.0 - smoothstep((k - 0.65) / 0.35));
        }
        floor
    }

    /// The floor as the mesh draws it: [`Self::floor`], dipping out of
    /// sight under the carriageway.
    fn mesh_floor(&self, s: f32, l: f32) -> f32 {
        self.floor(s, l) - UNDER_ROAD * (1.0 - smoothstep(l.abs() - HALF_WIDTH))
    }

    /// The field at `(s, l, y)` with nothing stood in it: the bore and the
    /// chambers, roughened, the road's channel kept open, between the floor
    /// and the ceiling.
    fn open(&self, s: f32, l: f32, y: f32) -> f32 {
        let inside = self.inside(s);
        let half = STUB_SHAPE.0 + (self.half_width - STUB_SHAPE.0) * inside;
        let crown = STUB_SHAPE.1 + (self.crown - STUB_SHAPE.1) * inside;
        let mut d = rounded_box(l, y, half, crown, 3.0);
        for c in &self.chambers {
            let q = Vec3::new(s - c.s, l - c.l, y - c.y) / c.radii;
            let e = (q.length() - 1.0) * c.radii.min_element();
            d = smooth_min(d, e, 5.0);
        }
        let p = Vec3::new(s, l, y);
        let rough = (noise3(p / 7.5, self.seed) - 0.5) * 4.6
            + (noise3(p / 2.9, self.seed ^ 0x77) - 0.5) * 1.6;
        d + rough * inside
    }

    /// The density at `(s, l, y)`: positive in rock.
    pub(crate) fn density(&self, s: f32, l: f32, y: f32) -> f32 {
        self.rock(s, l, y, true)
    }

    /// [`Self::density`], with or without the pillars stood in it.
    pub(crate) fn rock(&self, s: f32, l: f32, y: f32, pillars: bool) -> f32 {
        let mut d = self.open(s, l, y);
        for pillar in self.pillars.iter().filter(|_| pillars) {
            let away = Vec2::new(s - pillar.s, l - pillar.l).length();
            let wobble = (noise3(Vec3::new(s, l, y) / 2.0, self.seed ^ 0x9) - 0.5) * 0.9;
            // Flared into the floor and the roof.
            let flare = 1.0 + 0.5 * smoothstep((1.5 - y) / 2.0);
            d = d.max(pillar.radius * flare + wobble - away);
        }
        let channel = rounded_box(l, y, CHANNEL_HALF_WIDTH, CHANNEL_CLEAR, 2.5);
        d = d.min(channel);
        d = d.max(self.mesh_floor(s, l) - y);
        d.max(y - self.ceiling_at(s, l))
    }

    /// The gradient of [`Self::density`], by central differences.
    pub(crate) fn gradient(&self, s: f32, l: f32, y: f32) -> Vec3 {
        let e = 0.4;
        Vec3::new(
            self.density(s + e, l, y) - self.density(s - e, l, y),
            self.density(s, l + e, y) - self.density(s, l - e, y),
            self.density(s, l, y + e) - self.density(s, l, y - e),
        ) / (2.0 * e)
    }

    /// The row of [`Self::reach`] and [`Self::clear`] for `s`.
    fn row(&self, s: f32) -> usize {
        ((s / GRID_S).round().max(0.0) as usize).min(self.reach.len().saturating_sub(1))
    }

    /// Whether `lateral` at `s` is on the cavern's floor: inside the reach of
    /// its open floor, give or take a metre.
    pub(crate) fn holds(&self, s: f32, lateral: f32) -> bool {
        let rows = [self.row(s - GRID_S * 0.5), self.row(s + GRID_S * 0.5)];
        rows.iter().any(|&r| {
            let (lo, hi) = self.reach[r];
            lateral >= lo - 1.5 && lateral <= hi + 1.5
        })
    }

    /// The widest the open floor reaches either side, in metres.
    pub(crate) fn widest(&self) -> f32 {
        self.reach
            .iter()
            .map(|&(lo, hi)| (-lo).max(hi))
            .fold(0.0, f32::max)
    }

    /// Headroom over the carriageway at `s`, in metres.
    pub(crate) fn clear_at(&self, s: f32) -> f32 {
        self.clear[self.row(s)]
    }
}
