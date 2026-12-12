//! How often the track's features appear, and how long the lap is: the generation parameters.
//!
//! Where [`WorldScale`] sizes the land, these decide what the track is built
//! with: how long a lap the circuit aims for, how often it is a figure
//! eight or holds a cave, which set pieces and how many towns it may take,
//! how many tunnels, bridges and side roads, whether a narrow river is
//! jumped, and how much of it is dirt. Like the scale, each is read once,
//! when a world is generated, and travels with it: [`Terrain`] keeps the
//! [`WorldSpec`] it was built from, and every generator reads its knobs from
//! there - never from a global, since the track picker grows several worlds
//! at once on worker threads.
//!
//! [`GenParams::DEFAULT`] is the game as it shipped, to the bit: a world
//! generated with it is the same world it always was. The custom generation
//! screen and the tuning panel's "Generation" group edit the knobs for the
//! next world; `--gen <preset>` and `--gen-params key=value,...` override them
//! from the command line.
//!
//! [`Terrain`]: crate::terrain::Terrain

use std::sync::RwLock;

use super::WorldScale;

/// What the track is built with. See the module docs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GenParams {
    /// Lap length the circuit aims for, in metres. Candidate loops and
    /// figure eights are sized in proportion.
    pub lap_length: f32,
    /// Chance a seed lays its lap out as a figure eight, `0..=1`.
    pub crossing_chance: f32,
    /// Chance a lap tries for a cave, `0..=1`.
    pub cave_chance: f32,
    /// Most towns (a city, a town and villages) along the lap.
    pub max_towns: usize,
    /// Whether the lap may take each of the set pieces.
    pub switchbacks: bool,
    pub hairpin: bool,
    pub corkscrew: bool,
    /// Most tunnels through natural hills (a cave is always bored).
    pub max_tunnels: usize,
    /// Most bridges over dry ground (a river is always bridged or jumped).
    pub max_bridges: usize,
    /// Shortest tunnel worth boring, in metres.
    pub min_tunnel: f32,
    /// Least hill over the road for a tunnel rather than a cutting, metres.
    pub tunnel_cover: f32,
    /// Whether a narrow river on a straight is jumped rather than bridged.
    pub jumps: bool,
    /// Most side roads forking off the lap.
    pub max_forks: usize,
    /// Dead-end side roads are tried for while the lap has fewer forks than
    /// this - the ones that rejoin the network come first.
    pub dead_ends: usize,
    /// How long the dirt sectors run, as a multiple of the usual: `0` is an
    /// all-tarmac lap.
    pub dirt: f32,
}

/// One knob, as the overrides, the tuning table, the fingerprint and the
/// custom generation screen all see it: a number, stepped and clamped.
pub struct Knob {
    /// The override key, e.g. `cave-chance`.
    pub key: &'static str,
    /// Shorter keys the overrides also take.
    pub aliases: &'static [&'static str],
    /// What the custom generation screen calls it.
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
    /// One press of left or right on the screen.
    pub step: f32,
    /// How the value reads on the screen.
    pub shown: Shown,
    pub get: fn(&GenParams) -> f32,
    pub set: fn(&mut GenParams, f32),
}

/// How a knob's value reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shown {
    Metres,
    Percent,
    Count,
    OnOff,
    Times,
}

impl Knob {
    /// `value` moved `steps` steps along this knob's grid, snapped to it,
    /// and held in range - or, with `wrap`, round past either end. A switch
    /// flips whichever way it is stepped. Snapping keeps a value stepped
    /// away and back exactly what it was, so the default stays the default.
    pub fn stepped(&self, value: f32, steps: i32, wrap: bool) -> f32 {
        let last = ((self.max - self.min) / self.step).round() as i32;
        if last <= 1 && steps != 0 {
            return if value >= (self.min + self.max) * 0.5 {
                self.min
            } else {
                self.max
            };
        }
        let at = ((value - self.min) / self.step).round() as i32 + steps;
        let at = if wrap {
            at.rem_euclid(last + 1)
        } else {
            at.clamp(0, last)
        };
        // Rounded to a ten-thousandth, so 4 steps of 0.1 is the literal 0.4.
        ((self.min + at as f32 * self.step) * 10_000.0).round() / 10_000.0
    }

    /// `value` as the screen shows it.
    pub fn format(&self, value: f32) -> String {
        match self.shown {
            Shown::Metres if value.fract() == 0.0 => format!("{value:.0} m"),
            Shown::Metres => format!("{value:.1} m"),
            Shown::Percent => format!("{:.0}%", value * 100.0),
            Shown::Count => format!("{value:.0}"),
            Shown::OnOff => if value >= 0.5 { "ON" } else { "OFF" }.to_owned(),
            Shown::Times => format!("x{value:.2}"),
        }
    }
}

/// A count stored as a number.
fn count(value: f32) -> usize {
    value.round().max(0.0) as usize
}

macro_rules! knob {
    ($key:literal, [$($alias:literal),*], $label:literal, $min:expr, $max:expr, $step:expr,
     $shown:ident, $field:ident: f32) => {
        Knob {
            key: $key, aliases: &[$($alias),*], label: $label,
            min: $min, max: $max, step: $step, shown: Shown::$shown,
            get: |p| p.$field,
            set: |p, v| p.$field = v,
        }
    };
    ($key:literal, [$($alias:literal),*], $label:literal, $min:expr, $max:expr, $step:expr,
     $shown:ident, $field:ident: usize) => {
        Knob {
            key: $key, aliases: &[$($alias),*], label: $label,
            min: $min, max: $max, step: $step, shown: Shown::$shown,
            get: |p| p.$field as f32,
            set: |p, v| p.$field = count(v),
        }
    };
    ($key:literal, [$($alias:literal),*], $label:literal, $field:ident: bool) => {
        Knob {
            key: $key, aliases: &[$($alias),*], label: $label,
            min: 0.0, max: 1.0, step: 1.0, shown: Shown::OnOff,
            get: |p| if p.$field { 1.0 } else { 0.0 },
            set: |p, v| p.$field = v >= 0.5,
        }
    };
}

/// Every knob, in the screen's order.
#[rustfmt::skip]
pub const KNOBS: [Knob; 15] = [
    knob!("lap-length", ["lap"], "LAP LENGTH", 2000.0, 4500.0, 250.0, Metres, lap_length: f32),
    knob!("crossing-chance", ["crossing", "eight"], "FIGURE EIGHTS", 0.0, 1.0, 0.1, Percent, crossing_chance: f32),
    knob!("cave-chance", ["cave"], "CAVES", 0.0, 1.0, 0.05, Percent, cave_chance: f32),
    knob!("max-towns", ["towns"], "MOST TOWNS", 0.0, 4.0, 1.0, Count, max_towns: usize),
    knob!("switchbacks", [], "SWITCHBACKS", switchbacks: bool),
    knob!("hairpin", [], "HAIRPIN", hairpin: bool),
    knob!("corkscrew", [], "CORKSCREW", corkscrew: bool),
    knob!("max-tunnels", ["tunnels"], "MOST TUNNELS", 0.0, 8.0, 1.0, Count, max_tunnels: usize),
    knob!("max-bridges", ["bridges"], "MOST BRIDGES", 0.0, 8.0, 1.0, Count, max_bridges: usize),
    knob!("min-tunnel", [], "SHORTEST TUNNEL", 15.0, 120.0, 5.0, Metres, min_tunnel: f32),
    knob!("tunnel-cover", ["cover"], "TUNNEL COVER", 7.5, 30.0, 2.5, Metres, tunnel_cover: f32),
    knob!("jumps", [], "RIVER JUMPS", jumps: bool),
    knob!("max-forks", ["forks"], "MOST SIDE ROADS", 0.0, 6.0, 1.0, Count, max_forks: usize),
    knob!("dead-ends", [], "DEAD ENDS UNTIL", 0.0, 6.0, 1.0, Count, dead_ends: usize),
    knob!("dirt", [], "DIRT", 0.0, 2.0, 0.5, Times, dirt: f32),
];

impl GenParams {
    /// The game as it shipped: every knob is the constant it replaced.
    pub const DEFAULT: Self = Self {
        lap_length: 3000.0,
        crossing_chance: 0.4,
        cave_chance: 0.25,
        max_towns: 3,
        switchbacks: true,
        hairpin: true,
        corkscrew: true,
        max_tunnels: 3,
        max_bridges: 4,
        min_tunnel: 30.0,
        tunnel_cover: super::structures::TUNNEL_COVER,
        jumps: true,
        max_forks: 3,
        dead_ends: 2,
        dirt: 1.0,
    };

    /// Every set piece, and a cave and a figure eight more often than not.
    pub const SET_PIECES_GALORE: Self = Self {
        crossing_chance: 0.6,
        cave_chance: 1.0,
        max_towns: 2,
        ..Self::DEFAULT
    };

    /// Underground: a cave every lap and as many tunnels as the hills hold.
    pub const TUNNELS_AND_CAVES: Self = Self {
        cave_chance: 1.0,
        max_tunnels: 6,
        min_tunnel: 20.0,
        ..Self::DEFAULT
    };

    /// Every lap a figure eight, where one fits.
    pub const FIGURE_EIGHTS: Self = Self {
        crossing_chance: 1.0,
        ..Self::DEFAULT
    };

    /// A long, plain lap through the country: no set pieces, a village or
    /// two, few structures and more dirt.
    pub const QUIET_COUNTRY: Self = Self {
        lap_length: 3500.0,
        crossing_chance: 0.0,
        cave_chance: 0.0,
        max_towns: 2,
        switchbacks: false,
        hairpin: false,
        corkscrew: false,
        max_tunnels: 1,
        max_bridges: 2,
        jumps: false,
        max_forks: 1,
        dead_ends: 0,
        dirt: 1.5,
        ..Self::DEFAULT
    };

    /// The named presets, for `--gen`, the screen and the docs.
    pub const PRESETS: [(&'static str, Self); 5] = [
        ("default", Self::DEFAULT),
        ("set-pieces-galore", Self::SET_PIECES_GALORE),
        ("tunnels-and-caves", Self::TUNNELS_AND_CAVES),
        ("figure-eights", Self::FIGURE_EIGHTS),
        ("quiet-country", Self::QUIET_COUNTRY),
    ];

    /// The preset called `name` (with `-` or `_`, any case).
    pub fn preset(name: &str) -> Option<Self> {
        let name = name.trim().replace('_', "-");
        Self::PRESETS
            .iter()
            .find(|(preset, _)| preset.eq_ignore_ascii_case(&name))
            .map(|&(_, params)| params)
    }

    /// The name of the preset these params are, if they are one.
    pub fn preset_name(&self) -> Option<&'static str> {
        Self::PRESETS
            .iter()
            .find(|(_, params)| params == self)
            .map(|&(name, _)| name)
    }

    /// Applies `key=value` pairs separated by commas, e.g.
    /// `cave=1,crossing=1`. Keys are [`KNOBS`]' keys or aliases, with `-` or
    /// `_`; a switch takes `1`/`0`, `on`/`off` or `true`/`false`. An unknown
    /// key or a bad value is an error naming it.
    pub fn apply_overrides(mut self, spec: &str) -> Result<Self, String> {
        for pair in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (key, value) = pair
                .split_once('=')
                .ok_or_else(|| format!("`{pair}` is not key=value"))?;
            let key = key.trim().replace('_', "-");
            let knob = KNOBS
                .iter()
                .find(|k| k.key == key || k.aliases.contains(&key.as_str()))
                .ok_or_else(|| format!("unknown gen-params key `{key}`"))?;
            let value = match value.trim() {
                "on" | "true" => 1.0,
                "off" | "false" => 0.0,
                number => number
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .ok_or_else(|| format!("`{pair}` needs a non-negative number"))?,
            };
            (knob.set)(&mut self, value);
        }
        Ok(self.sanitised())
    }

    /// Every knob clamped into its range, and counts whole. A NaN falls back
    /// to the default. Each knob stands alone - more dead ends than forks
    /// allowed just means any fork may be one - so stepping one never moves
    /// another.
    pub fn sanitised(self) -> Self {
        let mut out = self;
        for knob in &KNOBS {
            let value = (knob.get)(&self);
            let value = if value.is_finite() {
                value
            } else {
                (knob.get)(&Self::DEFAULT)
            };
            (knob.set)(&mut out, value.clamp(knob.min, knob.max));
        }
        out
    }

    /// Every knob as a number, in [`KNOBS`] order.
    pub fn values(&self) -> [f32; KNOBS.len()] {
        std::array::from_fn(|i| (KNOBS[i].get)(self))
    }

    /// These params with knob `index` set to `value`, sanitised.
    pub fn with(mut self, index: usize, value: f32) -> Self {
        (KNOBS[index].set)(&mut self, value);
        self.sanitised()
    }

    /// The knobs as `key=value` pairs, for the command line and the docs.
    pub fn overrides(&self) -> String {
        KNOBS
            .iter()
            .map(|k| format!("{}={}", k.key, (k.get)(self)))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The knobs that differ from [`Self::DEFAULT`], as `key=value` pairs.
    pub fn changes(&self) -> String {
        KNOBS
            .iter()
            .filter(|k| (k.get)(self) != (k.get)(&Self::DEFAULT))
            .map(|k| format!("{}={}", k.key, (k.get)(self)))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// A short, stable identity for these params: FNV-1a over every knob's
    /// bits.
    pub fn fingerprint(&self) -> u32 {
        fnv(0x811C_9DC5, &self.values())
    }

    /// How much longer than the default lap the circuit aims for: what
    /// candidate loops and eights are scaled by. Exactly 1 by default.
    pub fn lap_scale(&self) -> f32 {
        self.lap_length / Self::DEFAULT.lap_length
    }

    /// The params a world generated now should use: the command line's, if
    /// it set any, otherwise `fallback` (the saved ones, for the game).
    pub fn active_or(fallback: Self) -> Self {
        OVERRIDE
            .read()
            .ok()
            .and_then(|guard| *guard)
            .unwrap_or(fallback)
    }

    /// The command line's params, or the default.
    pub fn active() -> Self {
        Self::active_or(Self::DEFAULT)
    }

    /// Whether the command line set the params, so the screen's edits would
    /// not take.
    pub fn overridden() -> bool {
        OVERRIDE.read().is_ok_and(|guard| guard.is_some())
    }

    /// Makes `params` win over everything else for the rest of the process.
    pub fn set_override(params: Self) {
        if let Ok(mut guard) = OVERRIDE.write() {
            *guard = Some(params.sanitised());
        }
    }
}

impl Default for GenParams {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Set once from the command line; `None` means "use the saved ones".
static OVERRIDE: RwLock<Option<GenParams>> = RwLock::new(None);

/// FNV-1a over `values`' bits, from `hash`.
fn fnv(hash: u32, values: &[f32]) -> u32 {
    values.iter().fold(hash, |hash, v| {
        v.to_bits()
            .to_le_bytes()
            .iter()
            .fold(hash, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
    })
}

/// Everything a world is generated from besides its seed: the size of the
/// land and what the track is built with.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct WorldSpec {
    pub scale: WorldScale,
    pub generation: GenParams,
}

impl WorldSpec {
    pub fn new(scale: WorldScale, generation: GenParams) -> Self {
        Self { scale, generation }
    }

    /// The command line's scale and params, or the defaults.
    pub fn active() -> Self {
        Self::new(WorldScale::active(), GenParams::active())
    }

    /// `scale` with the active params.
    pub fn with_scale(scale: WorldScale) -> Self {
        Self::new(scale, GenParams::active())
    }

    /// A short, stable identity: two worlds of the same seed are the same
    /// course only if this matches. With the default params it is the
    /// scale's own fingerprint, so records set before the params existed
    /// still count.
    pub fn fingerprint(&self) -> u32 {
        let scale = self.scale.fingerprint();
        if self.generation == GenParams::DEFAULT {
            scale
        } else {
            fnv(scale, &self.generation.values())
        }
    }
}

#[cfg(test)]
mod tests;
