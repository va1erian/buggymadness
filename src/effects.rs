//! Dust and spray thrown up by the wheels.
//!
//! A fixed-capacity ring of particles, drawn as camera-facing quads in one
//! batched mesh. The pool never grows, so a long session cannot slowly turn into
//! a memory leak, and the oldest particle is simply overwritten when it is full.

use macroquad::color::Color;
use macroquad::math::{Vec3, Vec4};
use macroquad::models::{Mesh, Vertex};

use crate::noise::Rng;
use crate::vehicle::Vehicle;

const CAPACITY: usize = 320;

#[derive(Clone, Copy)]
struct Particle {
    pos: Vec3,
    vel: Vec3,
    /// Seconds left before the particle disappears.
    life: f32,
    max_life: f32,
    size: f32,
    tint: Vec3,
}

impl Particle {
    const DEAD: Self = Self {
        pos: Vec3::ZERO,
        vel: Vec3::ZERO,
        life: 0.0,
        max_life: 1.0,
        size: 0.0,
        tint: Vec3::ONE,
    };
}

pub struct Dust {
    particles: [Particle; CAPACITY],
    next: usize,
    rng: Rng,
    /// Fractional particles owed from the last frame, so the spawn rate does not
    /// depend on the frame rate.
    pending: f32,
}

impl Dust {
    pub fn new() -> Self {
        Self {
            particles: [Particle::DEAD; CAPACITY],
            next: 0,
            rng: Rng::from_clock(),
            pending: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.particles = [Particle::DEAD; CAPACITY];
        self.pending = 0.0;
    }

    /// Spawns dust behind sliding or spinning wheels.
    ///
    /// Kept separate from [`Dust::age`] because the two run on different
    /// schedules: puffs must keep fading whatever screen is up, but they may
    /// only be emitted while the vehicle is actually being simulated - spawning
    /// from a frozen vehicle would pour dust off wheels that are not turning.
    pub fn spawn(&mut self, vehicle: &Vehicle, dt: f32) {
        for wheel in &vehicle.wheels {
            if !wheel.grounded {
                continue;
            }
            // Rate follows how hard the tyre is working: a gentle roll makes
            // almost nothing, a full slide makes a cloud.
            let intensity = wheel.slip * (vehicle.speed() / 12.0).clamp(0.0, 1.5);
            if intensity < 0.05 {
                continue;
            }

            self.pending += intensity * 60.0 * dt;
            while self.pending >= 1.0 {
                self.pending -= 1.0;
                let jitter = Vec3::new(
                    self.rng.range(-0.3, 0.3),
                    self.rng.range(0.0, 0.2),
                    self.rng.range(-0.3, 0.3),
                );
                // Thrown backwards off the contact patch, with a little lift.
                let kick = -vehicle.vel * self.rng.range(0.08, 0.22)
                    + Vec3::Y * self.rng.range(1.0, 3.0)
                    + jitter * 4.0;
                let life = self.rng.range(0.5, 1.3);

                self.particles[self.next] = Particle {
                    pos: wheel.contact_point + jitter,
                    vel: kick,
                    life,
                    max_life: life,
                    size: self.rng.range(0.35, 0.9),
                    tint: if wheel.in_water {
                        Vec3::new(0.88, 0.94, 0.99)
                    } else {
                        Vec3::new(0.86, 0.78, 0.62)
                    },
                };
                self.next = (self.next + 1) % CAPACITY;
            }
        }
    }

    /// Ages every live particle. Runs every frame, on every screen.
    pub fn age(&mut self, dt: f32) {
        for particle in &mut self.particles {
            if particle.life <= 0.0 {
                continue;
            }
            particle.life -= dt;
            particle.pos += particle.vel * dt;
            // Air resistance plus a touch of gravity: dust hangs, it does not
            // arc like a thrown rock.
            particle.vel *= (-2.4 * dt).exp();
            particle.vel.y -= 3.0 * dt;
        }
    }

    /// Builds the batched billboard mesh, or `None` when nothing is alive.
    ///
    /// Each puff is a fan: one opaque vertex at the centre ringed by fully
    /// transparent ones, which gives a soft round falloff without needing a
    /// texture. Drawn as flat quads they read as hard-edged cards, which is
    /// exactly what dust must not look like.
    ///
    /// Dust is drawn unlit, so `brightness` (`0..1`, `SkyPalette::unlit`)
    /// stands in for the light it is seen by: night dust is not a glow.
    pub fn mesh(&self, camera_right: Vec3, camera_up: Vec3, brightness: f32) -> Option<Mesh> {
        const RIM: usize = 8;

        let mut vertices = Vec::new();
        let mut indices: Vec<u16> = Vec::new();

        for particle in self.particles.iter().filter(|p| p.life > 0.0) {
            let age = 1.0 - (particle.life / particle.max_life).clamp(0.0, 1.0);
            // Puffs grow as they disperse and fade out over their whole life.
            let size = particle.size * (0.6 + age * 1.4);
            let alpha = (1.0 - age) * 0.55;
            let tint = particle.tint * brightness;

            let centre = vertices.len() as u16;
            vertices.push(billboard_vertex(particle.pos, tint, alpha));
            for step in 0..RIM {
                let angle = step as f32 / RIM as f32 * std::f32::consts::TAU;
                let offset = camera_right * (angle.cos() * size) + camera_up * (angle.sin() * size);
                vertices.push(billboard_vertex(particle.pos + offset, tint, 0.0));
            }
            for step in 0..RIM {
                let a = centre + 1 + step as u16;
                let b = centre + 1 + ((step + 1) % RIM) as u16;
                indices.extend_from_slice(&[centre, a, b]);
            }
        }

        if vertices.is_empty() {
            None
        } else {
            Some(Mesh {
                vertices,
                indices,
                texture: None,
            })
        }
    }
}

/// One vertex of a dust puff, flagged emissive: a billboard has no meaningful
/// surface normal, and dust reads best as a flat, softly lit puff anyway.
fn billboard_vertex(position: Vec3, tint: Vec3, alpha: f32) -> Vertex {
    let colour = Color::new(tint.x, tint.y, tint.z, alpha);
    let mut vertex = Vertex::new(position.x, position.y, position.z, 1.0, 1.0, colour);
    vertex.normal = Vec4::new(0.0, 1.0, 0.0, 1.0);
    vertex
}
