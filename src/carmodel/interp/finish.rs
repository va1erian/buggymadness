//! The kinds of model - a car, a prop, a building - what each may hold, and
//! turning a finished run into what the game uses.

use super::*;
use crate::carmodel::{Model, PropModel};

/// Which kind of model is being read: a car; a prop standing about the
/// world, with no suspension and only the `body` and `paint` parts; or a
/// building, only `body`, its sizes and colours given by the game.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Vehicle,
    Prop,
    Building,
}

impl Kind {
    fn header(self) -> &'static str {
        match self {
            Kind::Vehicle => "vehicle-model",
            Kind::Prop => "prop-model",
            Kind::Building => "building-model",
        }
    }

    pub(super) fn has_part(self, slot: Slot) -> bool {
        match self {
            Kind::Vehicle => true,
            Kind::Prop => matches!(slot, Slot::Body | Slot::Paint),
            Kind::Building => slot == Slot::Body,
        }
    }
}

/// The surface materials a prop's or a building's shapes can be, as the
/// vertex alpha the town shader reads them by, in twentieths -
/// `townscape::palette::Code`'s values. `paint` is a plain colour with no
/// texture at all.
pub(crate) const MATERIALS: [(&str, f32); 15] = [
    ("metal", 0.05),
    ("enamel", 0.15),
    ("roofing", 0.2),
    ("concrete", 0.25),
    ("timber", 0.3),
    ("canvas", 0.35),
    ("glass", GLASS),
    ("straw", 0.45),
    ("tiles", 0.5),
    ("rust", 0.55),
    ("stone", 0.6),
    ("rubber", 0.65),
    ("brick", 0.7),
    ("plaster", 0.8),
    ("paint", 1.0),
];

/// Window glass, which only a `pane` may be.
pub(crate) const GLASS: f32 = 0.4;

/// Checks a model's header and splits it into statements.
fn header(text: &str, kind: Kind) -> Result<Vec<Statement>, String> {
    let mut statements = statements(text)?;
    match statements.first() {
        Some(s) if s.words == [kind.header(), "1"] => {}
        Some(s) => {
            return Err(format!(
                "line {}: expected `{} 1`, found `{}`",
                s.line,
                kind.header(),
                s.words.join(" ")
            ))
        }
        None => return Err("the model is empty".to_owned()),
    }
    statements.remove(0);
    Ok(statements)
}

fn run(text: &str, kind: Kind) -> Result<Interp, String> {
    let statements = header(text, kind)?;
    let mut interp = Interp::new(kind, Env::default());
    interp.run_all(&statements)?;
    Ok(interp)
}

/// Reads and builds a car's model, reporting the first mistake with its
/// line.
pub(crate) fn parse(text: &str) -> Result<Model, String> {
    run(text, Kind::Vehicle)?.finish()
}

/// Reads and builds a prop's model, the same way.
pub(crate) fn parse_prop(text: &str) -> Result<PropModel, String> {
    run(text, Kind::Prop)?.finish_prop()
}

/// Reads a building's model, to be built once per building with that
/// building's own sizes and colours ([`Template::build`]).
pub(crate) fn parse_building(text: &str) -> Result<Template, String> {
    Ok(Template {
        statements: header(text, Kind::Building)?,
    })
}

/// A building's model, read but not yet built.
#[derive(Clone, Debug)]
pub(crate) struct Template {
    statements: Vec<Statement>,
}

impl Template {
    /// Builds it with the numbers, colours and materials the game gives
    /// this building into one mesh, and its title.
    pub(crate) fn build(
        &self,
        scalars: &[(&str, f32)],
        colours: &[(&str, Vec3)],
        materials: &[(&str, f32)],
    ) -> Result<(String, MeshBuilder), String> {
        let mut env = Env::default();
        env.scalars
            .extend(scalars.iter().map(|&(n, v)| (n.to_owned(), v)));
        env.colours
            .extend(colours.iter().map(|&(n, v)| (n.to_owned(), v)));
        env.materials
            .extend(materials.iter().map(|&(n, v)| (n.to_owned(), v)));
        let mut interp = Interp::new(Kind::Building, env);
        interp.run_all(&self.statements)?;
        let title = interp.title.ok_or("the model has no `title` line")?;
        let [_, body, ..] = interp.parts;
        if body.vertices.is_empty() {
            return Err("the building has no shapes".to_owned());
        }
        Ok((title, body))
    }
}

impl Interp {
    pub(super) fn finish_prop(self) -> Result<PropModel, String> {
        let [paint, body, ..] = self.parts;
        if paint.vertices.is_empty() && body.vertices.is_empty() {
            return Err("the prop has no shapes".to_owned());
        }
        Ok(PropModel::new(
            self.title.ok_or("the model has no `title` line")?,
            body,
            paint,
        ))
    }

    pub(super) fn finish(self) -> Result<Model, String> {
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
            livery: self.livery,
            parts: self.parts,
            anchors: self.anchors,
            suspension,
            damper,
        })
    }
}

/// A generous allowance for the suspension's arms, shafts and springs,
/// which are built afresh each frame rather than read from the model.
const SUSPENSION_MARGIN: usize = 4_000;
