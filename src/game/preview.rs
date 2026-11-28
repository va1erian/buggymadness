//! The fly-over shown before a race, so a seed can be looked at before it is driven.

use macroquad::prelude::*;

use crate::course::Course;
use crate::terrain::Terrain;

/// How high over the ground the camera flies, in metres.
const ALTITUDE: f32 = 38.0;
/// How far ahead along the course the camera looks, in metres.
const LOOK_AHEAD: f32 = 110.0;
/// Fly-over speed bounds, in m/s: as fast as needed to show the whole course
/// in about [`SHOW_SECONDS`], but never so slow it drags or so fast the
/// chunks streaming in round the camera fall behind.
const MIN_SPEED: f32 = 45.0;
const MAX_SPEED: f32 = 120.0;
const SHOW_SECONDS: f32 = 40.0;

/// A camera flying the course from the start line round to the finish, then
/// round again - the road for a road race, flag to flag for a rally.
pub(crate) struct Preview {
    /// The course's line on the ground, in order.
    path: Vec<Vec2>,
    /// Arc length at each point of `path`; the last entry is the whole loop,
    /// back to the first point.
    distance: Vec<f32>,
    /// How far along the path the camera is, in metres.
    s: f32,
    speed: f32,
    eye: Vec3,
    target: Vec3,
}

impl Preview {
    pub(crate) fn new(course: &Course, terrain: &Terrain) -> Self {
        let path = course_line(course);
        let mut distance = Vec::with_capacity(path.len() + 1);
        let mut total = 0.0;
        distance.push(0.0);
        for i in 0..path.len() {
            total += path[i].distance(path[(i + 1) % path.len()]);
            distance.push(total);
        }
        let mut preview = Self {
            path,
            distance,
            s: 0.0,
            speed: (total / SHOW_SECONDS).clamp(MIN_SPEED, MAX_SPEED),
            eye: Vec3::ZERO,
            target: Vec3::ZERO,
        };
        (preview.eye, preview.target) = preview.wanted(terrain);
        preview
    }

    /// The course's line, for the preview's map.
    pub(crate) fn line(&self) -> &[Vec2] {
        &self.path
    }

    /// The whole loop's length, in metres.
    pub(crate) fn length(&self) -> f32 {
        *self.distance.last().unwrap_or(&0.0)
    }

    /// Where the camera is over the map.
    pub(crate) fn position(&self) -> Vec2 {
        Vec2::new(self.eye.x, self.eye.z)
    }

    pub(crate) fn update(&mut self, terrain: &Terrain, dt: f32) {
        let length = self.length();
        if length > 0.0 {
            self.s = (self.s + self.speed * dt) % length;
        }
        let (eye, target) = self.wanted(terrain);
        // Rising fast and settling slowly keeps the camera out of hillsides
        // without it bobbing over every bump.
        let rate = if eye.y > self.eye.y { 6.0 } else { 1.5 };
        let y = damp(self.eye.y, eye.y, rate, dt);
        self.eye = Vec3::new(eye.x, y, eye.z);
        self.target = self.target.lerp(target, 1.0 - (-3.0 * dt).exp());
    }

    pub(crate) fn camera3d(&self, far_clip: f32) -> Camera3D {
        Camera3D {
            position: self.eye,
            target: self.target,
            up: Vec3::Y,
            fovy: 1.0,
            z_near: 0.5,
            z_far: far_clip,
            ..Default::default()
        }
    }

    /// Where the camera wants to be, and what it wants to look at, at `s`.
    fn wanted(&self, terrain: &Terrain) -> (Vec3, Vec3) {
        let here = self.at(self.s);
        let ahead = self.at(self.s + LOOK_AHEAD);
        // Clear the ground under the camera and a little way ahead of it, so a
        // crest coming up is climbed before the camera reaches it.
        let ground = [0.0, 0.25, 0.5]
            .iter()
            .map(|&t| {
                let p = here.lerp(ahead, t);
                terrain.height(p.x, p.y)
            })
            .fold(f32::MIN, f32::max);
        let eye = Vec3::new(here.x, ground + ALTITUDE, here.y);
        let target = Vec3::new(ahead.x, terrain.height(ahead.x, ahead.y) + 2.0, ahead.y);
        (eye, target)
    }

    /// The point `s` metres round the loop.
    fn at(&self, s: f32) -> Vec2 {
        let length = self.length();
        if self.path.len() < 2 || length <= 0.0 {
            return self.path.first().copied().unwrap_or(Vec2::ZERO);
        }
        let s = s.rem_euclid(length);
        let i = self.distance.partition_point(|&d| d <= s).saturating_sub(1);
        let i = i.min(self.path.len() - 1);
        let span = (self.distance[i + 1] - self.distance[i]).max(1e-3);
        let t = (s - self.distance[i]) / span;
        self.path[i].lerp(self.path[(i + 1) % self.path.len()], t)
    }
}

/// The course's line on the ground: its route from the start line for a road
/// race, or the start then every flag in order for a rally.
pub(crate) fn course_line(course: &Course) -> Vec<Vec2> {
    match &course.route {
        Some(route) => (0..)
            .map(|i| i as f32 * 12.0)
            .take_while(|&s| s <= route.length())
            .map(|s| route.at((course.start_s + s) % route.length()).0)
            .collect(),
        None => std::iter::once(course.start)
            .chain(course.flags.iter().map(|flag| flag.pos))
            .map(|p| Vec2::new(p.x, p.z))
            .collect(),
    }
}

fn damp(current: f32, target: f32, rate: f32, dt: f32) -> f32 {
    current + (target - current) * (1.0 - (-rate * dt).exp())
}
