//! One building's model: its text model (`assets/models/*.model`, see
//! [`crate::carmodel::BuildingModel`]) built at the building's own size, in
//! its town's colours, and stood on its pad.
//!
//! Every building model is given these names:
//!
//! | name | is |
//! |---|---|
//! | `hx`, `hz` | half the building's length along the street, and half its depth |
//! | `floors`, `storey` | how many floors it has, and how tall each is |
//! | `eaves` | the walls' height above the ground floor |
//! | `foot` | how far below the ground floor the plinth reaches (negative) |
//! | `gable`, `flat`, `barrel` | `1` for the roof it has, `0` for the others |
//! | `rise` | how far its roof rises above the eaves |
//! | `shop`, `block` | `1` for a shop or a block of flats or offices, else `0` |
//! | `dice`, `dice2` | two numbers from 0 to 1 of its own, for its details |
//! | colours `wall`, `roof`, `trim`, `awning`, `awning2`, `awning3` | its own colours from the town's palette |
//! | colours `stone`, `glass`, `wood`, `roofing` | the town's common colours |
//! | material `wall` | what its walls are built of |

use macroquad::prelude::*;

use super::palette::{self, Palette, GLASS, ROOFING, STONE, WOOD};
use crate::carmodel::{load_building, material_alpha, BuildingModel};
use crate::mesh::MeshBuilder;
use crate::world::settlements::{perp, Building, Roof, Use, BARREL_RISE, STOREY};

/// Which model each use of building is built from.
fn model_name(kind: Use) -> &'static str {
    match kind {
        Use::House | Use::Shop | Use::Block => "house",
        Use::Church => "church",
        Use::Mall => "mall",
        Use::Hangar => "hangar",
        Use::Barn => "barn",
    }
}

/// Every building model, read once per world.
pub(super) struct Models {
    models: Vec<(&'static str, BuildingModel)>,
    /// The models that have failed to build a building, each reported once.
    failed: std::cell::RefCell<Vec<&'static str>>,
}

impl Models {
    pub(super) fn load() -> Self {
        let models = crate::carmodel::building_names()
            .map(|name| {
                let model = load_building(name, |model| {
                    samples(name)
                        .try_for_each(|b| inputs_build(model, &b, &Palette::sample()).map(drop))
                })
                .unwrap_or_else(|| panic!("no building model `{name}`"));
                (name, model)
            })
            .collect();
        Self {
            models,
            failed: std::cell::RefCell::new(Vec::new()),
        }
    }

    fn get(&self, kind: Use) -> &BuildingModel {
        let name = model_name(kind);
        &self
            .models
            .iter()
            .find(|(n, _)| *n == name)
            .expect("every use of building has a model")
            .1
    }
}

/// Buildings of every shape a model called `name` is built for - what an
/// edited model is tried on before it is used.
pub(super) fn samples(name: &str) -> impl Iterator<Item = Building> + '_ {
    let uses = [
        Use::House,
        Use::Shop,
        Use::Block,
        Use::Church,
        Use::Mall,
        Use::Hangar,
        Use::Barn,
    ];
    uses.into_iter()
        .filter(move |&kind| model_name(kind) == name)
        .flat_map(|kind| {
            [Roof::Gable, Roof::Flat, Roof::Barrel]
                .into_iter()
                .flat_map(move |roof| {
                    [
                        (1u8, 3.0f32, 0u32),
                        (2, 7.0, 1),
                        (6, 12.0, 2),
                        (14, 40.0, 5),
                    ]
                    .map(move |(floors, half, tone)| Building {
                        centre: Vec2::ZERO,
                        along: Vec2::X,
                        front: Vec2::Y,
                        half: Vec2::new(half, (half * 0.7).max(3.0)),
                        floors,
                        roof,
                        kind,
                        tone,
                        base: 0.0,
                        foot: -2.0,
                    })
                })
        })
}

/// What `building`'s model is given, and the model built with it.
fn inputs_build(
    model: &BuildingModel,
    building: &Building,
    palette: &Palette,
) -> Result<MeshBuilder, String> {
    let (hx, hz) = (building.half.x, building.half.y);
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    let rise = match building.roof {
        Roof::Gable => hx.min(hz) * 0.9,
        Roof::Flat => 0.0,
        Roof::Barrel => hz * BARREL_RISE,
    };
    let dice = |shift: u32| ((building.tone >> shift) & 0xFF) as f32 / 255.0;
    let scalars = [
        ("hx", hx),
        ("hz", hz),
        ("floors", building.floors as f32),
        ("storey", STOREY),
        ("eaves", building.wall_height()),
        ("foot", building.foot - building.base),
        ("gable", flag(building.roof == Roof::Gable)),
        ("flat", flag(building.roof == Roof::Flat)),
        ("barrel", flag(building.roof == Roof::Barrel)),
        ("rise", rise),
        ("shop", flag(building.kind == Use::Shop)),
        ("block", flag(building.kind == Use::Block)),
        ("dice", dice(3)),
        ("dice2", dice(11)),
    ];
    let wall = palette.wall(building.kind, building.tone);
    let awning = |k: u32| palette::pick(palette.awnings, building.tone.rotate_left(k * 5) >> 4);
    let colours = [
        ("wall", wall),
        ("roof", palette.roof(building.tone)),
        ("trim", palette.trim(building.tone)),
        ("awning", awning(0)),
        ("awning2", awning(1)),
        ("awning3", awning(2)),
        ("stone", STONE),
        ("glass", GLASS),
        ("wood", WOOD),
        ("roofing", ROOFING),
    ];
    let walls = palette::wall_material(building.kind, wall);
    let materials = [(
        "wall",
        material_alpha(walls).expect("a wall material is a material"),
    )];
    model
        .build(&scalars, &colours, &materials)
        .map(|(_, mesh)| mesh)
}

/// Adds `building`, built from its model, to `b`.
pub(super) fn build(b: &mut MeshBuilder, building: &Building, palette: &Palette, models: &Models) {
    // Model +z faces the street: turned so x runs along it, and half a turn
    // more when the street lies the other way.
    let a = building.along;
    let mut rot = Quat::from_rotation_y((-a.y).atan2(a.x));
    if building.front.dot(perp(a)) < 0.0 {
        rot *= Quat::from_rotation_y(std::f32::consts::PI);
    }
    let origin = Vec3::new(building.centre.x, building.base, building.centre.y);
    let mesh = match inputs_build(models.get(building.kind), building, palette) {
        Ok(mesh) => mesh,
        Err(error) => {
            // A building whose model will not build at its size still stands
            // as a plain block, so its walls are never invisible.
            let name = model_name(building.kind);
            if !models.failed.borrow().contains(&name) {
                eprintln!("building model `{name}`: {error} - drawing plain blocks instead");
                models.failed.borrow_mut().push(name);
            }
            let (low, high) = (building.foot - building.base, building.wall_height());
            b.box_at(
                origin,
                rot,
                Vec3::new(0.0, (low + high) * 0.5, 0.0),
                Vec3::new(building.half.x, (high - low) * 0.5, building.half.y),
                palette.wall(building.kind, building.tone),
                material_alpha("plaster").expect("plaster is a material"),
            );
            return;
        }
    };
    let first = b.vertices.len() as u16;
    let glass = (material_alpha("glass").expect("glass is a material") * 255.0).round() as u8;
    let mut k = 0;
    let vertices = &mesh.vertices;
    while k < vertices.len() {
        let mut v = vertices[k];
        if v.color[3] == glass && k + 4 <= vertices.len() {
            // A window: its four corners, given a seed of their own in whole
            // steps of two on `u`, so each gets its own curtains and tilt.
            let centre = vertices[k..k + 4]
                .iter()
                .map(|v| origin + rot * v.position)
                .sum::<Vec3>()
                * 0.25;
            let seed = (centre.x * 7.13 + centre.y * 3.71 + centre.z * 5.29).abs() as u32 % 61;
            for mut pane in vertices[k..k + 4].iter().copied() {
                pane.uv.x += seed as f32 * 2.0;
                b.vertices.push(place(pane, origin, rot));
            }
            k += 4;
            continue;
        }
        v = place(v, origin, rot);
        b.vertices.push(v);
        k += 1;
    }
    b.indices.extend(mesh.indices.iter().map(|&i| i + first));
}

fn place(mut v: macroquad::models::Vertex, origin: Vec3, rot: Quat) -> macroquad::models::Vertex {
    v.position = origin + rot * v.position;
    v.normal = (rot * v.normal.truncate()).extend(v.normal.w);
    v
}
