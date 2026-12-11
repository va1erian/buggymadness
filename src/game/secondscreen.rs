//! The second screen's hook into the game: builds the course map once per race and feeds it the cars.

use super::*;
use crate::second_screen::Markers;

impl Game {
    /// Keeps the second screen's course map up to date. Does nothing without a
    /// second screen, and only while a race (or the fly-over) is on, so menus
    /// leave the screen on its last view.
    pub(super) fn draw_second_screen(&mut self) {
        if !matches!(self.screen, Screen::Racing | Screen::Preview) {
            return;
        }
        let Some(size) = self.second_screen.wanted() else {
            return;
        };
        if !self.second_screen.has_map(size) {
            let terrain = &self.terrain;
            let roads = terrain.road_centrelines();
            let buildings: Vec<Vec2> = terrain
                .towns()
                .iter()
                .flat_map(|t| t.buildings.iter().map(|b| b.centre))
                .collect();
            let height = |p: Vec2| terrain.height(p.x, p.y);
            self.second_screen.build(
                size,
                &self.minimap_line,
                &self.minimap_over,
                roads,
                &buildings,
                &height,
            );
        }
        let markers = Markers {
            player: Vec2::new(self.vehicle.pos.x, self.vehicle.pos.z),
            rivals: self
                .cpu_drivers
                .iter()
                .map(|d| {
                    let rgb = [d.colour.x, d.colour.y, d.colour.z].map(|c| (c * 255.0) as u8);
                    (Vec2::new(d.vehicle.pos.x, d.vehicle.pos.z), rgb)
                })
                .collect(),
            target: self.course.target().map(|f| Vec2::new(f.pos.x, f.pos.z)),
        };
        self.second_screen.show(&markers);
    }
}
