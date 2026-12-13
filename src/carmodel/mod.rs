//! Car models: plain-text descriptions of a car's shape, after the texture
//! recipes in [`crate::texgen`], read and built into meshes at start-up.
//!
//! ```text
//! vehicle-model 1
//! title Sand rail
//! palette cage 0.27,0.28,0.30
//! let main 0.026
//! point dash 0.41,0.55,-0.80
//! part body
//! gloss 0.6
//! colour cage
//! sweep r=main bend=0.14 mirror  0.40,0,-0.80 dash 0.31,1.21,-0.30
//! ...
//! ```
//!
//! The first line names the format. Each line after it is a statement: a
//! keyword, then words - `key=value` arguments, bare flags, and positional
//! values. A `#` starts a comment, and a line that starts with whitespace
//! continues the statement above it, so long point lists wrap. Space is
//! body space: metres, x right, y up, forward -z, the origin at the car's
//! centre of mass; the wheels hang at `(±0.95, 0.38 - travel, ±1.42)`.
//!
//! **Values.** A number is a literal or a `let` name, either optionally
//! negated, and may be a product: `-hoop_z`, `brace*1.2`. A point is
//! `x,y,z`, a `point` name, or a name plus an offset (`roof+0,0.02,0`), and
//! a leading `~` mirrors it across the centreline. A colour is `r,g,b` or a
//! `palette` name, optionally scaled (`alloy*0.75`). `wheel_radius`,
//! `wheel_width` and the colour `white` are predefined. Angles are degrees.
//!
//! **State and names.**
//!
//! | statement | does |
//! |---|---|
//! | `title` *words* | the name the game shows |
//! | `livery` *colour* | the colour the player's own car is painted, over the game's |
//! | `palette` *name colour* / `let` *name number* / `point` *name point* | names a value; a name is given once |
//! | `anchor` *name point* | a point the game reads (below), also usable as a point |
//! | `suspension rail\|strut damper=`*length* | how the corners are drawn (below) |
//! | `part` *name* | which part the shapes after it build |
//! | `colour` *colour* / `gloss` *0..1* | the colour and sheen of the shapes after it |
//! | `light` *gain* | the shapes after it are lamps that come on at dusk, *gain* times brighter than their colour (up to 16); `0` for none |
//! | `group` *placement* ... `end` | places everything between as one |
//! | `define` *name* ... `end`, `use` *name placement* | a named piece, built wherever it is used |
//!
//! A placement is `at=`*point* (origin), `axis=`*vector* (turns local +X
//! onto it), `rot=`*x,y,z* (degrees about X, then Y, then Z, after `axis`)
//! and `scale=`, plus the modifiers every shape takes too: `mirror` (adds
//! the mirror image across x = 0), and `around=`*n* with `around_axis=`
//! (default `1,0,0`) and `around_phase=` (n copies spun round the axis).
//! A shape with the flag `paint` goes into the `paint` part in white.
//!
//! **Shapes.**
//!
//! | shape | arguments (default) | builds |
//! |---|---|---|
//! | `tube` *a b* | `r`, `sides` (8) | an open tube, its ends pushed out to meet other tubes |
//! | `rod` *a b* | `r`, `r_to` (`r`), `sides` (10) | a capped, tapered cylinder |
//! | `sweep` *points...* | `r`, `sides` (8), `bend` (0), `steps` (4), `closed` | a tube along a path, its corners bent round `bend` |
//! | `hoop` | `at`, `normal`, `radius`, `r`, `sides` (6), `segments` (20) | a closed ring of tube |
//! | `lathe` *x,r ...* | frame, `sides` (12), `arc` (`0,360`) | a surface of revolution about local X; repeat a point for a crease |
//! | `box` | frame, `half`, `bevel` (0) | a box with bevelled edges |
//! | `bar` *a b* | `w`, `t`, `w_to`, `t_to`, `up` (`0,1,0`), `face`, `end`, `open` | a flat-faced, tapering bar; `face` colours its `up` side, `end` its far cap; `open` leaves the near cap off |
//! | `poly` *points...* | `normal` (from the winding) | one flat polygon |
//! | `loft` *flags* `\|` *section* `\|` ... | `closed`, `caps`, `smooth`, `half` | a skin through sections of `x,y,z` or `x,y` points after a `z=`; `half` mirrors each half-section |
//!
//! **Parts** are `paint` (tinted per car), `body`, `wheel` (one wheel, axle
//! along X, outer face +X), `wheel_far` (the same, cheap), `caliper` (the
//! right-hand one, about the hub), and the suspension's `carrier`, `damper`
//! (top eye at the origin, body down +X) and `foot` (bottom eye at the
//! origin, up +X). **Anchors** the game reads: `front_shock_top` and
//! `rear_shock_top` (right-hand damper top eyes), `diff` (where a rail's
//! driveshafts start), `exhaust_tip` and `exhaust_aim` (the boost flame,
//! mirrored to both sides). A `rail` draws long-travel wishbones, trailing
//! arms and driveshafts; a `strut` a damper and a lower arm hidden in the
//! arch.
//!
//! Props - the junk, cars and signs about a town's outskirts - are written
//! in the same language under a `prop-model 1` header (see [`props`]), and
//! every building under `building-model 1` (see [`buildings`]).
//!
//! The models are built into the executable, deflated (`build.rs`); a copy of `assets/models`
//! beside the working directory overrides them, so a model can be edited
//! and seen (`--buggy-tour --car <name>`) without a rebuild. Mistakes are
//! reported with their line number when the model is read.
//!
//! Anchors are read through every open group, so they land in body space;
//! one whose name ends in `_aim` is a direction and is only turned. A group
//! or a `use` puts the part, colour, gloss and light back as they were when it
//! closes. Names are global and given once, so name values outside any
//! `define` that is used more than once.

use std::collections::HashMap;
use std::sync::Mutex;

use macroquad::math::Vec3;

use crate::embedded::embedded;
use crate::mesh::MeshBuilder;

mod buildings;
mod interp;
mod place;
mod prims;
mod props;
pub mod shapes;
mod showcase;
mod syntax;

#[cfg(test)]
mod tests;

pub use buildings::{building_names, load_building, material_alpha, BuildingModel};
pub use props::{load_prop, PropModel};
#[cfg(test)]
pub use props::{parse_prop, prop_names};

/// The templates a model builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Paint,
    Body,
    Wheel,
    WheelFar,
    Caliper,
    Carrier,
    Damper,
    Foot,
}

impl Slot {
    pub const COUNT: usize = 8;
    pub const ALL: [Slot; Self::COUNT] = [
        Slot::Paint,
        Slot::Body,
        Slot::Wheel,
        Slot::WheelFar,
        Slot::Caliper,
        Slot::Carrier,
        Slot::Damper,
        Slot::Foot,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Slot::Paint => "paint",
            Slot::Body => "body",
            Slot::Wheel => "wheel",
            Slot::WheelFar => "wheel_far",
            Slot::Caliper => "caliper",
            Slot::Carrier => "carrier",
            Slot::Damper => "damper",
            Slot::Foot => "foot",
        }
    }
}

/// How a model's corners are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suspension {
    /// Long-travel wishbones in front, trailing arms and driveshafts behind.
    Rail,
    /// A damper and a lower arm, tucked up inside the wheel arch.
    Strut,
}

/// A model read and built.
pub struct Model {
    pub title: String,
    /// The colour the player's own car is painted; the game's otherwise.
    pub livery: Option<Vec3>,
    parts: [MeshBuilder; Slot::COUNT],
    anchors: HashMap<String, Vec3>,
    pub suspension: Suspension,
    /// Length of a damper body, top eye to where the shaft comes out.
    pub damper: f32,
}

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Model")
            .field("title", &self.title)
            .field("suspension", &self.suspension)
            .finish_non_exhaustive()
    }
}

impl Model {
    pub fn part(&self, slot: Slot) -> &MeshBuilder {
        &self.parts[slot as usize]
    }

    /// A named anchor, in body space.
    pub fn anchor(&self, name: &str) -> Option<Vec3> {
        self.anchors.get(name).copied()
    }
}

/// Reads and builds a model.
pub fn parse(text: &str) -> Result<Model, String> {
    interp::parse(text)
}

/// The car `--car` named, over the saved choice.
static CHOSEN: Mutex<Option<Car>> = Mutex::new(None);

/// The cars there are to drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Car {
    Buggy,
    Stratos,
}

impl Car {
    pub const ALL: [Car; 2] = [Car::Buggy, Car::Stratos];

    /// The model's file name, and the `--car` argument that picks it.
    pub fn name(self) -> &'static str {
        match self {
            Car::Buggy => "buggy",
            Car::Stratos => "stratos",
        }
    }

    /// The car named by `--car`, if one was and the car screen has not
    /// changed it since.
    pub fn chosen() -> Option<Car> {
        *CHOSEN.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes `name` the car for this run, over the saved choice; false if
    /// there is no car by that name.
    pub fn choose(name: &str) -> bool {
        let car = Self::ALL.into_iter().find(|car| car.name() == name);
        if car.is_some() {
            *CHOSEN.lock().unwrap_or_else(|e| e.into_inner()) = car;
        }
        car.is_some()
    }

    /// Lets the saved choice decide again, once the player has picked a car
    /// on the car screen.
    pub fn forget_chosen() {
        *CHOSEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// The car at `index` in [`Car::ALL`], wrapping.
    pub fn from_index(index: usize) -> Car {
        Self::ALL[index % Self::ALL.len()]
    }

    /// The model built into the executable, inflated.
    fn built_in(self) -> String {
        match self {
            Car::Buggy => embedded!("buggy.model"),
            Car::Stratos => embedded!("stratos.model"),
        }
        .text()
    }

    /// The car's model: `assets/models/<name>.model` from the working
    /// directory if there is one and it reads cleanly, the built-in one
    /// otherwise. A broken override is reported and skipped, never fatal.
    pub fn load(self) -> Model {
        let built_in = self.built_in();
        let path = format!("assets/models/{}.model", self.name());
        if let Ok(text) = std::fs::read_to_string(&path) {
            if text != built_in {
                match parse(&text) {
                    Ok(model) => return model,
                    Err(error) => eprintln!("{path}: {error} - using the built-in model"),
                }
            }
        }
        parse(&built_in).unwrap_or_else(|error| panic!("built-in model `{}`: {error}", self.name()))
    }
}
