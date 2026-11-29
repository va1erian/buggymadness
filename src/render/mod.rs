//! Models: the buggy, the course flags, gates and start lights.
//!
//! All are assembled into one mesh per frame. The flags and gates are small
//! enough that rebuilding beats keeping transformed copies around; the buggy
//! is not, and keeps templates of its rigid parts - see [`buggy`].

use macroquad::math::{Quat, Vec2, Vec3};
use macroquad::models::Mesh;

use crate::config::FLAG_PICKUP_RADIUS;
use crate::course::Course;
use crate::mesh::MeshBuilder;
use crate::terrain::Terrain;

mod buggy;
mod flags;
mod gates;

pub use buggy::{buggy, Buggy, BuggyModels};
pub use flags::{beacon_mesh, flags_mesh};
pub use gates::start_lights_mesh;
use gates::{gate_curtain, gates_mesh};

/// Height of a flagpole, in metres.
const POLE_HEIGHT: f32 = 5.0;
