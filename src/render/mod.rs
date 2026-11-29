//! Models: the buggy, the checkpoint gates and the start lights.
//!
//! All are assembled into one mesh per frame. The gates are small enough
//! that rebuilding beats keeping transformed copies around; the buggy is
//! not, and keeps templates of its rigid parts - see [`buggy`].

use macroquad::math::{Quat, Vec2, Vec3};
use macroquad::models::Mesh;

use crate::course::Course;
use crate::mesh::MeshBuilder;
use crate::terrain::Terrain;

mod buggy;
mod gates;

pub use buggy::{buggy, car_title, Buggy, BuggyModels};
pub use gates::{gate_curtain, gates_mesh, start_lights_mesh};
