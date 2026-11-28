//! Texture recipes: plain-text programs, after miniscent's, that say how a
//! detail texture is built from tiling noise.
//!
//! ```text
//! texgen-recipe 1
//! size 256 256
//! # a comment
//! noise freq_x=16 freq_y=16 octaves=5 seed=11
//! smooth lo=0.15 hi=0.85
//! store name=grain
//! ...
//! out r=grain g=tufts b=pebbles a=cracks
//! ```
//!
//! The first line names the format, `size` gives the texture's side in
//! texels (a power of two), and each line after is one operation with named
//! `key=value` arguments; anything left out takes its default. Operations run
//! top to bottom on a single working value per texel, in `0..1`:
//!
//! | operation | arguments (default) | does |
//! |---|---|---|
//! | `noise` | `freq_x`, `freq_y`, `octaves` (1), `persistence` (0.5), `ridged` (0), `seed` (0) | tiling gradient fbm, `freq` lattice cells across the tile, doubling each octave |
//! | `cells` | `freq`, `jitter` (1), `seed` (0), `out` (`f1`) | tiling Worley noise: distance to the nearest point `f1`, second nearest `f2`, their difference `edge`, or a random `id` per cell |
//! | `wave` | `freq_x` (0), `freq_y` (0) | a sine across the tile, whole cycles only |
//! | `flat` | `value` | a constant |
//! | `smooth` | `lo`, `hi` | smoothstep from `lo` to `hi` |
//! | `range` | `in_low`, `in_high`, `out_low` (0), `out_high` (1) | linear remap |
//! | `clamp` | `lo` (0), `hi` (1) | clamp |
//! | `pow` | `exp` | power |
//! | `invert` | | `1 - x` |
//! | `mad` | `mul` (1), `add` (0) | `x * mul + add` |
//! | `step` | `edge` | 1 above `edge`, else 0 |
//! | `merge` | `mode` (`add`, `subtract`, `multiply`, `min`, `max`), `with`, `amount` (1) | combines with a stored value; `amount` scales `with` for add and subtract |
//! | `store` | `name` | saves the working value under a name |
//! | `load` | `name` | brings a stored value back |
//! | `warp` | `u`, `v` (stored names, optional), `amount` | shifts where later generators look, by `(stored * 2 - 1) * amount` |
//! | `unwarp` | | stops warping |
//!
//! `out` names the stored values that become the red, green, blue and alpha
//! channels. Every generator tiles across the texture and every other
//! operation works texel by texel, so whatever a recipe builds tiles too.
//! A name has to be stored before it is used; mistakes are reported with
//! their line number when the recipe is read, never while baking.

use std::collections::HashMap;

use super::{fbm, worley};

/// What [`Op::Cells`] reads off the Worley field.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CellOut {
    F1,
    F2,
    Edge,
    Id,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Add,
    Subtract,
    Multiply,
    Min,
    Max,
}

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Noise {
        freq: (u32, u32),
        octaves: u32,
        persistence: f32,
        ridged: bool,
        seed: u32,
    },
    Cells {
        freq: u32,
        jitter: f32,
        seed: u32,
        out: CellOut,
    },
    Wave {
        freq: (u32, u32),
    },
    Flat(f32),
    Smooth(f32, f32),
    Range(f32, f32, f32, f32),
    Clamp(f32, f32),
    Pow(f32),
    Invert,
    Mad(f32, f32),
    Step(f32),
    Merge {
        mode: Mode,
        with: usize,
        amount: f32,
    },
    Store(usize),
    Load(usize),
    Warp {
        u: Option<usize>,
        v: Option<usize>,
        amount: f32,
    },
    Unwarp,
}

/// A recipe read and checked, ready to evaluate.
#[derive(Debug)]
pub struct Recipe {
    pub size: usize,
    ops: Vec<Op>,
    slots: usize,
    outputs: [usize; 4],
}

/// One operation's `key=value` arguments, taken one by one so that any left
/// over - a misspelt key - can be reported.
struct Args<'a> {
    values: HashMap<&'a str, &'a str>,
    line: usize,
}

impl<'a> Args<'a> {
    fn parse(tokens: &[&'a str], line: usize) -> Result<Self, String> {
        let mut values = HashMap::new();
        for token in tokens {
            let (key, value) = token
                .split_once('=')
                .ok_or_else(|| format!("line {line}: expected key=value, found `{token}`"))?;
            if values.insert(key, value).is_some() {
                return Err(format!("line {line}: `{key}` given twice"));
            }
        }
        Ok(Self { values, line })
    }

    fn text(&mut self, key: &str) -> Option<&'a str> {
        self.values.remove(key)
    }

    fn number<T: std::str::FromStr>(&mut self, key: &str, default: Option<T>) -> Result<T, String> {
        match self.values.remove(key) {
            Some(text) => text
                .parse()
                .map_err(|_| format!("line {}: `{key}={text}` is not a valid number", self.line)),
            None => default.ok_or_else(|| format!("line {}: `{key}` is required", self.line)),
        }
    }

    fn finish(self) -> Result<(), String> {
        match self.values.keys().next() {
            Some(key) => Err(format!("line {}: unknown argument `{key}`", self.line)),
            None => Ok(()),
        }
    }
}

/// Reads a recipe, checking everything that can be checked before baking:
/// the header, the size, every operation and argument, and that each name
/// is stored before it is used.
pub fn parse(text: &str) -> Result<Recipe, String> {
    let mut lines = text
        .lines()
        .enumerate()
        // A `#` starts a comment, on a line of its own or after an operation.
        .map(|(i, l)| (i + 1, l.split('#').next().unwrap_or("").trim()))
        .filter(|(_, l)| !l.is_empty());
    match lines.next() {
        Some((_, "texgen-recipe 1")) => {}
        Some((n, other)) => {
            return Err(format!(
                "line {n}: expected `texgen-recipe 1`, found `{other}`"
            ))
        }
        None => return Err("the recipe is empty".to_owned()),
    }

    let mut size = None;
    let mut ops = Vec::new();
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut outputs = None;
    for (n, line) in lines {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let (name, rest) = (tokens[0], &tokens[1..]);
        if outputs.is_some() {
            return Err(format!("line {n}: nothing may follow `out`"));
        }
        if name == "size" {
            let parsed: Vec<usize> = rest.iter().map_while(|t| t.parse().ok()).collect();
            let parsed = if parsed.len() == rest.len() {
                parsed
            } else {
                Vec::new()
            };
            match parsed.as_slice() {
                [w, h] if w == h && w.is_power_of_two() && (8..=1024).contains(w) => {
                    size = Some(*w)
                }
                _ => {
                    return Err(format!(
                        "line {n}: `size` takes a square power of two from 8 to 1024, as `size 256 256`"
                    ))
                }
            }
            continue;
        }
        let mut args = Args::parse(rest, n)?;
        let lookup = |args: &mut Args, key: &str| -> Result<usize, String> {
            let wanted = args
                .text(key)
                .ok_or_else(|| format!("line {n}: `{key}` is required"))?;
            names
                .get(wanted)
                .copied()
                .ok_or_else(|| format!("line {n}: nothing has been stored as `{wanted}` yet"))
        };
        let op = match name {
            "noise" => Op::Noise {
                freq: (args.number("freq_x", None)?, args.number("freq_y", None)?),
                octaves: args.number("octaves", Some(1))?,
                persistence: args.number("persistence", Some(0.5))?,
                ridged: args.number::<u32>("ridged", Some(0))? != 0,
                seed: args.number("seed", Some(0))?,
            },
            "cells" => Op::Cells {
                freq: args.number("freq", None)?,
                jitter: args.number("jitter", Some(1.0))?,
                seed: args.number("seed", Some(0))?,
                out: match args.text("out").unwrap_or("f1") {
                    "f1" => CellOut::F1,
                    "f2" => CellOut::F2,
                    "edge" => CellOut::Edge,
                    "id" => CellOut::Id,
                    other => {
                        return Err(format!("line {n}: `out={other}` is not f1, f2, edge or id"))
                    }
                },
            },
            "wave" => Op::Wave {
                freq: (
                    args.number("freq_x", Some(0))?,
                    args.number("freq_y", Some(0))?,
                ),
            },
            "flat" => Op::Flat(args.number("value", None)?),
            "smooth" => Op::Smooth(args.number("lo", None)?, args.number("hi", None)?),
            "range" => Op::Range(
                args.number("in_low", None)?,
                args.number("in_high", None)?,
                args.number("out_low", Some(0.0))?,
                args.number("out_high", Some(1.0))?,
            ),
            "clamp" => Op::Clamp(args.number("lo", Some(0.0))?, args.number("hi", Some(1.0))?),
            "pow" => Op::Pow(args.number("exp", None)?),
            "invert" => Op::Invert,
            "mad" => Op::Mad(
                args.number("mul", Some(1.0))?,
                args.number("add", Some(0.0))?,
            ),
            "step" => Op::Step(args.number("edge", None)?),
            "merge" => Op::Merge {
                mode: match args.text("mode").unwrap_or("add") {
                    "add" => Mode::Add,
                    "subtract" => Mode::Subtract,
                    "multiply" => Mode::Multiply,
                    "min" => Mode::Min,
                    "max" => Mode::Max,
                    other => {
                        return Err(format!(
                            "line {n}: `mode={other}` is not add, subtract, multiply, min or max"
                        ))
                    }
                },
                with: lookup(&mut args, "with")?,
                amount: args.number("amount", Some(1.0))?,
            },
            "store" => {
                let wanted = args
                    .text("name")
                    .ok_or_else(|| format!("line {n}: `name` is required"))?;
                let next = names.len();
                Op::Store(*names.entry(wanted.to_owned()).or_insert(next))
            }
            "load" => Op::Load(lookup(&mut args, "name")?),
            "warp" => {
                let u = args
                    .values
                    .contains_key("u")
                    .then(|| lookup(&mut args, "u"))
                    .transpose()?;
                let v = args
                    .values
                    .contains_key("v")
                    .then(|| lookup(&mut args, "v"))
                    .transpose()?;
                Op::Warp {
                    u,
                    v,
                    amount: args.number("amount", None)?,
                }
            }
            "unwarp" => Op::Unwarp,
            "out" => {
                let mut channels = [0; 4];
                for (slot, key) in channels.iter_mut().zip(["r", "g", "b", "a"]) {
                    *slot = lookup(&mut args, key)?;
                }
                outputs = Some(channels);
                args.finish()?;
                continue;
            }
            other => return Err(format!("line {n}: unknown operation `{other}`")),
        };
        args.finish()?;
        check(&op).map_err(|problem| format!("line {n}: {problem}"))?;
        ops.push(op);
    }
    Ok(Recipe {
        size: size.ok_or("the recipe has no `size` line")?,
        ops,
        slots: names.len(),
        outputs: outputs.ok_or("the recipe has no `out` line")?,
    })
}

/// Rejects argument values that read fine but would make the bake panic,
/// hang or produce nonsense - so a recipe that parses always bakes.
fn check(op: &Op) -> Result<(), String> {
    let finite = |values: &[f32]| {
        if values.iter().all(|v| v.is_finite()) {
            Ok(())
        } else {
            Err("numbers must be finite".to_owned())
        }
    };
    match *op {
        Op::Noise {
            octaves,
            persistence,
            ..
        } => {
            finite(&[persistence])?;
            if !(1..=12).contains(&octaves) {
                return Err("`octaves` must be from 1 to 12".to_owned());
            }
        }
        Op::Cells { freq, jitter, .. } => {
            finite(&[jitter])?;
            if !(1..=1024).contains(&freq) {
                return Err("`freq` must be from 1 to 1024".to_owned());
            }
            // Past 1 a point can leave its cell's neighbourhood, which is
            // all the search looks at.
            if !(0.0..=1.0).contains(&jitter) {
                return Err("`jitter` must be from 0 to 1".to_owned());
            }
        }
        Op::Flat(v) | Op::Pow(v) | Op::Step(v) => finite(&[v])?,
        Op::Smooth(lo, hi) => {
            finite(&[lo, hi])?;
            if lo == hi {
                return Err("`lo` and `hi` must differ".to_owned());
            }
        }
        Op::Range(a, b, c, d) => {
            finite(&[a, b, c, d])?;
            if a == b {
                return Err("`in_low` and `in_high` must differ".to_owned());
            }
        }
        Op::Clamp(lo, hi) => {
            finite(&[lo, hi])?;
            if lo > hi {
                return Err("`lo` must not be above `hi`".to_owned());
            }
        }
        Op::Mad(mul, add) => finite(&[mul, add])?,
        Op::Merge { amount, .. } | Op::Warp { amount, .. } => finite(&[amount])?,
        Op::Wave { .. } | Op::Invert | Op::Store(_) | Op::Load(_) | Op::Unwarp => {}
    }
    Ok(())
}

impl Recipe {
    /// The texture's four channels at `(u, v)` in `0..1`.
    pub fn texel(&self, u: f32, v: f32) -> [f32; 4] {
        let mut slots = vec![0.0f32; self.slots];
        let (mut x, mut wu, mut wv) = (0.0f32, u, v);
        for op in &self.ops {
            match *op {
                Op::Noise {
                    freq,
                    octaves,
                    persistence,
                    ridged,
                    seed,
                } => x = fbm(wu, wv, freq, octaves, persistence, ridged, seed) * 0.5 + 0.5,
                Op::Cells {
                    freq,
                    jitter,
                    seed,
                    out,
                } => {
                    let (f1, f2, id) = worley(wu, wv, freq, jitter, seed);
                    x = match out {
                        CellOut::F1 => f1,
                        CellOut::F2 => f2,
                        CellOut::Edge => f2 - f1,
                        CellOut::Id => id,
                    };
                }
                Op::Wave { freq } => {
                    let phase = freq.0 as f32 * wu + freq.1 as f32 * wv;
                    x = (phase * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                }
                Op::Flat(value) => x = value,
                Op::Smooth(lo, hi) => x = super::smoothstep(lo, hi, x),
                Op::Range(a, b, c, d) => x = c + (x - a) / (b - a) * (d - c),
                Op::Clamp(lo, hi) => x = x.clamp(lo, hi),
                Op::Pow(e) => x = x.max(0.0).powf(e),
                Op::Invert => x = 1.0 - x,
                Op::Mad(mul, add) => x = x * mul + add,
                Op::Step(edge) => x = if x > edge { 1.0 } else { 0.0 },
                Op::Merge { mode, with, amount } => {
                    let w = slots[with];
                    x = match mode {
                        Mode::Add => x + w * amount,
                        Mode::Subtract => x - w * amount,
                        Mode::Multiply => x * w,
                        Mode::Min => x.min(w),
                        Mode::Max => x.max(w),
                    };
                }
                Op::Store(slot) => slots[slot] = x,
                Op::Load(slot) => x = slots[slot],
                Op::Warp {
                    u: su,
                    v: sv,
                    amount,
                } => {
                    let shift =
                        |slot: Option<usize>| slot.map_or(0.0, |s| (slots[s] * 2.0 - 1.0) * amount);
                    wu = u + shift(su);
                    wv = v + shift(sv);
                }
                Op::Unwarp => (wu, wv) = (u, v),
            }
        }
        self.outputs.map(|slot| slots[slot])
    }
}
