//! Knockable roadside props, which a car sends flying.
//!
//! Marker posts, tyre walls, billboards, street lamps and cones.
//! Each prop is registered once, when the trackside furniture and the towns
//! are built, through a [`PropSink`]: its mesh (built in world space by the
//! same code that used to bake it into a static section), a few boxes for
//! collision, and a mass. Standing, a prop is baked into the mesh of the
//! [`CELL`]-sized square it stands in, so a stretch of them still costs one
//! draw call. Struck, it leaves that mesh (the square is rebuilt) and becomes
//! a [`body::Body`]: a plain rigid box compound with gravity, impulses at the
//! corners of its boxes against the ground, the cars, the walls and the other
//! props, and friction. Nothing fancy: enough for it to fly, tumble and come
//! to rest. Once it has, it is baked back into the square it lies in, where
//! it can be struck again.
//!
//! None of this touches [`crate::vehicle::Vehicle::step`]: the props are
//! stepped by the game beside the cars' contacts with each other, so the
//! headless benchmarks and race simulations drive exactly as they did.

use std::collections::HashMap;

use macroquad::models::Vertex;
use macroquad::prelude::*;

use crate::lights::Light;
use crate::mesh::MeshBuilder;

mod body;
mod draw;
mod step;
#[cfg(test)]
mod tests;

/// Side of the squares standing props are drawn in, in metres.
const CELL: f32 = 128.0;
/// Side of the squares standing props are looked up in, in metres.
const GRID: f32 = 8.0;

/// One box of a prop's collision shape, in the prop's own frame.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub centre: Vec3,
    pub half: Vec3,
}

impl Shape {
    pub const fn new(centre: Vec3, half: Vec3) -> Self {
        Self { centre, half }
    }
}

/// A prop as registered: how it stands, what it is made of, what it weighs.
pub struct PropDef {
    /// Centre of mass, standing, in world space.
    pos: Vec3,
    rot: Quat,
    mass: f32,
    /// Collision boxes about the centre of mass, in the prop's frame.
    shapes: Vec<Shape>,
    /// Distance from the centre of mass to the furthest corner of a box.
    reach: f32,
    /// The mesh about the centre of mass, in the prop's frame.
    vertices: Vec<Vertex>,
    indices: Vec<u16>,
    /// The lamp it carries, which goes out when it is knocked over.
    light: Option<Light>,
    /// For a lamp, `vertices` with the lamp's head no longer lit.
    unlit: Option<Vec<Vertex>>,
}

impl PropDef {
    /// Its mesh's vertices: dark, for a lamp that has been `knocked` over.
    fn vertices(&self, knocked: bool) -> &[Vertex] {
        match (&self.unlit, knocked) {
            (Some(unlit), true) => unlit,
            _ => &self.vertices,
        }
    }
}

/// Collects props as the furniture is built.
#[derive(Default)]
pub struct PropSink {
    defs: Vec<PropDef>,
}

impl PropSink {
    /// Registers a prop standing at `origin`, turned by `rot`, weighing
    /// `mass` kilograms, colliding as `shapes` (boxes in its own frame about
    /// `origin`). `draw` builds its mesh into the builder it is given, in
    /// world space, exactly as it would into a static mesh.
    pub fn add(
        &mut self,
        origin: Vec3,
        rot: Quat,
        mass: f32,
        shapes: &[Shape],
        draw: impl FnOnce(&mut MeshBuilder),
    ) {
        let mut builder = MeshBuilder::new();
        draw(&mut builder);
        let weight = |s: &Shape| (s.half.x * s.half.y * s.half.z).max(1e-4);
        let total: f32 = shapes.iter().map(weight).sum();
        let com = shapes.iter().map(|s| s.centre * weight(s)).sum::<Vec3>() / total.max(1e-4);
        let pos = origin + rot * com;
        let inverse = rot.inverse();
        let vertices = builder
            .vertices
            .into_iter()
            .map(|mut v| {
                v.position = inverse * (v.position - pos);
                v.normal = (inverse * v.normal.truncate()).extend(v.normal.w);
                v
            })
            .collect();
        let shapes: Vec<Shape> = shapes
            .iter()
            .map(|s| Shape::new(s.centre - com, s.half))
            .collect();
        let reach = shapes
            .iter()
            .map(|s| s.centre.length() + s.half.length())
            .fold(0.0, f32::max);
        self.defs.push(PropDef {
            pos,
            rot,
            mass,
            shapes,
            reach,
            vertices,
            indices: builder.indices,
            light: None,
            unlit: None,
        });
    }

    /// Gives the prop added last a lamp, which goes out when it falls.
    pub fn light(&mut self, light: Light) {
        if let Some(def) = self.defs.last_mut() {
            def.light = Some(light);
            // Knocked over, the lamp's head is a plain lit surface: a light
            // flag (`> 1`, see `mesh::light_flag`) becomes full gloss.
            let unlit = def
                .vertices
                .iter()
                .map(|v| {
                    let mut v = *v;
                    if v.normal.w > 1.0 {
                        v.normal.w = crate::mesh::gloss_flag(1.0);
                    }
                    v
                })
                .collect();
            def.unlit = Some(unlit);
        }
    }

    /// Everything registered so far, leaving the sink empty.
    pub fn take(&mut self) -> Vec<PropDef> {
        std::mem::take(&mut self.defs)
    }
}

/// Where a prop is and whether it is moving.
#[derive(Clone, Copy)]
struct Pose {
    pos: Vec3,
    rot: Quat,
    /// The body it is, while it is one.
    body: Option<usize>,
    /// Whether it has ever been knocked, which puts its lamp out.
    knocked: bool,
}

type Key = (i32, i32);

/// The [`GRID`] squares a circle of `radius` round `at` touches. A
/// standing prop is filed in every square its reach touches, so a query
/// looks only at the squares under what is asking.
fn squares(at: Vec3, radius: f32) -> impl Iterator<Item = Key> {
    let (lo, hi) = (
        key(at - Vec3::splat(radius), GRID),
        key(at + Vec3::splat(radius), GRID),
    );
    (lo.0..=hi.0).flat_map(move |x| (lo.1..=hi.1).map(move |z| (x, z)))
}

fn key(p: Vec3, size: f32) -> Key {
    ((p.x / size).floor() as i32, (p.z / size).floor() as i32)
}

/// Every knockable prop in the world, standing or flying.
pub struct Props {
    /// The towns' props first, then `defs[towns..]` the trackside's, which
    /// are rebuilt with the course.
    defs: Vec<PropDef>,
    towns: usize,
    poses: Vec<Pose>,
    bodies: Vec<body::Body>,
    /// Physics steps taken, for stepping the props every other one.
    tick: u32,
    /// Standing props by the [`GRID`] square they stand in.
    grid: HashMap<Key, Vec<u32>>,
    /// The meshes of the standing props, by [`CELL`] square.
    cells: HashMap<Key, draw::Cell>,
    /// Lamps that cannot fall, then those of the standing props that can.
    fixed_lights: Vec<Light>,
    lights: Vec<Light>,
}

impl Props {
    /// The props of the towns (`towns`) and of the trackside, with the lamps
    /// that never fall (`fixed_lights`), all standing.
    pub fn new(towns: Vec<PropDef>, trackside: Vec<PropDef>, fixed_lights: Vec<Light>) -> Self {
        let count = towns.len();
        let mut defs = towns;
        defs.extend(trackside);
        let mut props = Self {
            defs,
            towns: count,
            poses: Vec::new(),
            bodies: Vec::new(),
            grid: HashMap::new(),
            cells: HashMap::new(),
            fixed_lights,
            lights: Vec::new(),
            tick: 0,
        };
        props.reset();
        props
    }

    /// Swaps the trackside's props for `trackside`, and stands everything
    /// back up.
    pub fn replace_trackside(&mut self, trackside: Vec<PropDef>) {
        self.defs.truncate(self.towns);
        self.defs.extend(trackside);
        self.reset();
    }

    /// Stands every prop back where it was built, as for a new race.
    pub fn reset(&mut self) {
        self.poses = self
            .defs
            .iter()
            .map(|d| Pose {
                pos: d.pos,
                rot: d.rot,
                body: None,
                knocked: false,
            })
            .collect();
        self.bodies.clear();
        self.grid.clear();
        self.cells.clear();
        for index in 0..self.defs.len() {
            self.stand(index);
        }
        self.relight();
    }

    /// Every lamp still lit: the fixed ones and those still standing.
    pub fn lights(&self) -> &[Light] {
        &self.lights
    }

    /// Rebuilds the lamp list. A new allocation of a new length, which is
    /// what tells the lamp grid it has changed.
    fn relight(&mut self) {
        let mut lights = self.fixed_lights.clone();
        lights.extend(
            self.defs
                .iter()
                .zip(&self.poses)
                .filter(|(_, pose)| !pose.knocked)
                .filter_map(|(def, _)| def.light),
        );
        self.lights = lights;
    }

    /// Files prop `index` as standing where its pose says, in the lookup
    /// grid and in its square's mesh.
    fn stand(&mut self, index: usize) {
        let pos = self.poses[index].pos;
        for square in squares(pos, self.defs[index].reach) {
            self.grid.entry(square).or_default().push(index as u32);
        }
        self.cells
            .entry(key(pos, CELL))
            .or_default()
            .add(index as u32);
    }

    /// Takes prop `index` out of the grid and its square's mesh, and makes
    /// it a body, at rest.
    fn wake(&mut self, index: usize) {
        if self.poses[index].body.is_some() {
            return;
        }
        let pose = self.poses[index];
        for square in squares(pose.pos, self.defs[index].reach) {
            if let Some(list) = self.grid.get_mut(&square) {
                list.retain(|&i| i as usize != index);
            }
        }
        if let Some(cell) = self.cells.get_mut(&key(pose.pos, CELL)) {
            cell.remove(index as u32);
        }
        let def = &self.defs[index];
        self.bodies.push(body::Body::new(
            index,
            pose.pos,
            pose.rot,
            def.mass,
            &def.shapes,
        ));
        self.poses[index].body = Some(self.bodies.len() - 1);
        if !pose.knocked {
            self.poses[index].knocked = true;
            if def.light.is_some() {
                self.relight();
            }
        }
    }

    /// Bakes body `b` back into the standing props where it lies.
    fn settle(&mut self, b: usize) {
        let body = self.bodies.swap_remove(b);
        self.poses[body.prop] = Pose {
            pos: body.pos,
            rot: body.rot,
            body: None,
            knocked: true,
        };
        if let Some(moved) = self.bodies.get(b) {
            self.poses[moved.prop].body = Some(b);
        }
        self.stand(body.prop);
    }

    /// The standing props whose boxes may reach within `radius` of `at`.
    fn standing_near(&self, at: Vec3, radius: f32) -> Vec<usize> {
        let mut found = Vec::new();
        for square in squares(at, radius) {
            let Some(list) = self.grid.get(&square) else {
                continue;
            };
            for &i in list {
                let i = i as usize;
                let p = self.poses[i].pos;
                if p.distance_squared(at) < (radius + self.defs[i].reach).powi(2)
                    && !found.contains(&i)
                {
                    found.push(i);
                }
            }
        }
        found
    }

    /// How many props are moving.
    #[cfg(test)]
    pub fn moving(&self) -> usize {
        self.bodies.len()
    }
}
