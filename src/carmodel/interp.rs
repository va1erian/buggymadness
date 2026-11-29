//! Runs a model's statements top to bottom, building its parts: the state
//! they set (part, colour, gloss), the groups that place what they hold,
//! and the definitions that `use` replays.

use std::collections::HashMap;

use macroquad::math::Vec3;

use super::place::Placement;
use super::prims::{loft_statement, shape, SHAPES};
use super::syntax::{is_name, statements, Args, Env, Statement};
use super::{Model, Slot, Suspension};
use crate::config::{WHEEL_RADIUS, WHEEL_WIDTH};
use crate::mesh::MeshBuilder;

/// How deep `use` may nest, so a definition that uses itself fails cleanly.
const MAX_DEPTH: usize = 16;

/// A generous allowance for the suspension's arms, shafts and springs,
/// which are built afresh each frame rather than read from the model.
const SUSPENSION_MARGIN: usize = 4_000;

/// An open group: how to place what it holds, where that starts in each
/// part, the line it opened on, and the part, colour and gloss to go back
/// to when it closes - so a group or a definition never changes them for
/// what follows.
struct Group {
    placement: Placement,
    starts: [(usize, usize); Slot::COUNT],
    line: usize,
    state: (Slot, Vec3, f32),
}

struct Interp {
    env: Env,
    parts: [MeshBuilder; Slot::COUNT],
    slot: Slot,
    colour: Vec3,
    gloss: f32,
    groups: Vec<Group>,
    defines: HashMap<String, Vec<Statement>>,
    /// A definition being read: its name, line and statements so far, and
    /// how many groups are open inside it.
    defining: Option<(String, usize, Vec<Statement>, usize)>,
    anchors: HashMap<String, Vec3>,
    title: Option<String>,
    suspension: Option<(Suspension, f32)>,
    depth: usize,
    /// The line of the top-level statement being run.
    line: usize,
}

/// Reads and builds a model, reporting the first mistake with its line.
pub(super) fn parse(text: &str) -> Result<Model, String> {
    let statements = statements(text)?;
    match statements.first() {
        Some(s) if s.words == ["vehicle-model", "1"] => {}
        Some(s) => {
            return Err(format!(
                "line {}: expected `vehicle-model 1`, found `{}`",
                s.line,
                s.words.join(" ")
            ))
        }
        None => return Err("the model is empty".to_owned()),
    }
    let mut env = Env::default();
    env.scalars.insert("wheel_radius".to_owned(), WHEEL_RADIUS);
    env.scalars.insert("wheel_width".to_owned(), WHEEL_WIDTH);
    env.colours.insert("white".to_owned(), Vec3::ONE);
    let mut interp = Interp {
        env,
        parts: std::array::from_fn(|_| MeshBuilder::new()),
        slot: Slot::Body,
        colour: Vec3::ONE,
        gloss: 0.5,
        groups: Vec::new(),
        defines: HashMap::new(),
        defining: None,
        anchors: HashMap::new(),
        title: None,
        suspension: None,
        depth: 0,
        line: 0,
    };
    for statement in &statements[1..] {
        interp.line = statement.line;
        interp
            .run(statement)
            .map_err(|e| format!("line {}: {e}", statement.line))?;
    }
    if let Some((name, line, ..)) = &interp.defining {
        return Err(format!("line {line}: `define {name}` has no `end`"));
    }
    if let Some(group) = interp.groups.first() {
        return Err(format!("line {}: a `group` has no `end`", group.line));
    }
    interp.finish()
}

impl Interp {
    fn run(&mut self, statement: &Statement) -> Result<(), String> {
        let keyword = statement.words[0].as_str();
        let words = &statement.words[1..];
        if let Some((_, _, body, open)) = &mut self.defining {
            match keyword {
                "define" => return Err("a `define` cannot hold another".to_owned()),
                "group" => *open += 1,
                "end" if *open == 0 => {
                    let (name, _, body, _) = self.defining.take().unwrap();
                    self.defines.insert(name, body);
                    return Ok(());
                }
                "end" => *open -= 1,
                _ => {}
            }
            body.push(statement.clone());
            return Ok(());
        }
        if SHAPES.contains(&keyword) {
            return self.shape(keyword, words);
        }
        let mut args = Args::parse(words)?;
        match keyword {
            "title" => {
                self.title = Some(args.positional().join(" "));
            }
            "palette" | "let" | "point" | "anchor" => self.name(keyword, &mut args)?,
            "suspension" => {
                let style = match args.positional().as_slice() {
                    ["rail"] => Suspension::Rail,
                    ["strut"] => Suspension::Strut,
                    _ => return Err("`suspension` is `rail` or `strut`".to_owned()),
                };
                let damper = self.env.number(args.need("damper")?)?;
                self.suspension = Some((style, damper));
            }
            "part" => {
                let [name] = args.positional()[..] else {
                    return Err("`part` takes one name".to_owned());
                };
                self.slot = Slot::ALL
                    .into_iter()
                    .find(|s| s.name() == name)
                    .ok_or_else(|| format!("there is no part called `{name}`"))?;
            }
            "colour" => {
                let [text] = args.positional()[..] else {
                    return Err("`colour` takes one colour".to_owned());
                };
                self.colour = self.env.colour(text)?;
            }
            "gloss" => {
                let [text] = args.positional()[..] else {
                    return Err("`gloss` takes one number".to_owned());
                };
                self.gloss = self.env.number(text)?.clamp(0.0, 1.0);
            }
            "group" => {
                let placement = Placement::group(&mut args, &self.env)?;
                args.finish()?;
                self.open(placement);
                return Ok(());
            }
            "end" => {
                let group = self.groups.pop().ok_or("`end` without a `group`")?;
                self.close(group)?;
            }
            "define" => {
                let [name] = args.positional()[..] else {
                    return Err("`define` takes one name".to_owned());
                };
                if !is_name(name) || self.defines.contains_key(name) {
                    return Err(format!("`{name}` is not a new name"));
                }
                self.defining = Some((name.to_owned(), self.line, Vec::new(), 0));
            }
            "use" => {
                let placement = Placement::group(&mut args, &self.env)?;
                let [name] = args.positional()[..] else {
                    return Err("`use` takes one name".to_owned());
                };
                let body = self
                    .defines
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("nothing has been defined as `{name}`"))?;
                args.finish()?;
                if self.depth >= MAX_DEPTH {
                    return Err("definitions nest too deep".to_owned());
                }
                self.depth += 1;
                let level = self.groups.len();
                self.open(placement);
                for inner in &body {
                    self.run(inner)
                        .map_err(|e| format!("in `{name}`, line {}: {e}", inner.line))?;
                }
                if self.groups.len() != level + 1 {
                    return Err(format!("`{name}` leaves a group open"));
                }
                let group = self.groups.pop().unwrap();
                self.close(group)?;
                self.depth -= 1;
                return Ok(());
            }
            other => return Err(format!("unknown statement `{other}`")),
        }
        args.finish()
    }

    /// `palette`, `let`, `point` and `anchor`: a new name and its value.
    fn name(&mut self, keyword: &str, args: &mut Args) -> Result<(), String> {
        let [name, value] = args.positional()[..] else {
            return Err(format!("`{keyword}` takes a name and a value"));
        };
        let taken = self.env.scalars.contains_key(name)
            || self.env.points.contains_key(name)
            || self.env.colours.contains_key(name);
        if !is_name(name) || taken {
            return Err(format!("`{name}` is not a new name"));
        }
        let name = name.to_owned();
        match keyword {
            "palette" => {
                let colour = self.env.colour(value)?;
                self.env.colours.insert(name, colour);
            }
            "let" => {
                let number = self.env.number(value)?;
                self.env.scalars.insert(name, number);
            }
            "point" => {
                let p = self.env.vec3(value)?;
                self.env.points.insert(name, p);
            }
            _ => {
                // An anchor is read in body space, through every open group:
                // a point moved, turned and scaled, an `_aim` direction only
                // turned.
                let local = self.env.vec3(value)?;
                let direction = name.ends_with("_aim");
                let p = self.groups.iter().rev().fold(local, |p, g| {
                    if direction {
                        g.placement.rot * p
                    } else {
                        g.placement.point(p)
                    }
                });
                self.anchors.insert(name.clone(), p);
                self.env.points.insert(name, local);
            }
        }
        Ok(())
    }

    fn starts(&self) -> [(usize, usize); Slot::COUNT] {
        std::array::from_fn(|i| (self.parts[i].vertices.len(), self.parts[i].indices.len()))
    }

    fn open(&mut self, placement: Placement) {
        let starts = self.starts();
        let state = (self.slot, self.colour, self.gloss);
        let line = self.line;
        self.groups.push(Group {
            placement,
            starts,
            line,
            state,
        });
    }

    fn close(&mut self, group: Group) -> Result<(), String> {
        for (b, start) in self.parts.iter_mut().zip(group.starts) {
            group.placement.apply(b, start)?;
        }
        (self.slot, self.colour, self.gloss) = group.state;
        self.check_size()
    }

    fn check_size(&self) -> Result<(), String> {
        for (slot, b) in Slot::ALL.into_iter().zip(&self.parts) {
            if b.vertices.len() > u16::MAX as usize {
                return Err(format!(
                    "part `{}` has more than {} vertices",
                    slot.name(),
                    u16::MAX
                ));
            }
        }
        Ok(())
    }

    fn shape(&mut self, keyword: &str, words: &[String]) -> Result<(), String> {
        // A loft's sections are positional and come after its flags.
        let split = if keyword == "loft" {
            words.iter().position(|w| w == "|").unwrap_or(words.len())
        } else {
            words.len()
        };
        let mut args = Args::parse(&words[..split])?;
        let (slot, colour) = if args.flag("paint") {
            (Slot::Paint, Vec3::ONE)
        } else {
            (self.slot, self.colour)
        };
        let placement = Placement::modifiers(&mut args, &self.env)?;
        let start = self.starts()[slot as usize];
        let b = &mut self.parts[slot as usize];
        let gloss = self.gloss;
        let env = &self.env;
        let mut result = Ok(());
        b.with_gloss(gloss, |b| {
            result = if keyword == "loft" {
                let mut rest: Vec<String> =
                    args.positional().iter().map(|w| w.to_string()).collect();
                rest.extend_from_slice(&words[split..]);
                loft_statement(b, colour, env, &rest)
            } else {
                shape(keyword, b, colour, env, &mut args)
            };
        });
        result?;
        args.finish()?;
        placement.apply(b, start)?;
        self.check_size()
    }

    fn finish(self) -> Result<Model, String> {
        let (suspension, damper) = self
            .suspension
            .ok_or("the model has no `suspension` line")?;
        let needs: &[&str] = match suspension {
            Suspension::Rail => &["front_shock_top", "rear_shock_top", "diff"],
            Suspension::Strut => &["front_shock_top", "rear_shock_top"],
        };
        for anchor in needs {
            if !self.anchors.contains_key(*anchor) {
                return Err(format!("`suspension` needs an `anchor {anchor}`"));
            }
        }
        if self.anchors.contains_key("exhaust_tip") != self.anchors.contains_key("exhaust_aim") {
            return Err("`exhaust_tip` and `exhaust_aim` go together".to_owned());
        }
        let mut required = vec![
            Slot::Body,
            Slot::Wheel,
            Slot::WheelFar,
            Slot::Damper,
            Slot::Foot,
        ];
        if suspension == Suspension::Rail {
            required.push(Slot::Carrier);
        }
        for slot in required {
            if self.parts[slot as usize].vertices.is_empty() {
                return Err(format!("the model has no part `{}`", slot.name()));
            }
        }
        // Without the GPU path a whole car - panels, body, four wheels and
        // the suspension - is copied into one mesh, which has to fit `u16`
        // indices too.
        let size = |slot: Slot| self.parts[slot as usize].vertices.len();
        let wheel = size(Slot::Wheel).max(size(Slot::WheelFar));
        let corner =
            size(Slot::Caliper) + size(Slot::Carrier) + size(Slot::Damper) + size(Slot::Foot);
        let car = size(Slot::Paint) + size(Slot::Body) + 4 * (wheel + corner) + SUSPENSION_MARGIN;
        if car > u16::MAX as usize {
            return Err(format!(
                "the whole car comes to about {car} vertices, more than one mesh holds ({})",
                u16::MAX
            ));
        }
        Ok(Model {
            title: self.title.ok_or("the model has no `title` line")?,
            parts: self.parts,
            anchors: self.anchors,
            suspension,
            damper,
        })
    }
}
