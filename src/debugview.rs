//! Orthographic top-down field inspector.
//!
//! `WorldField` is where every future generation pass keeps its work, and none
//! of that work is visible from the driver's seat: erosion carves height that
//! looks like just more hills, biome weights change nothing on screen until
//! there is a biome-driven palette to read them, and a road mask paints
//! nothing until there is a road to paint. Debugging any of that by driving
//! around and squinting does not work - what is needed is a map.
//!
//! This is that map: press `F4` for a straight-down orthographic view of the
//! whole generated arena, coloured by whichever [`FieldLayer`] is selected,
//! and cycle layers with `Tab` while it is open. It draws directly with
//! macroquad's default (unlit, vertex-coloured) material rather than going
//! through [`crate::gfx::Renderer`]'s lighting and post chain - there is
//! nothing to light here, just raw field data - which keeps this view a
//! self-contained detour from the normal draw path rather than another mode
//! threaded through the bloom and shadow passes.
//!
//! Scoped deliberately to the layers that exist today. Road mask and
//! occupancy (issues #32 and later) are not invented here - adding one later
//! is a new [`FieldLayer`] variant, one arm in [`FieldLayer::label`], and one
//! arm in [`sample_color`]; nothing else in this module has to change.

use macroquad::camera::{Camera3D, Projection};
use macroquad::color::Color;
use macroquad::math::Vec3;
use macroquad::models::{Mesh, Vertex};

use crate::world::WorldField;

/// Samples per edge of the debug mesh.
///
/// Comfortably under macroquad's geometry batch limit (see
/// `MAX_BATCH_VERTICES` / `MAX_BATCH_INDICES` in `main.rs`), and far coarser
/// than the underlying grids need to be: this view is read from directly
/// overhead at map scale, not felt through a suspension, so there is nothing
/// to gain from resolving every native cell.
const VIEW_RESOLUTION: usize = 128;

/// Which layer of the [`WorldField`] the debug view is currently colouring
/// the ground by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldLayer {
    HeightResidual,
    Flow,
    Surface,
    Biome,
}

impl FieldLayer {
    /// Every layer that exists today, in the order `Tab` cycles through them.
    pub const ALL: [FieldLayer; 4] = [
        FieldLayer::HeightResidual,
        FieldLayer::Flow,
        FieldLayer::Surface,
        FieldLayer::Biome,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FieldLayer::HeightResidual => "HEIGHT RESIDUAL",
            FieldLayer::Flow => "FLOW ACCUMULATION",
            FieldLayer::Surface => "SURFACE CLASS",
            FieldLayer::Biome => "BIOME WEIGHTS",
        }
    }

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|&layer| layer == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }
}

/// Whether the field inspector is open, and which layer it is showing.
pub struct FieldView {
    pub active: bool,
    pub layer: FieldLayer,
}

impl FieldView {
    pub fn new() -> Self {
        Self {
            active: false,
            layer: FieldLayer::HeightResidual,
        }
    }

    pub fn toggle(&mut self) {
        self.active = !self.active;
    }

    pub fn cycle_layer(&mut self) {
        self.layer = self.layer.next();
    }
}

impl Default for FieldView {
    fn default() -> Self {
        Self::new()
    }
}

/// An orthographic camera looking straight down over the whole generated
/// arena.
///
/// Framed on the world origin - where every `WorldField` grid is centred -
/// rather than the player, so driving around never scrolls the map out from
/// under the view; this is a map of the seed, not a radar around the buggy.
/// `up` points along `-Z` rather than the usual `+Y` because looking straight
/// down leaves the camera's forward axis parallel to world up, which a
/// look-at basis cannot resolve against `+Y` itself - `-Z` keeps north at the
/// top of the screen instead.
pub fn top_down_camera(half_extent: f32) -> Camera3D {
    Camera3D {
        position: Vec3::new(0.0, half_extent.max(1.0) * 4.0, 0.0),
        target: Vec3::ZERO,
        up: Vec3::new(0.0, 0.0, -1.0),
        // `fovy` is reused as the orthographic view width - see the doc
        // comment on `macroquad::camera::Camera3D::fovy`.
        fovy: half_extent.max(1.0) * 2.0,
        projection: Projection::Orthographics,
        z_near: 1.0,
        z_far: half_extent.max(1.0) * 8.0,
        ..Default::default()
    }
}

/// Builds a flat, vertex-coloured quad mesh spanning the field's extent,
/// coloured by `layer`.
///
/// A plain grid rather than reusing the terrain chunk meshes: the layers this
/// view inspects are the raw generation data, not the shaded ground the
/// player drives on, and a flat quad is the simplest thing that can carry one
/// colour per cell with macroquad's existing (textureless, per-vertex colour)
/// rendering path.
pub fn build_mesh(field: &WorldField, layer: FieldLayer) -> Mesh {
    let half_extent = layer_half_extent(field, layer);
    let stride = VIEW_RESOLUTION + 1;
    let step = half_extent * 2.0 / VIEW_RESOLUTION as f32;

    let mut vertices = Vec::with_capacity(stride * stride);
    for row in 0..stride {
        for column in 0..stride {
            let x = -half_extent + column as f32 * step;
            let z = -half_extent + row as f32 * step;
            let color = sample_color(field, layer, x, z);
            let mut vertex = Vertex::new(x, 0.0, z, 0.0, 0.0, color);
            vertex.normal = Vec3::Y.extend(0.0);
            vertices.push(vertex);
        }
    }

    let mut indices = Vec::with_capacity(VIEW_RESOLUTION * VIEW_RESOLUTION * 6);
    for row in 0..VIEW_RESOLUTION {
        for column in 0..VIEW_RESOLUTION {
            let top_left = (row * stride + column) as u16;
            let top_right = top_left + 1;
            let bottom_left = top_left + stride as u16;
            let bottom_right = bottom_left + 1;
            indices.extend_from_slice(&[top_left, bottom_left, top_right]);
            indices.extend_from_slice(&[top_right, bottom_left, bottom_right]);
        }
    }

    Mesh {
        vertices,
        indices,
        texture: None,
    }
}

/// The extent to frame the mesh at for `layer`. The coarse grids and the
/// biome grid are built at different resolutions and spacings but the same
/// total extent (see `world::mod`'s module doc), so in practice these all
/// agree - this stays per-layer anyway so a future layer at a different
/// extent (the sparse overlay, say) is not silently mis-framed.
///
/// Public so the caller can frame [`top_down_camera`] on exactly the same
/// extent [`build_mesh`] draws to, rather than the two drifting apart.
pub fn layer_half_extent(field: &WorldField, layer: FieldLayer) -> f32 {
    match layer {
        FieldLayer::HeightResidual => field.height_residual().half_extent(),
        FieldLayer::Flow => field.flow().half_extent(),
        FieldLayer::Surface => field.surface().half_extent(),
        FieldLayer::Biome => field.biome().half_extent(),
    }
}

/// The colour for `layer` at world position `(x, z)`.
fn sample_color(field: &WorldField, layer: FieldLayer, x: f32, z: f32) -> Color {
    match layer {
        FieldLayer::HeightResidual => {
            let metres = field.height_residual().sample_nearest(x, z).unwrap_or(0) as f32 * 0.01;
            // +-10 m comfortably covers anything erosion or a road cut is
            // likely to move the ground by; revisit if a later pass turns out
            // to need a wider range to stay legible.
            diverging_color(metres, 10.0)
        }
        FieldLayer::Flow => {
            let raw = field.flow().sample_nearest(x, z).unwrap_or(0);
            let t = raw as f32 / u16::MAX as f32;
            // Dark, dry ground brightening to a saturated blue as drainage
            // area increases - nothing to see until hydrology (a later issue)
            // writes non-zero values here.
            Color::new(0.05 + t * 0.05, 0.10 + t * 0.35, 0.15 + t * 0.85, 1.0)
        }
        FieldLayer::Surface => {
            let class = field.surface().sample_nearest(x, z).unwrap_or(0);
            SURFACE_PALETTE[class as usize % SURFACE_PALETTE.len()]
        }
        FieldLayer::Biome => {
            let weights = field.biome().sample_nearest(x, z).unwrap_or([0; 4]);
            biome_color(weights)
        }
    }
}

/// A blue-to-neutral-to-red ramp for a signed quantity, `scale` being the
/// magnitude that reaches full saturation in either direction.
fn diverging_color(value: f32, scale: f32) -> Color {
    let t = (value / scale).clamp(-1.0, 1.0);
    if t >= 0.0 {
        Color::new(0.5 + t * 0.5, 0.5 - t * 0.42, 0.5 - t * 0.5, 1.0)
    } else {
        let t = -t;
        Color::new(0.5 - t * 0.5, 0.5 - t * 0.42, 0.5 + t * 0.5, 1.0)
    }
}

/// A small fixed palette for [`FieldLayer::Surface`]. Class `0` (the default
/// terrain surface - see `WorldField::surface`) is the plain grey-green
/// "nothing has painted this yet" colour; road surfacing (a later issue) is
/// the first thing expected to write the others. Indexed with wraparound
/// rather than sized to `u8::MAX` so this stays a small, readable legend
/// instead of a 256-entry palette nobody can distinguish by eye; a later pass
/// that needs more than a handful of *visually distinct* surface classes
/// should extend this array rather than lean on the wraparound.
const SURFACE_PALETTE: [Color; 6] = [
    Color::new(0.35, 0.42, 0.30, 1.0), // 0: default terrain
    Color::new(0.55, 0.53, 0.50, 1.0), // gravel
    Color::new(0.20, 0.20, 0.22, 1.0), // tarmac
    Color::new(0.70, 0.63, 0.45, 1.0), // sand / dirt
    Color::new(0.80, 0.20, 0.20, 1.0), // reserved / marker
    Color::new(0.75, 0.65, 0.85, 1.0), // reserved / marker
];

/// Fixed archetype colours for [`FieldLayer::Biome`]'s four weight channels.
/// The actual archetypes (grass, forest, scrub, rock, ...) are a later issue's
/// decision - these are placeholders distinct enough to read a weight blend
/// by eye until then.
const BIOME_COLORS: [Color; 4] = [
    Color::new(0.30, 0.55, 0.25, 1.0),
    Color::new(0.15, 0.35, 0.15, 1.0),
    Color::new(0.65, 0.55, 0.30, 1.0),
    Color::new(0.55, 0.50, 0.50, 1.0),
];

/// Blends [`BIOME_COLORS`] by the cell's normalised weights. Weights are
/// `u8`, so they never carry a fraction - they only ever fully agree once a
/// biome pass actually normalises them, which has not happened yet, so an
/// all-zero cell (today, everywhere) reads as a distinct dark grey rather
/// than a division by zero or a misleading colour from the palette.
fn biome_color(weights: [u8; 4]) -> Color {
    let total: u32 = weights.iter().map(|&w| w as u32).sum();
    if total == 0 {
        return Color::new(0.12, 0.12, 0.12, 1.0);
    }
    let mut rgb = Vec3::ZERO;
    for (index, &weight) in weights.iter().enumerate() {
        let t = weight as f32 / total as f32;
        let c = BIOME_COLORS[index];
        rgb += Vec3::new(c.r, c.g, c.b) * t;
    }
    Color::new(rgb.x, rgb.y, rgb.z, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_cycles_through_every_variant_and_back() {
        let mut layer = FieldLayer::HeightResidual;
        for _ in 0..FieldLayer::ALL.len() {
            layer = layer.next();
        }
        assert_eq!(
            layer,
            FieldLayer::HeightResidual,
            "cycling did not loop back"
        );
    }

    #[test]
    fn field_view_toggles_and_cycles() {
        let mut view = FieldView::new();
        assert!(!view.active);
        view.toggle();
        assert!(view.active);

        let first = view.layer;
        view.cycle_layer();
        assert_ne!(view.layer, first);
    }

    #[test]
    fn every_layer_builds_a_mesh_of_the_expected_size() {
        let field = WorldField::empty(1);
        for layer in FieldLayer::ALL {
            let mesh = build_mesh(&field, layer);
            let stride = VIEW_RESOLUTION + 1;
            assert_eq!(mesh.vertices.len(), stride * stride);
            assert_eq!(mesh.indices.len(), VIEW_RESOLUTION * VIEW_RESOLUTION * 6);
        }
    }

    #[test]
    fn an_empty_field_s_biome_layer_reads_as_the_unset_colour() {
        let field = WorldField::empty(1);
        let color = sample_color(&field, FieldLayer::Biome, 0.0, 0.0);
        assert_eq!(color, Color::new(0.12, 0.12, 0.12, 1.0));
    }

    #[test]
    fn a_positive_and_negative_residual_diverge_in_opposite_directions() {
        let mut field = WorldField::empty(1);
        let resolution = field.height_residual().resolution();
        for iz in 0..resolution {
            for ix in 0..resolution {
                field.height_residual_mut().set_at(ix, iz, 500); // +5 m
            }
        }
        let high = sample_color(&field, FieldLayer::HeightResidual, 0.0, 0.0);

        let mut field = WorldField::empty(1);
        for iz in 0..resolution {
            for ix in 0..resolution {
                field.height_residual_mut().set_at(ix, iz, -500); // -5 m
            }
        }
        let low = sample_color(&field, FieldLayer::HeightResidual, 0.0, 0.0);

        assert!(high.r > low.r, "a positive residual should read redder");
        assert!(low.b > high.b, "a negative residual should read bluer");
    }
}
