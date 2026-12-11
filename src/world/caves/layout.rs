//! Laying out each tunnel's bore: which look it gets, where its chambers,
//! pillars and pool go, and what lights it.

use macroquad::math::{Vec2, Vec3};

use super::field::Fitting;
use super::*;
use crate::noise::Rng;
use crate::terrain::Terrain;
use crate::world::structures::{Structure, HALF_WIDTH};
use crate::world::Overlay;

const SALT: u64 = 0xB0E5_CA7E_0000_0001;
/// How often a tunnel found in the natural ground, rather than bored through
/// a cave's massif, is left as unlined rock, `0..=1`.
const ROCK_CHANCE: f32 = 0.5;
/// Least natural cover over a tunnel's road, across most of its length, for
/// it to be left as rock, in metres: a rough bore needs more headroom than a
/// lining's crown, and the rock over it.
const ROCK_COVER: f32 = 9.0;
/// Shortest tunnel left as rock, in metres: two stubs and some rock between.
const ROCK_LENGTH: f32 = 60.0;
/// The lowest chamber worth opening, crown over road, in metres.
const LOWEST_CHAMBER: f32 = 11.0;
/// Spacing of the lamp posts along a lamp-lit bore, in metres.
const LAMP_EVERY: f32 = 16.0;

/// Gives every tunnel among `structures` its inside: a cave's when it runs
/// under a cave set piece's massif, otherwise rock or the classic lining by
/// the seed. A rock tunnel's floor is stamped into `overlay` across its
/// chambers. Run on the circuit's tunnels once they are stamped.
pub(crate) fn bore_tunnels(terrain: &Terrain, structures: &mut [Structure], overlay: &mut Overlay) {
    for (index, structure) in structures.iter_mut().enumerate() {
        if !structure.is_tunnel() || structure.sections.len() < 4 {
            continue;
        }
        let mut rng = Rng::new(terrain.seed ^ SALT ^ (index as u64 + 1).wrapping_mul(0x9E37));
        let site = terrain
            .circuit_features()
            .iter()
            .filter_map(|f| f.cave.as_ref().map(|c| (f, c)))
            .find(|(f, _)| {
                let mid = &structure.sections[structure.sections.len() / 2];
                f.zone.contains(mid.pos, 0.0)
            });
        let frames = Frames::new(&structure.sections);
        let (style, light) = match site {
            Some((_, site)) => (site.style, site.light),
            None => {
                let roll = rng.next_f32();
                let light = if rng.next_f32() < 0.5 {
                    Light::Lamps
                } else {
                    Light::Crystals
                };
                if roll < ROCK_CHANCE && rock_worthy(terrain, &frames) {
                    (Style::Rock, light)
                } else {
                    (Style::Lined, Light::Lamps)
                }
            }
        };
        if style == Style::Lined || frames.length() < ROCK_LENGTH {
            continue;
        }
        let bore = Bore::lay_out(terrain, frames, style, light, &mut rng);
        bore.stamp_floor(overlay);
        structure.set_cave(bore);
    }
}

/// Whether a natural tunnel has the cover over most of its length for a
/// rough bore.
fn rock_worthy(terrain: &Terrain, frames: &Frames) -> bool {
    let length = frames.length();
    if length < ROCK_LENGTH {
        return false;
    }
    let (mut deep, mut count) = (0, 0);
    let mut s = STUB;
    while s < length - STUB {
        let f = frames.at(s);
        let cover = [-HALF_WIDTH - 3.0, 0.0, HALF_WIDTH + 3.0]
            .iter()
            .map(|&l| {
                let p = f.pos + f.normal * l;
                terrain.natural_height(p.x, p.y) - f.height
            })
            .fold(f32::INFINITY, f32::min);
        deep += usize::from(cover >= ROCK_COVER);
        count += 1;
        s += 4.0;
    }
    count > 0 && deep * 10 >= count * 7
}

impl Bore {
    /// Lays a bore of `style` out along `frames`, under `terrain`'s hill.
    fn lay_out(
        terrain: &Terrain,
        frames: Frames,
        style: Style,
        light: Light,
        rng: &mut Rng,
    ) -> Self {
        let length = frames.length();
        let mut bore = Bore {
            style,
            light,
            seed: rng.next_u64(),
            frames,
            half_width: rng.range(10.8, 12.2),
            crown: rng.range(8.0, 9.4),
            chambers: Vec::new(),
            pillars: Vec::new(),
            pool: None,
            fixtures: Vec::new(),
            lateral: 0.0,
            height: 0.0,
            ceiling: Vec::new(),
            reach: Vec::new(),
            clear: Vec::new(),
            walls: Vec::new(),
        };
        // The ceiling first, over a grid as wide as the widest chamber could
        // be, so the chambers can be fitted under it.
        bore.lateral = ((HALF_WIDTH + 34.0) / GRID_L).ceil() * GRID_L;
        bore.sample_ceiling(terrain);
        let (lo, hi) = (STUB + 22.0, length - STUB - 22.0);
        match style {
            Style::Lined | Style::Rock => {}
            Style::Chamber => {
                let a = rng.range(35.0, 60.0).min((hi - lo) * 0.5);
                let chamber = Chamber {
                    s: 0.0,
                    l: rng.range(-4.0, 4.0),
                    y: 0.0,
                    radii: Vec3::new(a, rng.range(16.0, 30.0), rng.range(18.0, 30.0)),
                };
                bore.chambers = bore.place(vec![chamber], 0.0, (lo, hi));
            }
            Style::Chain => {
                let count = if rng.next_f32() < 0.5 { 3 } else { 4 };
                let mut chain = Vec::new();
                for k in 0..count {
                    let side = if k % 2 == 0 { 1.0 } else { -1.0 };
                    chain.push(Chamber {
                        s: 0.0,
                        l: side * rng.range(2.0, 6.0),
                        y: 0.0,
                        radii: Vec3::new(
                            rng.range(17.0, 26.0),
                            rng.range(13.0, 22.0),
                            rng.range(13.0, 22.0),
                        ),
                    });
                }
                let gap = rng.range(8.0, 16.0);
                bore.chambers = bore.place(chain, gap, (lo, hi));
                bore.pillars = bore.stand_pillars(rng);
            }
            Style::Pool => {
                let side = if rng.next_f32() < 0.5 { 1.0 } else { -1.0 };
                let b = rng.range(23.0, 30.0);
                let a = rng.range(36.0, 55.0).min((hi - lo) * 0.5);
                let chamber = Chamber {
                    s: 0.0,
                    l: side * b * 0.3,
                    y: 0.0,
                    radii: Vec3::new(a, b, rng.range(16.0, 26.0)),
                };
                bore.chambers = bore.place(vec![chamber], 0.0, (lo, hi));
                if let Some(c) = bore.chambers.first().copied() {
                    let half =
                        Vec2::new((a * 0.55).min(rng.range(15.0, 24.0)), rng.range(5.0, 7.0));
                    bore.pool = Some(Pool {
                        s: c.s,
                        l: side * (HALF_WIDTH + 3.5 + half.y),
                        half,
                        depth: 3.2,
                        level: -0.5,
                    });
                }
            }
        }
        // A cave whose hill turned out too thin for any chamber is a rough
        // bore all the same.
        if bore.chambers.is_empty() {
            bore.style = Style::Rock;
        }
        // The grid shrinks to what the bore and its chambers need.
        let reach = bore
            .chambers
            .iter()
            .map(|c| c.l.abs() + c.radii.y)
            .fold(bore.half_width, f32::max);
        bore.lateral = ((reach + 5.0) / GRID_L).ceil() * GRID_L;
        bore.height = bore
            .chambers
            .iter()
            .map(|c| c.top())
            .fold(bore.crown, f32::max)
            + 4.0;
        bore.sample_ceiling(terrain);
        bore.survey();
        bore.fixtures = bore.fit_out(rng);
        bore.walls = bore.slice();
        bore
    }

    /// Fills [`Self::ceiling`] from the hill over the grid.
    fn sample_ceiling(&mut self, terrain: &Terrain) {
        let rows = (self.length() / GRID_S).ceil() as usize + 1;
        let cols = self.columns();
        self.ceiling = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            let s = r as f32 * GRID_S;
            let f = self.frames.at(s);
            for c in 0..cols {
                let l = c as f32 * GRID_L - self.lateral;
                let p = f.pos + f.normal * l;
                self.ceiling
                    .push(terrain.natural_height(p.x, p.y) - f.height - ROOF);
            }
        }
    }

    /// Lowest ceiling over the box `s0..s1` along and `l0..l1` across.
    fn lowest_ceiling(&self, (s0, s1): (f32, f32), (l0, l1): (f32, f32)) -> f32 {
        let mut low = f32::INFINITY;
        let mut s = s0;
        while s <= s1 + 0.01 {
            let mut l = l0;
            while l <= l1 + 0.01 {
                low = low.min(self.ceiling_at(s, l));
                l += GRID_L;
            }
            s += GRID_S;
        }
        low
    }

    /// `chain` set end to end, `gap` apart, where the hill stands highest
    /// between `lo` and `hi` along; each chamber's crown brought down under
    /// the ceiling, and any left too low to be worth it (or past `hi`)
    /// dropped.
    fn place(&self, mut chain: Vec<Chamber>, gap: f32, (lo, hi): (f32, f32)) -> Vec<Chamber> {
        loop {
            let total: f32 = chain.iter().map(|c| 2.0 * c.radii.x).sum::<f32>()
                + gap * chain.len().saturating_sub(1) as f32;
            if chain.is_empty() || total <= hi - lo {
                break;
            }
            if chain.len() == 1 {
                let a = (hi - lo) * 0.5;
                chain[0].radii.x = a;
                if a < 18.0 {
                    return Vec::new();
                }
                break;
            }
            chain.pop();
        }
        let total: f32 = chain.iter().map(|c| 2.0 * c.radii.x).sum::<f32>()
            + gap * chain.len().saturating_sub(1) as f32;
        // Where the chain's run has the most rock over it.
        let mut best = (f32::NEG_INFINITY, lo);
        let mut start = lo;
        while start + total <= hi + 0.01 {
            let low = self.lowest_ceiling((start, start + total), (-20.0, 20.0));
            if low > best.0 {
                best = (low, start);
            }
            start += GRID_S;
        }
        let mut s = best.1;
        let mut placed = Vec::new();
        for mut c in chain {
            c.s = s + c.radii.x;
            s += 2.0 * c.radii.x + gap;
            let across = (c.l - c.radii.y, c.l + c.radii.y);
            let room = self.lowest_ceiling((c.s - c.radii.x, c.s + c.radii.x), across) - 1.5;
            let top = (c.radii.z).min(room);
            if top < LOWEST_CHAMBER {
                continue;
            }
            c.radii.z = top * 0.78;
            c.y = top - c.radii.z;
            placed.push(c);
        }
        placed
    }

    /// Rock pillars stood in the chambers either side of the road, clear of
    /// its channel.
    fn stand_pillars(&self, rng: &mut Rng) -> Vec<Pillar> {
        let mut pillars = Vec::new();
        for c in &self.chambers {
            for side in [-1.0f32, 1.0] {
                // The floor's reach this side, at the chamber's middle.
                let reach = side * c.l + c.radii.y * 0.9;
                for _ in 0..2 {
                    let radius = rng.range(1.6, 3.0);
                    let (near, far) = (HALF_WIDTH + 2.4 + radius, reach - radius - 3.0);
                    if far <= near {
                        continue;
                    }
                    let pillar = Pillar {
                        s: c.s + rng.range(-0.55, 0.55) * c.radii.x,
                        l: side * rng.range(near, far),
                        radius,
                    };
                    let crowded = pillars.iter().any(|p: &Pillar| {
                        Vec2::new(p.s - pillar.s, p.l - pillar.l).length()
                            < p.radius + pillar.radius + 5.0
                    });
                    if !crowded {
                        pillars.push(pillar);
                    }
                }
            }
        }
        pillars
    }

    /// The lamps or crystals that light it.
    fn fit_out(&self, rng: &mut Rng) -> Vec<Fixture> {
        let mut out = Vec::new();
        let length = self.length();
        match self.light {
            Light::Lamps => {
                let mut s = STUB + 6.0;
                let mut side = 1.0;
                while s < length - STUB - 4.0 {
                    out.push(Fixture {
                        fitting: Fitting::Post,
                        at: Vec3::new(s, side * (HALF_WIDTH + 0.45), 0.0),
                        facing: Vec3::new(0.0, -side, 0.0),
                        size: 1.0,
                    });
                    side = -side;
                    s += LAMP_EVERY * 0.5;
                }
                for c in &self.chambers {
                    let count = 4 + (c.radii.x * c.radii.y / 220.0) as usize;
                    for _ in 0..count.min(10) {
                        if let Some(spot) = self.on_wall(c, rng, 3.0) {
                            out.push(Fixture {
                                fitting: Fitting::Flood,
                                size: 1.0,
                                ..spot
                            });
                        }
                    }
                }
            }
            Light::Crystals => {
                for c in &self.chambers {
                    let count = 6 + (c.radii.x * c.radii.y / 120.0) as usize;
                    for _ in 0..count.min(16) {
                        if let Some(spot) = self.on_wall(c, rng, 0.0) {
                            out.push(spot);
                        }
                    }
                }
                // And along the bore, a cluster every so often either side.
                let mut s = STUB + FLARE_IN;
                while s < length - STUB - FLARE_IN {
                    let bore = Chamber {
                        s,
                        l: 0.0,
                        y: 3.5,
                        radii: Vec3::new(4.0, 4.0, 4.0),
                    };
                    if let Some(spot) = self.on_wall(&bore, rng, 1.0) {
                        out.push(spot);
                    }
                    s += rng.range(12.0, 22.0);
                }
            }
        }
        out
    }

    /// A spot on the rock round `chamber`, found by marching out from inside
    /// it along a seeded direction: a crystal cluster there, at least `lowest`
    /// over the road, and never over the road's own channel.
    fn on_wall(&self, chamber: &Chamber, rng: &mut Rng, lowest: f32) -> Option<Fixture> {
        let origin = Vec3::new(chamber.s, chamber.l, chamber.y.max(2.5) + 1.0);
        let dir = Vec3::new(
            rng.range(-0.8, 0.8),
            rng.range(-1.0, 1.0),
            rng.range(-0.2, 1.0),
        )
        .normalize_or(Vec3::Z);
        let size = rng.range(0.5, 1.0);
        if self.density(origin.x, origin.y, origin.z) > 0.0 {
            return None;
        }
        let mut t = 0.0;
        let step = 0.5;
        while t < 70.0 {
            let p = origin + dir * (t + step);
            if p.x < STUB + 2.0 || p.x > self.length() - STUB - 2.0 {
                return None;
            }
            if self.density(p.x, p.y, p.z) > 0.0 {
                // Narrow it down to the surface.
                let (mut a, mut b) = (t, t + step);
                for _ in 0..6 {
                    let m = (a + b) * 0.5;
                    let q = origin + dir * m;
                    if self.density(q.x, q.y, q.z) > 0.0 {
                        b = m;
                    } else {
                        a = m;
                    }
                }
                let at = origin + dir * a;
                let over_road = at.y.abs() < HALF_WIDTH + 2.0;
                if at.z < lowest || (over_road && at.z < 7.0) {
                    return None;
                }
                let facing = -self.gradient(at.x, at.y, at.z).normalize_or(-dir);
                return Some(Fixture {
                    fitting: Fitting::Crystals,
                    at,
                    facing,
                    size,
                });
            }
            t += step;
        }
        None
    }
}

/// How far into the rock past a stub the bore's crystals start, in metres.
const FLARE_IN: f32 = 10.0;
