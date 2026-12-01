//! [`MorphVertex`]: the second vertex stream of a retained mesh.

/// What one vertex becomes at the outer edge of the near terrain ring - the
/// second vertex stream, read by `shaders::world_vertex_retained`. All zero
/// for a vertex that never changes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MorphVertex {
    /// `w` is the kind of vertex, one of the constants below. For ground:
    /// how far up the far ring's surface is (`x`), and the far ring's baked
    /// sky openness and sun visibility there (`y`, `z`). For scenery: where
    /// the vertex sits from its prop's foot (`xyz`).
    pub offset: [f32; 4],
    /// Ground: the far ring's normal. Scenery: in `x`, how far up the far
    /// ring's surface is at the prop's foot.
    pub normal: [f32; 3],
    /// Ground: the far ring's albedo.
    pub color: [u8; 4],
}

impl MorphVertex {
    /// Ground, taking the far ring's height, colour, normal and light.
    pub const GROUND: f32 = 1.0;
    /// Ground whose colour and texture coordinate are not paint and light
    /// (the race track's): only its height follows the far ring.
    pub const HEIGHT_ONLY: f32 = 2.0;
    /// Scenery: shrinks into its foot as it nears the end of its range.
    pub const PROP: f32 = 3.0;
    /// A tree the far ring carries on with a stand-in for (or the stand-in):
    /// scenery with a range of its own, far past the rest.
    pub const TREE: f32 = 4.0;
}
