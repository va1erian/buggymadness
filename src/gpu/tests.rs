//! Tests for which meshes the solid pipeline may draw.

use super::*;
use macroquad::models::Vertex;

/// One triangle whose corners have these `normal.w` flags and colour alphas.
fn triangle(corners: [(f32, u8); 3]) -> Mesh {
    let vertices = corners
        .iter()
        .map(|&(flag, alpha)| Vertex {
            position: Vec3::ZERO,
            uv: Vec2::ZERO,
            color: [255, 255, 255, alpha],
            normal: Vec4::new(0.0, 1.0, 0.0, flag),
        })
        .collect();
    Mesh {
        vertices,
        indices: vec![0, 1, 2],
        texture: None,
    }
}

#[test]
fn lit_surfaces_are_solid_whatever_their_material_code() {
    assert!(solid(&triangle([(0.0, 40), (0.0, 255), (-1.0, 0)])));
}

#[test]
fn emissive_surfaces_are_solid_only_at_full_alpha() {
    assert!(solid(&triangle([(1.0, 255), (1.0, 255), (1.0, 255)])));
    assert!(!solid(&triangle([(1.0, 255), (1.0, 120), (1.0, 255)])));
}

#[test]
fn an_emissive_corner_beside_a_material_code_is_not_solid() {
    assert!(!solid(&triangle([(1.0, 255), (0.0, 40), (0.0, 255)])));
}

#[test]
fn the_solid_world_shader_never_discards() {
    assert!(crate::shaders::world_fragment().contains("discard"));
    let solid = crate::shaders::world_fragment_solid();
    assert!(!solid.contains("discard"));
    assert!(solid.contains("void main()"));
}

#[test]
fn the_beam_arrays_hold_every_slot() {
    let len = |name| {
        WORLD_UNIFORMS
            .iter()
            .find(|(n, _)| block::split_array(n).0 == name)
            .map(|(n, _)| block::split_array(n).1)
    };
    assert_eq!(len("beam_pos"), Some(crate::lights::BEAM_SLOTS));
    assert_eq!(len("beam_colour"), Some(crate::lights::BEAM_SLOTS));
    assert_eq!(len("beam_aim"), Some(crate::lights::BEAM_SLOTS));
}
