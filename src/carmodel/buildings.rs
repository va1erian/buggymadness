//! Building models: every house, shop, block of flats, church, strip mall,
//! hangar and barn, in the same language as the cars and props, built once per
//! building at that building's own size.
//!
//! A building model starts `building-model 1` and takes every statement a
//! prop does, `material` included, but builds only the `body` part. It is
//! built once for every building that uses it, and the game gives it that
//! building's sizes and colours as names it can use anywhere a number or a
//! colour goes - see `townscape::building` for the full list. Model space
//! is metres: the ground floor's level at y = 0, the walls' middle at
//! x = z = 0, x along the street and +z towards it.
//!
//! Buildings vary, so the language has what a model of any size needs:
//!
//! | statement | does |
//! |---|---|
//! | `row from=`*point* `to=`*point* `pitch=`*n* (`margin=`) ... `end` | builds what it holds once in the middle of each of the `floor((length - margin) / pitch)` equal shares of the way - or `count=` of them |
//! | `stack count=`*n* `step=`*vector* ... `end` | builds what it holds `n` times, each `step` on from the last |
//! | `if` *number* (or *a* `<`/`>` *b*) ... `else` ... `end` | builds one side or the other; a lone number counts as true above 0.5 |
//! | `pane at= size=`*w,h* | a flat rectangle facing +Z: as `glass`, a window with its frame and glazing bars |
//!
//! Inside a `row` or a `stack`, `index` is the copy's number from 0 and
//! `spacing` how far apart the copies are. What a repeat holds is built
//! afresh for every copy, so - as with a `define` used more than once - a
//! `let`, `palette`, `point` or `define` inside one fails on its second copy:
//! name values outside it, and work out what varies from `index` and
//! `spacing` where it is used. An `if` does not put back the colour or the
//! material it sets; a `row`, a `stack` and a `group` do. A number may be a sum and a
//! product - `hx+0.45`, `eaves-overhang*rise/hz`, `index%3` - with products
//! binding tighter and no brackets.

use super::interp::{parse_building, Template, MATERIALS};
use crate::embedded::{embedded, Embedded};

/// Every building model built into the executable, by name.
const BUILT_IN: [(&str, Embedded); 5] = [
    ("house", embedded!("house.model")),
    ("church", embedded!("church.model")),
    ("mall", embedded!("mall.model")),
    ("hangar", embedded!("hangar.model")),
    ("barn", embedded!("barn.model")),
];

/// The names of every built-in building model.
pub fn building_names() -> impl Iterator<Item = &'static str> {
    BUILT_IN.iter().map(|(name, _)| *name)
}

/// The building model called `name`: `assets/models/<name>.model` from the
/// working directory if there is one and `check` passes it, the built-in
/// one otherwise. `None` if there is no built-in model by that name.
pub fn load_building(
    name: &str,
    check: impl Fn(&BuildingModel) -> Result<(), String>,
) -> Option<BuildingModel> {
    let built_in = BUILT_IN.iter().find(|(n, _)| *n == name)?.1.text();
    let path = format!("assets/models/{name}.model");
    if let Ok(text) = std::fs::read_to_string(&path) {
        if text != built_in {
            match parse_building(&text).and_then(|m| check(&m).map(|_| m)) {
                Ok(model) => return Some(model),
                Err(error) => eprintln!("{path}: {error} - using the built-in model"),
            }
        }
    }
    Some(parse_building(&built_in).unwrap_or_else(|e| panic!("built-in building `{name}`: {e}")))
}

/// A building's model, read, to be built for each building.
pub type BuildingModel = Template;

/// The vertex alpha a model's material `name` gives its shapes, if there
/// is one by that name: what the town shader paints the surface by.
pub fn material_alpha(name: &str) -> Option<f32> {
    MATERIALS.iter().find(|(n, _)| *n == name).map(|&(_, a)| a)
}
