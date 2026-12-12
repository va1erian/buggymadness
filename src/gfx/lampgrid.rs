//! The light grid on the GPU: its texture, and rebuilding it on another thread as the camera moves.

use std::sync::Arc;
use std::thread::JoinHandle;

use super::*;
use crate::lightgrid::{Grid, CELL, CELLS, RECENTRE};
use crate::lights::Light;

/// The texture the world shader reads every lamp's light from - see
/// [`crate::lightgrid`] - and what it was built from.
pub(super) struct LampGrid {
    pub(super) texture: Texture2D,
    /// The world `x, z` of its first cell's corner.
    pub(super) origin: Vec2,
    slots: usize,
    /// The lamps it is built from, and where they came from, to notice a
    /// new world's.
    lights: Arc<[Light]>,
    source: Option<(*const Light, usize)>,
    /// A grid being built round where the camera has got to.
    building: Option<JoinHandle<Grid>>,
}

impl LampGrid {
    /// An empty grid, lighting nothing, of `slots` a cell.
    pub(super) fn new(slots: usize) -> Self {
        let (width, height) = (Grid::width(), Grid::height(slots));
        let texture =
            Texture2D::from_rgba8(width as u16, height as u16, &vec![0; width * height * 4]);
        texture.set_filter(FilterMode::Nearest);
        Self {
            texture,
            origin: Vec2::splat(-1.0e9),
            slots,
            lights: Arc::from(Vec::new()),
            source: None,
            building: None,
        }
    }

    /// The middle of what the grid covers.
    fn centre(&self) -> Vec2 {
        self.origin + Vec2::splat(CELLS as f32 * CELL * 0.5)
    }

    fn upload(&mut self, grid: Grid) {
        let (width, height) = (Grid::width(), Grid::height(self.slots));
        self.texture
            .update_from_bytes(width as u32, height as u32, &grid.texels);
        self.origin = grid.origin;
    }
}

impl Renderer {
    /// Drops the lamps the grid was built from, so the next
    /// [`Self::place_lamps`] builds it afresh for a new world's.
    pub fn forget_lamps(&mut self) {
        self.lamp_grid.source = None;
    }

    /// Keeps the light grid round `eye`. The first time, and for a new
    /// world's `lights`, it is built at once; after that, once the eye has
    /// strayed [`RECENTRE`] from its centre, a new one is built round it on
    /// another thread and taken up when it is done - a few frames, through
    /// which the old one still covers all that is lit.
    pub fn place_lamps(&mut self, lights: &[Light], eye: Vec3) {
        let grid = &mut self.lamp_grid;
        let at = Vec2::new(eye.x, eye.z);
        let source = Some((lights.as_ptr(), lights.len()));
        if grid.source != source {
            grid.lights = Arc::from(lights);
            grid.source = source;
            // Whatever was being built was the last world's.
            grid.building = None;
            let built = Grid::build(lights, at, grid.slots);
            grid.upload(built);
            return;
        }
        if grid.building.as_ref().is_some_and(|b| b.is_finished()) {
            if let Some(Ok(built)) = grid.building.take().map(JoinHandle::join) {
                grid.upload(built);
            }
        }
        if grid.building.is_none() && grid.centre().distance(at) >= RECENTRE {
            let (lights, slots) = (grid.lights.clone(), grid.slots);
            grid.building = Some(std::thread::spawn(move || Grid::build(&lights, at, slots)));
        }
    }
}
