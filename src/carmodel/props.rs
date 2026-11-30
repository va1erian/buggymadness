//! Prop models: the things standing about a town's outskirts - containers,
//! crates, drums, pipes, scrap, tanks, bales, parked cars and signs - read
//! from the same language as the cars.
//!
//! ```text
//! prop-model 1
//! title Shipping container
//! material paint
//! part paint
//! box half=3.05,1.3,1.22 at=0,1.3,0
//! ```
//!
//! A prop model starts `prop-model 1` and takes every statement a car does
//! but `suspension`; its parts are only `body` (drawn in its own colours)
//! and `paint` (tinted per prop, so no two containers or cars need be
//! alike). `material` *name* sets the surface the town shader gives the
//! shapes after it: `metal` (corrugated sheet), `enamel` (painted metal),
//! `roofing`, `concrete`, `timber`, `canvas`, `glass` (for a `pane` only),
//! `straw`, `tiles`, `rust`, `stone`, `rubber`, `brick`, `plaster`, or
//! `paint` - the default, a flat colour with no texture, which none of the
//! built-in models leaves on anything. Prop
//! space is metres: x along the prop's length, y up from the ground it
//! stands on, z across, centred on x and z. The game stretches a model to
//! the footprint and height it placed the prop at, so a model is drawn at
//! the size it is usually placed at, and only squashed or stretched a
//! little - or, for a tank or a stack of crates, made taller or shorter.

use macroquad::math::Vec3;

use super::interp;
use crate::embedded::{embedded, Embedded};
use crate::mesh::MeshBuilder;

/// A prop's model, read and built.
pub struct PropModel {
    pub title: String,
    /// Drawn in its own colours.
    pub body: MeshBuilder,
    /// Drawn white, for the game to tint.
    pub paint: MeshBuilder,
    /// The corners of the box round both parts.
    pub min: Vec3,
    pub max: Vec3,
}

impl std::fmt::Debug for PropModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PropModel")
            .field("title", &self.title)
            .field("min", &self.min)
            .field("max", &self.max)
            .finish_non_exhaustive()
    }
}

impl PropModel {
    pub(super) fn new(title: String, body: MeshBuilder, paint: MeshBuilder) -> Self {
        let (min, max) = body
            .vertices
            .iter()
            .chain(&paint.vertices)
            .map(|v| v.position)
            .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)));
        Self {
            title,
            body,
            paint,
            min,
            max,
        }
    }
}

/// Reads and builds a prop's model.
pub fn parse_prop(text: &str) -> Result<PropModel, String> {
    interp::parse_prop(text)
}

/// Every prop model built into the executable, by name.
const BUILT_IN: [(&str, Embedded); 9] = [
    ("container", embedded!("container.model")),
    ("crates", embedded!("crates.model")),
    ("barrels", embedded!("barrels.model")),
    ("pipes", embedded!("pipes.model")),
    ("scrap", embedded!("scrap.model")),
    ("tank", embedded!("tank.model")),
    ("hay_bale", embedded!("hay_bale.model")),
    ("parked_car", embedded!("parked_car.model")),
    ("mall_sign", embedded!("mall_sign.model")),
];

/// The names of every built-in prop model.
#[cfg(test)]
pub fn prop_names() -> impl Iterator<Item = &'static str> {
    BUILT_IN.iter().map(|(name, _)| *name)
}

/// The prop model called `name`: `assets/models/<name>.model` from the
/// working directory if there is one and it reads cleanly, the built-in
/// one otherwise - like [`super::Car::load`]. `None` if there is no
/// built-in model by that name.
pub fn load_prop(name: &str) -> Option<PropModel> {
    let built_in = BUILT_IN.iter().find(|(n, _)| *n == name)?.1.text();
    let path = format!("assets/models/{name}.model");
    if let Ok(text) = std::fs::read_to_string(&path) {
        if text != built_in {
            match parse_prop(&text) {
                Ok(model) => return Some(model),
                Err(error) => eprintln!("{path}: {error} - using the built-in model"),
            }
        }
    }
    Some(parse_prop(&built_in).unwrap_or_else(|error| panic!("built-in prop `{name}`: {error}")))
}
