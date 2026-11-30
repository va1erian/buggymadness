//! The outskirts' props, drawn from their text models
//! (`assets/models/*.model`, see [`crate::carmodel::PropModel`]), and the
//! painted bays of their car parks.

use macroquad::prelude::*;

use super::palette::Palette;
use super::Batcher;
use crate::carmodel::{load_prop, PropModel};
use crate::mesh::MeshBuilder;
use crate::terrain::Terrain;
use crate::world::settlements::{parking_rows, Building, Cover, Lot, Prop, PropKind, Town, BAY};

/// How far a bay's lines stand above the tarmac, in metres.
const LINE_RAISE: f32 = 0.04;
/// Height of one container, which a stack is drawn in.
const CONTAINER: f32 = 2.6;

/// Every prop's model, read once per world.
pub(super) struct Models {
    models: Vec<(PropKind, PropModel)>,
}

/// The kinds of prop, and the model each is drawn from.
const MODELS: [(PropKind, &str); 9] = [
    (PropKind::Container, "container"),
    (PropKind::Crates, "crates"),
    (PropKind::Barrels, "barrels"),
    (PropKind::Pipes, "pipes"),
    (PropKind::Scrap, "scrap"),
    (PropKind::Tank, "tank"),
    (PropKind::HayBale, "hay_bale"),
    (PropKind::Car, "parked_car"),
    (PropKind::Sign, "mall_sign"),
];

impl Models {
    pub(super) fn load() -> Self {
        Self {
            models: MODELS
                .iter()
                .map(|&(kind, name)| {
                    let model = load_prop(name).unwrap_or_else(|| panic!("no prop model `{name}`"));
                    (kind, model)
                })
                .collect(),
        }
    }

    pub(super) fn get(&self, kind: PropKind) -> &PropModel {
        &self
            .models
            .iter()
            .find(|(k, _)| *k == kind)
            .expect("every kind of prop has a model")
            .1
    }
}

/// The tint of a prop's paint part, from its kind and `tone`.
fn tint(kind: PropKind, tone: u32) -> Vec3 {
    const CONTAINERS: [Vec3; 6] = [
        Vec3::new(0.62, 0.20, 0.12),
        Vec3::new(0.16, 0.30, 0.52),
        Vec3::new(0.20, 0.42, 0.26),
        Vec3::new(0.82, 0.48, 0.12),
        Vec3::new(0.80, 0.80, 0.76),
        Vec3::new(0.45, 0.46, 0.48),
    ];
    const CARS: [Vec3; 8] = [
        Vec3::new(0.85, 0.85, 0.83),
        Vec3::new(0.08, 0.08, 0.09),
        Vec3::new(0.55, 0.56, 0.58),
        Vec3::new(0.60, 0.08, 0.07),
        Vec3::new(0.12, 0.22, 0.45),
        Vec3::new(0.30, 0.32, 0.34),
        Vec3::new(0.14, 0.32, 0.20),
        Vec3::new(0.70, 0.62, 0.45),
    ];
    const DRUMS: [Vec3; 4] = [
        Vec3::new(0.12, 0.28, 0.55),
        Vec3::new(0.62, 0.14, 0.10),
        Vec3::new(0.78, 0.62, 0.12),
        Vec3::new(0.22, 0.38, 0.22),
    ];
    const SIGNS: [Vec3; 5] = [
        Vec3::new(0.80, 0.12, 0.10),
        Vec3::new(0.10, 0.35, 0.70),
        Vec3::new(0.95, 0.70, 0.10),
        Vec3::new(0.12, 0.55, 0.30),
        Vec3::new(0.50, 0.15, 0.55),
    ];
    const TANKS: [Vec3; 3] = [
        Vec3::new(0.80, 0.80, 0.77),
        Vec3::new(0.40, 0.48, 0.40),
        Vec3::new(0.62, 0.64, 0.66),
    ];
    const PIPES: [Vec3; 3] = [
        Vec3::new(0.15, 0.15, 0.16),
        Vec3::new(0.48, 0.30, 0.18),
        Vec3::new(0.70, 0.56, 0.18),
    ];
    let palette: &[Vec3] = match kind {
        PropKind::Container => &CONTAINERS,
        PropKind::Car | PropKind::Scrap => &CARS,
        PropKind::Barrels => &DRUMS,
        PropKind::Sign => &SIGNS,
        PropKind::Tank => &TANKS,
        PropKind::Pipes => &PIPES,
        PropKind::Crates => &[Vec3::new(0.18, 0.30, 0.42), Vec3::new(0.30, 0.36, 0.22)],
        PropKind::HayBale => &[Vec3::ONE],
    };
    super::palette::pick(palette, tone)
}

/// Side of the squares the outskirts are batched by, in metres: each
/// square's buildings, props and bays go into meshes of their own, so the
/// country round a town is culled piece by piece rather than drawn whole
/// from a kilometre off.
const CELL: f32 = 250.0;

/// One thing of the outskirts to draw.
enum Item<'a> {
    Building(&'a Building),
    Prop(&'a Prop),
    Bays(&'a Lot),
}

/// Adds `town`'s outskirts - its buildings, its props and its car parks'
/// bays - to `batch`, square by square.
pub(super) fn build(
    batch: &mut Batcher,
    terrain: &Terrain,
    town: &Town,
    (models, buildings): (&Models, &super::building::Models),
    palette: &Palette,
) {
    let mut items: Vec<(Vec2, Item)> = town.buildings[town.core..]
        .iter()
        .map(|b| (b.centre, Item::Building(b)))
        .chain(town.props.iter().map(|p| (p.centre, Item::Prop(p))))
        .chain(
            town.lots
                .iter()
                .filter(|l| l.cover == Cover::Parking)
                .map(|l| (l.centre, Item::Bays(l))),
        )
        .collect();
    let cell = |p: Vec2| ((p.x / CELL).floor() as i32, (p.y / CELL).floor() as i32);
    // A stable sort keeps each square's items in the order they were laid.
    items.sort_by_key(|(p, _)| cell(*p));
    let mut current = None;
    for (p, item) in items {
        if current.replace(cell(p)).is_some_and(|c| c != cell(p)) {
            batch.flush();
        }
        match item {
            Item::Building(b) => {
                let at = Vec3::new(b.centre.x, b.base, b.centre.y);
                super::building::build(batch.next(at), b, palette, buildings);
            }
            Item::Prop(prop) => prop_mesh(batch, prop, models),
            Item::Bays(lot) => bays(batch, terrain, lot),
        }
    }
}

fn prop_mesh(batch: &mut Batcher, prop: &Prop, models: &Models) {
    let model = models.get(prop.kind);
    let origin = Vec3::new(prop.centre.x, prop.base, prop.centre.y);
    let rot = Quat::from_rotation_y((-prop.along.y).atan2(prop.along.x));
    let b = batch.next(origin);
    if prop.kind == PropKind::Container {
        // A stack is the one container drawn again on top, each its own
        // colour.
        let count = (prop.height / CONTAINER).round().max(1.0) as u32;
        for k in 0..count {
            let at = origin + Vec3::Y * (k as f32 * CONTAINER);
            place(
                b,
                model,
                at,
                rot,
                1.0,
                tint(prop.kind, prop.tone >> (k * 7)),
            );
        }
        return;
    }
    let stretch = prop.height / model.max.y.max(0.1);
    place(b, model, origin, rot, stretch, tint(prop.kind, prop.tone));
}

/// Copies `model` into `b`, standing at `origin` turned by `rot`, its
/// height stretched by `stretch` and its paint part tinted `paint`.
fn place(
    b: &mut MeshBuilder,
    model: &PropModel,
    origin: Vec3,
    rot: Quat,
    stretch: f32,
    paint: Vec3,
) {
    for (part, tint) in [(&model.body, Vec3::ONE), (&model.paint, paint)] {
        let first = b.vertices.len() as u16;
        for vertex in &part.vertices {
            let mut v = *vertex;
            let p = v.position;
            v.position = origin + rot * Vec3::new(p.x, p.y * stretch, p.z);
            // Normals stretch the other way, to stay square to the surface.
            let n = Vec3::new(v.normal.x, v.normal.y / stretch, v.normal.z).normalize_or(Vec3::Y);
            v.normal = (rot * n).extend(v.normal.w);
            for (c, t) in v.color.iter_mut().zip(tint.to_array()) {
                *c = (*c as f32 * t.min(1.0)).round() as u8;
            }
            b.vertices.push(v);
        }
        b.indices.extend(part.indices.iter().map(|&i| i + first));
    }
}

/// The painted lines between a car park's bays.
fn bays(batch: &mut Batcher, terrain: &Terrain, lot: &Lot) {
    let count = ((lot.half.x * 2.0 - 2.0) / BAY).floor() as usize;
    let centre = Vec3::new(
        lot.centre.x,
        terrain.height(lot.centre.x, lot.centre.y),
        lot.centre.y,
    );
    let b = batch.next(centre);
    let paint = Vec3::new(0.86, 0.86, 0.82);
    let across = lot.along * 0.06;
    for (y0, y1) in parking_rows() {
        for k in 0..=count {
            let x = -lot.half.x + 1.0 + k as f32 * BAY;
            let (from, to) = (lot.point(x, y0), lot.point(x, y1));
            let corner = |p: Vec2| Vec3::new(p.x, terrain.height(p.x, p.y) + LINE_RAISE, p.y);
            let mut quad = [
                corner(from - across),
                corner(from + across),
                corner(to + across),
                corner(to - across),
            ];
            if (quad[1] - quad[0]).cross(quad[3] - quad[0]).y < 0.0 {
                quad.reverse();
            }
            b.quad(quad[0], quad[1], quad[2], quad[3], paint, 1.0);
        }
    }
}
