//! The model language's blocks - `define`, `row`, `stack` and `if` - read
//! up to their `end` and then stored or replayed.

use macroquad::math::Vec3;

use super::*;

/// What a block does with what it holds once its `end` is read.
pub(super) enum Capture {
    /// Keeps it, under a name, for `use`.
    Define(String),
    /// Builds it `count` times, evenly spaced from `from` to `to`: each copy
    /// in the middle of its own share of the way.
    Row { from: Vec3, to: Vec3, count: usize },
    /// Builds it `count` times, each `step` on from the one before.
    Stack { count: usize, step: Vec3 },
    /// Builds what comes before its `else` if `taken`, what comes after it
    /// otherwise; `split` is where the `else` is.
    If { taken: bool, split: Option<usize> },
}

impl Capture {
    pub(super) fn describe(&self) -> String {
        match self {
            Capture::Define(name) => format!("`define {name}`"),
            Capture::Row { .. } => "a `row`".to_owned(),
            Capture::Stack { .. } => "a `stack`".to_owned(),
            Capture::If { .. } => "an `if`".to_owned(),
        }
    }
}

/// The statements that open a block, each closed by an `end`.
const OPENERS: [&str; 5] = ["group", "define", "row", "stack", "if"];

/// Most copies one `row` or `stack` may make.
const MAX_COPIES: f32 = 256.0;

impl Interp {
    /// Reads the arguments of a block's opening statement.
    pub(super) fn begin(&mut self, keyword: &str, args: &mut Args) -> Result<Capture, String> {
        match keyword {
            "define" => {
                let [name] = args.positional()[..] else {
                    return Err("`define` takes one name".to_owned());
                };
                if !is_name(name) || self.defines.contains_key(name) {
                    return Err(format!("`{name}` is not a new name"));
                }
                Ok(Capture::Define(name.to_owned()))
            }
            "row" => {
                let from = self.env.vec3(args.need("from")?)?;
                let to = self.env.vec3(args.need("to")?)?;
                let length = from.distance(to);
                let count = match (args.take("count"), args.take("pitch")) {
                    (Some(count), None) => self.env.number(count)?,
                    (None, Some(pitch)) => {
                        let pitch = self.env.number(pitch)?;
                        if pitch <= 0.0 {
                            return Err("`pitch` must be above zero".to_owned());
                        }
                        let margin = match args.take("margin") {
                            Some(text) => self.env.number(text)?,
                            None => 0.0,
                        };
                        ((length - margin) / pitch).floor()
                    }
                    _ => return Err("a `row` takes `count` or `pitch`".to_owned()),
                };
                Ok(Capture::Row {
                    from,
                    to,
                    count: copies(count)?,
                })
            }
            "stack" => {
                let count = copies(self.env.number(args.need("count")?)?)?;
                let step = self.env.vec3(args.need("step")?)?;
                Ok(Capture::Stack { count, step })
            }
            _ => {
                let taken = match args.positional()[..] {
                    [text] => self.env.number(text)? > 0.5,
                    [a, op, b] => {
                        let (a, b) = (self.env.number(a)?, self.env.number(b)?);
                        match op {
                            "<" => a < b,
                            ">" => a > b,
                            _ => return Err(format!("`{op}` is not `<` or `>`")),
                        }
                    }
                    _ => return Err("`if` takes a number, or two compared".to_owned()),
                };
                Ok(Capture::If { taken, split: None })
            }
        }
    }

    /// Takes one statement into the block being read, finishing the block
    /// at its own `end`.
    pub(super) fn capture(&mut self, keyword: &str, statement: &Statement) -> Result<(), String> {
        let (capture, _, body, open) = self.capturing.as_mut().expect("a block is being read");
        match keyword {
            "define" if matches!(capture, Capture::Define(_)) => {
                return Err("a `define` cannot hold another".to_owned())
            }
            "else" if *open == 0 => {
                return match capture {
                    Capture::If {
                        split: split @ None,
                        ..
                    } => {
                        *split = Some(body.len());
                        Ok(())
                    }
                    Capture::If { .. } => Err("an `if` has one `else`".to_owned()),
                    _ => Err("`else` without an `if`".to_owned()),
                };
            }
            "end" if *open == 0 => {
                let (capture, _, body, _) = self.capturing.take().unwrap();
                return self.finish_block(capture, body);
            }
            "end" => *open -= 1,
            k if OPENERS.contains(&k) => *open += 1,
            _ => {}
        }
        body.push(statement.clone());
        Ok(())
    }

    fn finish_block(&mut self, capture: Capture, body: Vec<Statement>) -> Result<(), String> {
        match capture {
            Capture::Define(name) => {
                self.defines.insert(name, body);
                Ok(())
            }
            Capture::Row { from, to, count } => {
                let spacing = from.distance(to) / count.max(1) as f32;
                self.repeat("a `row`", count, spacing, &body, |k| {
                    from.lerp(to, (k as f32 + 0.5) / count as f32)
                })
            }
            Capture::Stack { count, step } => {
                self.repeat("a `stack`", count, step.length(), &body, |k| {
                    step * k as f32
                })
            }
            Capture::If { taken, split } => {
                let split = split.unwrap_or(body.len());
                let chosen = if taken {
                    &body[..split]
                } else {
                    &body[split..]
                };
                for inner in chosen {
                    self.run(inner)
                        .map_err(|e| format!("in an `if`, line {}: {e}", inner.line))?;
                }
                Ok(())
            }
        }
    }

    /// Builds `body` `count` times, the `k`th moved to `at(k)`, with
    /// `index` set to `k` and `spacing` to `spacing` while it is built - and
    /// both put back afterwards, so repeats nest.
    fn repeat(
        &mut self,
        what: &str,
        count: usize,
        spacing: f32,
        body: &[Statement],
        at: impl Fn(usize) -> Vec3,
    ) -> Result<(), String> {
        let outer = (self.env.scalars["index"], self.env.scalars["spacing"]);
        for k in 0..count {
            self.env.scalars.insert("index".to_owned(), k as f32);
            self.env.scalars.insert("spacing".to_owned(), spacing);
            self.replay(what, Placement::translate(at(k)), body)?;
        }
        self.env.scalars.insert("index".to_owned(), outer.0);
        self.env.scalars.insert("spacing".to_owned(), outer.1);
        Ok(())
    }

    /// Builds `body` once, placed by `placement`, as `use` and the repeats
    /// do.
    pub(super) fn replay(
        &mut self,
        what: &str,
        placement: Placement,
        body: &[Statement],
    ) -> Result<(), String> {
        if self.depth >= MAX_DEPTH {
            return Err("blocks nest too deep".to_owned());
        }
        self.depth += 1;
        let level = self.groups.len();
        self.open(placement);
        for inner in body {
            self.run(inner)
                .map_err(|e| format!("in {what}, line {}: {e}", inner.line))?;
        }
        if self.capturing.is_some() || self.groups.len() != level + 1 {
            return Err(format!("{what} leaves a block open"));
        }
        let group = self.groups.pop().unwrap();
        self.close(group)?;
        self.depth -= 1;
        Ok(())
    }
}

/// A count of copies: a whole number, none if below one.
fn copies(count: f32) -> Result<usize, String> {
    if !(0.0..=MAX_COPIES).contains(&count.round().max(0.0)) {
        return Err(format!("at most {MAX_COPIES} copies"));
    }
    Ok(count.round().max(0.0) as usize)
}
