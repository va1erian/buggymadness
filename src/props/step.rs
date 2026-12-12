//! One physics step of the props.
//!
//! Cars knock standing ones over, and the struck ones fly, tumble and come
//! to rest.

use macroquad::prelude::*;

use super::body::{edge_points, inside, resolve, Body, CarBox, Contact, Fixed, Surface};
use super::{Props, Shape};
use crate::terrain::Terrain;
use crate::vehicle::Vehicle;
use crate::world::settlements;

/// The most props moving at once; past it, the longest moving settles where
/// it is.
pub(super) const MAX_BODIES: usize = 32;
/// The props are stepped once every this many physics steps: a car at
/// 60 m/s still moves only half a metre between, well inside its own box.
const STEP_EVERY: u32 = 2;
/// Most space between the points sampled along a box's edges, in metres,
/// against a car - under the thickness of a car's box, so a lamp post
/// through one has points inside it even though none of its corners are -
/// and against another prop.
const CAR_SPACING: f32 = 0.35;
const PROP_SPACING: f32 = 0.7;
/// Prop on ground: a thud, and a good deal of scrape.
const GROUND: Surface = Surface {
    bounce: 0.25,
    friction: 0.7,
};
/// Prop on car: a struck prop flies off a bumper.
const CAR: Surface = Surface {
    bounce: 0.4,
    friction: 0.5,
};
/// Prop on prop, or on a wall.
const PROP: Surface = Surface {
    bounce: 0.2,
    friction: 0.5,
};
/// How much a car's blow is tipped upwards, so a struck prop takes off
/// rather than skating along the ground in front of the bumper.
const LIFT: f32 = 0.35;
/// Closing speed, in metres a second, above which a moving prop knocks a
/// standing one over rather than just leaning on it.
const KNOCK_SPEED: f32 = 1.5;
/// Below these speeds, on the ground, a prop counts as still...
const STILL_SPEED: f32 = 0.35;
const STILL_SPIN: f32 = 0.8;
/// ...and after this long still, in seconds, it is put back among the
/// standing props, where it lies.
const SETTLE_AFTER: f32 = 0.5;
/// Longest a prop may move for, in seconds, and furthest from any car it may
/// move, in metres, before it is settled regardless.
const MAX_AGE: f32 = 20.0;
const MAX_DISTANCE: f32 = 250.0;
/// How fast, per second, the ground takes a prop's spin away.
const GROUND_DAMPING: f32 = 3.0;
/// How far above the ground a corner still counts as on it, in metres.
const GROUND_SKIN: f32 = 0.02;
/// Radius of the circle a prop is taken as against the buildings' walls.
const WALL_RADIUS: f32 = 0.35;

/// The contacts between boxes `a` and `b` (each a centre of mass, a turn
/// and its shapes), with normals pointing from `b` into `a`: every point
/// along the edges of one inside a box of the other. `b` is a car if
/// `car`, which never pushes `a` out through its own floor.
pub(super) fn pair_contacts(
    a: (Vec3, Quat, &[Shape]),
    b: (Vec3, Quat, &[Shape]),
    car: bool,
    out: &mut Vec<Contact>,
) {
    let mut corners_in =
        |from: (Vec3, Quat, &[Shape]), into: (Vec3, Quat, &[Shape]), sign: f32, floor: bool| {
            let mut points = Vec::new();
            for s in from.2 {
                let near = from.0 + from.1 * s.centre;
                points.clear();
                for t in into.2 {
                    // Boxes whose spheres do not meet cannot touch.
                    let centre = into.0 + into.1 * t.centre;
                    if near.distance(centre) > s.half.length() + t.half.length() {
                        continue;
                    }
                    if points.is_empty() {
                        let spacing = if car { CAR_SPACING } else { PROP_SPACING };
                        edge_points(from.0, from.1, s, spacing, &mut points);
                    }
                    for &p in &points {
                        if let Some((normal, depth)) = inside(p, centre, into.1, t.half, floor) {
                            out.push(Contact {
                                point: p,
                                normal: normal * sign,
                                depth,
                            });
                        }
                    }
                }
            }
        };
    corners_in(a, b, 1.0, !car);
    corners_in(b, a, -1.0, true);
}

/// Where `body`'s corners are under the ground - taken as the plane
/// touching it under the prop's centre, which over a prop's few metres is
/// near enough, and two lookups of the ground rather than one a corner.
fn ground_contacts(terrain: &Terrain, body: &Body, shapes: &[Shape], reach: f32) -> Vec<Contact> {
    let y = body.pos.y;
    let floor = terrain.ground(body.pos.x, body.pos.z, y);
    if body.pos.y - reach > floor + 0.5 {
        return Vec::new();
    }
    let normal = terrain.ground_normal(body.pos.x, body.pos.z, y);
    let under = Vec3::new(body.pos.x, floor, body.pos.z);
    let mut out = Vec::new();
    for s in shapes {
        for p in body.corners(s) {
            // Height of the plane over `p`, less `p`'s.
            let off = p - under;
            let depth = -(off.x * normal.x + off.z * normal.z) / normal.y.max(0.2) - off.y;
            // A corner just clear of the ground still counts: it stops a
            // prop lying there hopping clear of it every other step.
            if depth > -GROUND_SKIN {
                out.push(Contact {
                    point: p,
                    normal,
                    depth: depth.max(0.0) * normal.y,
                });
            }
        }
    }
    out
}

/// Where `body` stands in a building's or a structure's wall.
fn wall_contact(terrain: &Terrain, body: &Body) -> Option<Contact> {
    let at = Vec2::new(body.pos.x, body.pos.z);
    let hit = settlements::contact(terrain.towns(), at, body.pos.y, WALL_RADIUS).or_else(|| {
        terrain
            .structures()
            .walls
            .contact(at, body.pos.y, WALL_RADIUS)
    })?;
    let normal = Vec3::new(hit.normal.x, 0.0, hit.normal.y);
    Some(Contact {
        point: body.pos - normal * WALL_RADIUS,
        normal,
        depth: hit.depth,
    })
}

impl Props {
    /// Steps the props on by `dt` among `cars`, each of `car_mass`: knocks
    /// over whatever a car has driven into, and moves the struck ones.
    /// Pushes the cars back by what they hit, and returns how much the first
    /// car's speed changed - the impact the player felt. Called every
    /// physics step, it does the work every [`STEP_EVERY`]th.
    pub fn step(
        &mut self,
        terrain: &Terrain,
        cars: &mut [&mut Vehicle],
        car_mass: f32,
        gravity: f32,
        dt: f32,
    ) -> f32 {
        self.tick = self.tick.wrapping_add(1);
        if !self.tick.is_multiple_of(STEP_EVERY) {
            return 0.0;
        }
        self.advance(terrain, cars, car_mass, gravity, dt * STEP_EVERY as f32)
    }

    fn advance(
        &mut self,
        terrain: &Terrain,
        cars: &mut [&mut Vehicle],
        car_mass: f32,
        gravity: f32,
        dt: f32,
    ) -> f32 {
        let mut boxes: Vec<CarBox> = cars.iter().map(|v| CarBox::of(v, car_mass)).collect();
        let mut contacts = Vec::new();
        for car in &boxes {
            let shape = [Shape::new(Vec3::ZERO, car.half)];
            for index in self.standing_near(car.centre, car.half.length()) {
                let pose = self.poses[index];
                contacts.clear();
                let def = &self.defs[index];
                pair_contacts(
                    (pose.pos, pose.rot, &def.shapes),
                    (car.centre, car.rot, &shape),
                    true,
                    &mut contacts,
                );
                if !contacts.is_empty() {
                    self.wake(index);
                }
            }
        }
        if self.bodies.is_empty() {
            return 0.0;
        }

        let mut felt: f32 = 0.0;
        for b in 0..self.bodies.len() {
            let def = &self.defs[self.bodies[b].prop];
            let body = &mut self.bodies[b];
            body.integrate(gravity, dt);

            let ground = ground_contacts(terrain, body, &def.shapes, def.reach);
            body.touching |= !ground.is_empty();
            resolve(body, &mut Fixed, &ground, GROUND);
            if !ground.is_empty() {
                // Lying on the ground, a prop loses its spin and its slide
                // fast, as grass and gravel would take them: no rocking on
                // for ever.
                body.ang_vel *= 1.0 - (GROUND_DAMPING * dt).min(1.0);
                let slide = Vec3::new(body.vel.x, 0.0, body.vel.z);
                body.vel -= slide * (GROUND_DAMPING * 0.5 * dt).min(1.0);
            }
            if let Some(wall) = wall_contact(terrain, body) {
                body.touching = true;
                resolve(body, &mut Fixed, &[wall], PROP);
            }

            for (i, car) in boxes.iter_mut().enumerate() {
                if body.pos.distance(car.centre) > def.reach + car.half.length() {
                    continue;
                }
                contacts.clear();
                pair_contacts(
                    (body.pos, body.rot, &def.shapes),
                    (car.centre, car.rot, &[Shape::new(Vec3::ZERO, car.half)]),
                    true,
                    &mut contacts,
                );
                for c in &mut contacts {
                    if c.normal.y < 0.5 {
                        c.normal = (c.normal + Vec3::Y * LIFT).normalize();
                    }
                }
                body.touching |= !contacts.is_empty();
                let change = resolve(body, car, &contacts, CAR);
                if i == 0 {
                    felt = felt.max(change);
                }
            }
        }

        self.collide_bodies(&mut contacts);
        self.knock_standing(&mut contacts);
        for body in &mut self.bodies {
            // Resting on anything - the ground, a car's roof, another prop.
            let lively = body.vel.length() > STILL_SPEED || body.ang_vel.length() > STILL_SPIN;
            if !body.touching || lively {
                body.still = 0.0;
            } else {
                body.still += dt;
            }
        }

        for (car, b) in cars.iter_mut().zip(&boxes) {
            car.vel = b.vel;
            car.pos = b.pos;
        }
        self.retire(terrain, &boxes);
        felt
    }

    /// Moving props against each other.
    fn collide_bodies(&mut self, contacts: &mut Vec<Contact>) {
        let n = self.bodies.len();
        for i in 0..n {
            for j in i + 1..n {
                let (head, tail) = self.bodies.split_at_mut(j);
                let (a, b) = (&mut head[i], &mut tail[0]);
                let (da, db) = (&self.defs[a.prop], &self.defs[b.prop]);
                if a.pos.distance(b.pos) > da.reach + db.reach {
                    continue;
                }
                contacts.clear();
                pair_contacts(
                    (a.pos, a.rot, &da.shapes),
                    (b.pos, b.rot, &db.shapes),
                    false,
                    contacts,
                );
                if !contacts.is_empty() {
                    a.touching = true;
                    b.touching = true;
                }
                resolve(a, b, contacts, PROP);
            }
        }
    }

    /// Moving props against standing ones: a fast one knocks it over, a slow
    /// one leans on it.
    fn knock_standing(&mut self, contacts: &mut Vec<Contact>) {
        let mut struck = Vec::new();
        for b in 0..self.bodies.len() {
            let (at, prop) = (self.bodies[b].pos, self.bodies[b].prop);
            for index in self.standing_near(at, self.defs[prop].reach) {
                let body = &self.bodies[b];
                let def = &self.defs[prop];
                let pose = self.poses[index];
                contacts.clear();
                pair_contacts(
                    (body.pos, body.rot, &def.shapes),
                    (pose.pos, pose.rot, &self.defs[index].shapes),
                    false,
                    contacts,
                );
                let fast = contacts.iter().any(|c| {
                    use super::body::Rigid;
                    body.velocity_at(c.point).dot(c.normal) < -KNOCK_SPEED
                });
                if fast {
                    struck.push(index);
                } else if !contacts.is_empty() {
                    self.bodies[b].touching = true;
                    resolve(&mut self.bodies[b], &mut Fixed, contacts, PROP);
                }
            }
        }
        for index in struck {
            self.wake(index);
        }
    }

    /// Puts back among the standing props every prop that has come to rest,
    /// moved too long or too far from the cars, or is one too many.
    fn retire(&mut self, terrain: &Terrain, cars: &[CarBox]) {
        // With no cars at all (a test), nothing is far from them.
        let far = |body: &Body| {
            !cars.is_empty() && cars.iter().all(|c| c.pos.distance(body.pos) > MAX_DISTANCE)
        };
        for b in (0..self.bodies.len()).rev() {
            let body = &self.bodies[b];
            if body.still > SETTLE_AFTER {
                self.settle(b);
            } else if body.age > MAX_AGE || far(body) {
                self.force_settle(terrain, b);
            }
        }
        while self.bodies.len() > MAX_BODIES {
            let oldest = (0..self.bodies.len())
                .max_by(|&a, &b| self.bodies[a].age.total_cmp(&self.bodies[b].age))
                .unwrap_or(0);
            self.force_settle(terrain, oldest);
        }
    }

    /// Settles body `b` before it has come to rest: one still in the air is
    /// first dropped onto the ground under it, as it lies, so nothing is
    /// left hanging.
    fn force_settle(&mut self, terrain: &Terrain, b: usize) {
        let body = &self.bodies[b];
        if !body.touching {
            let def = &self.defs[body.prop];
            let lowest = def
                .shapes
                .iter()
                .flat_map(|s| body.corners(s))
                .map(|p| p.y - body.pos.y)
                .fold(f32::MAX, f32::min);
            let floor = terrain.ground(body.pos.x, body.pos.z, body.pos.y);
            self.bodies[b].pos.y = floor - lowest.min(0.0);
        }
        self.settle(b);
    }
}
