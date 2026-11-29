//! Procedural meshes for the sky dome and the water surface.

use super::*;

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// Builds the sky dome and the unit direction of each of its vertices.
///
/// The dome has no depth interaction, so its radius is arbitrary; the shader
/// only ever uses the direction from the camera to the fragment.
pub(super) fn build_sky_dome() -> (Mesh, Vec<Vec3>) {
    const RINGS: usize = 16;
    const SEGMENTS: usize = 32;

    let mut vertices = Vec::with_capacity((RINGS + 1) * (SEGMENTS + 1));
    let mut directions = Vec::with_capacity(vertices.capacity());
    for ring in 0..=RINGS {
        // Sweep from a little below the horizon to the zenith; the lower half is
        // never visible past the terrain.
        let phi = (ring as f32 / RINGS as f32) * 0.62 * std::f32::consts::PI - 0.15;
        for segment in 0..=SEGMENTS {
            let theta = segment as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            let direction = Vec3::new(phi.cos() * theta.sin(), phi.sin(), phi.cos() * theta.cos());
            directions.push(direction);
            vertices.push(Vertex::new(0.0, 0.0, 0.0, 0.0, 0.0, WHITE));
        }
    }

    let stride = SEGMENTS + 1;
    let mut indices = Vec::with_capacity(RINGS * SEGMENTS * 6);
    for ring in 0..RINGS {
        for segment in 0..SEGMENTS {
            let a = (ring * stride + segment) as u16;
            let b = a + 1;
            let c = a + stride as u16;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    (
        Mesh {
            vertices,
            indices,
            texture: None,
        },
        directions,
    )
}

/// Builds the water surface: a grid that follows the camera, snapped to whole
/// cells so its vertices do not swim as you drive.
///
/// Each vertex carries the ground height beneath it in the unused `normal.w`
/// slot, which the shader uses to fade the water out over shallows and to pick
/// the depth tint. That height is interpolated off a coarser lattice rather than
/// being one `Terrain::height` call per vertex, which would be sixteen thousand
/// noise evaluations per rebuild.
///
/// The plane itself sits at `WATER_LEVEL + WATER_BIAS`, not exactly
/// `WATER_LEVEL`: the shader never discards on dry land (see
/// `water_fragment`'s `alpha`/`foam` - a wet shoreline edge fades rather than
/// cuts), so the water plane draws, alpha-blended, over every shoreline it
/// crosses. A flat plane and the rising terrain surface are then nearly
/// coplanar right along that crossing, and depth precision is worst exactly
/// where a shore is seen from far off and at a shallow angle - both true of
/// this game's own long sightlines. A few centimetres of upward bias settles
/// that fight in the water's favour every time, invisible on the water
/// itself (its own waves move it far more than this) and imperceptible as a
/// "float" at the shoreline.
pub(super) fn water_grid(
    terrain: &Terrain,
    origin: (i32, i32),
    cell: f32,
    seabed_cache: &mut std::collections::HashMap<(i32, i32), f32>,
) -> Mesh {
    // `Mesh::indices` is `Vec<u16>`: past this, indices silently wrap and the
    // mesh scrambles rather than failing loudly.
    const _: () = assert!((WATER_CELLS + 1) * (WATER_CELLS + 1) <= u16::MAX as usize + 1);

    let origin_x = origin.0 as f32 * cell - WATER_EXTENT * 0.5;
    let origin_z = origin.1 as f32 * cell - WATER_EXTENT * 0.5;
    let stride = WATER_CELLS + 1;

    // The seabed lattice, one sample every SEABED_STRIDE cells.
    let span = SEABED_STRIDE as f32 * cell;
    // Anchored to its own span-aligned grid rather than to `origin_x`:
    // `origin_x` only snaps to whole *cells*, so its offset from a
    // span-aligned point flips by half a lattice cell every time `origin.0`'s
    // parity flips - which is on almost every rebuild, since the water grid
    // re-centres on the camera every `cell` of travel. Sampling relative to
    // that drifting anchor re-tiled the whole seabed field, and the foam
    // facets it drives, on nearly every rebuild - seen as the shoreline and
    // the shallow patches over submerged hills crawling as the camera moved.
    // Anchoring to a fixed grid instead means two overlapping rebuilds always
    // agree on the seabed height at the same world point.
    let lattice_origin_x = (origin_x / span).floor() * span;
    let lattice_origin_z = (origin_z / span).floor() * span;
    // +2 rather than +1: one lattice cell of margin absorbs the offset above,
    // and the far edge still needs a cell to interpolate into.
    let lattice = WATER_CELLS / SEABED_STRIDE + 2;
    let mut seabed = Vec::with_capacity(lattice * lattice);
    let (base_x, base_z) = (
        (lattice_origin_x / span).round() as i32,
        (lattice_origin_z / span).round() as i32,
    );
    for row in 0..lattice {
        for column in 0..lattice {
            let key = (base_x + column as i32, base_z + row as i32);
            let height = *seabed_cache
                .entry(key)
                .or_insert_with(|| terrain.height(key.0 as f32 * span, key.1 as f32 * span));
            seabed.push(height);
        }
    }

    // Bilinear across the lattice. What took the facets out of the shallows was
    // the finer mesh and the move to interpolating over lattice *squares*: the
    // old grid ran the seabed straight into the vertices and interpolated it
    // linearly across triangles, so the shoreline colours creased along every
    // diagonal as well as every edge. An easing curve on the weights would be
    // smoother still, but not at this stride - the only interior sample sits at
    // t = 0.5, where every symmetric curve agrees with the linear one.
    let sample = |x: f32, z: f32| -> f32 {
        let fx = (x - lattice_origin_x) / span;
        let fz = (z - lattice_origin_z) / span;
        let cx = (fx.floor() as usize).min(lattice - 2);
        let cz = (fz.floor() as usize).min(lattice - 2);
        let (wx, wz) = (fx - cx as f32, fz - cz as f32);

        let top = seabed[cz * lattice + cx] * (1.0 - wx) + seabed[cz * lattice + cx + 1] * wx;
        let bottom =
            seabed[(cz + 1) * lattice + cx] * (1.0 - wx) + seabed[(cz + 1) * lattice + cx + 1] * wx;
        top * (1.0 - wz) + bottom * wz
    };

    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            let x = origin_x + column as f32 * cell;
            let z = origin_z + row as f32 * cell;
            let mut vertex = Vertex::new(x, WATER_LEVEL + WATER_BIAS, z, 0.0, 0.0, WHITE);
            vertex.normal = Vec4::new(0.0, 1.0, 0.0, sample(x, z));
            vertices.push(vertex);
        }
    }

    let mut indices = Vec::with_capacity(WATER_CELLS * WATER_CELLS * 6);
    for row in 0..WATER_CELLS {
        for column in 0..WATER_CELLS {
            let a = (row * stride + column) as u16;
            let b = a + 1;
            let c = a + stride as u16;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    Mesh {
        vertices,
        indices,
        texture: None,
    }
}

/// Builds the far water sheet: a flat grid of `cells` x `cells` cells of
/// `cell` metres round the camera's cell `origin`, carrying the seabed under
/// each vertex in `normal.w` the way [`water_grid`] does. The near grid is
/// cut out of it in the shader, so it is drawn only past that grid's edge,
/// out to where the fog closes in.
///
/// Its vertices sit on whole cells of a world-aligned lattice, so the seabed
/// under each one is one cached `Terrain::height` call: moving a cell only
/// samples the new row along the leading edge.
pub(super) fn far_water_sheet(
    terrain: &Terrain,
    origin: (i32, i32),
    cell: f32,
    cells: usize,
    seabed_cache: &mut std::collections::HashMap<(i32, i32), f32>,
) -> Mesh {
    let stride = cells + 1;
    let first = (origin.0 - cells as i32 / 2, origin.1 - cells as i32 / 2);
    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            let key = (first.0 + column as i32, first.1 + row as i32);
            let (x, z) = (key.0 as f32 * cell, key.1 as f32 * cell);
            let seabed = *seabed_cache
                .entry(key)
                .or_insert_with(|| terrain.height(x, z));
            let mut vertex = Vertex::new(x, WATER_LEVEL + WATER_BIAS, z, 0.0, 0.0, WHITE);
            vertex.normal = Vec4::new(0.0, 1.0, 0.0, seabed);
            vertices.push(vertex);
        }
    }
    let mut indices = Vec::with_capacity(cells * cells * 6);
    for row in 0..cells {
        for column in 0..cells {
            let a = (row * stride + column) as u16;
            let b = a + 1;
            let c = a + stride as u16;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    Mesh {
        vertices,
        indices,
        texture: None,
    }
}
