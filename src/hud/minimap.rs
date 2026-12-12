//! The race minimap panel.

use super::*;

/// The minimap: the circuit scaled into a `size` square panel at `(x, y)`,
/// north up, with a dot for every car - the player's larger and ringed - and
/// the gate being hunted.
pub fn draw_minimap(map: &Minimap, x: f32, y: f32, size: f32) {
    if map.line.len() < 2 {
        return;
    }
    draw_panel(x, y, size, size);
    let (mut lo, mut hi) = (map.line[0], map.line[0]);
    for p in map.line {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let pad = 14.0;
    let span = (hi - lo).max_element().max(1.0);
    let scale = (size - pad * 2.0) / span;
    let offset = Vec2::new(
        x + pad + ((size - pad * 2.0) - (hi.x - lo.x) * scale) * 0.5,
        y + pad + ((size - pad * 2.0) - (hi.y - lo.y) * scale) * 0.5,
    );
    let to_screen = |p: Vec2| offset + (p - lo) * scale;
    let track = Color::new(0.85, 0.87, 0.92, 0.85);
    for pair in map.line.windows(2) {
        let (a, b) = (to_screen(pair[0]), to_screen(pair[1]));
        draw_line(a.x, a.y, b.x, b.y, 3.0, track);
    }
    let (a, b) = (
        to_screen(map.line[map.line.len() - 1]),
        to_screen(map.line[0]),
    );
    draw_line(a.x, a.y, b.x, b.y, 3.0, track);
    // The deck over the road beneath: an edge either side, then the road.
    for stretch in map.over {
        for (width, colour) in [(6.0, Color::new(0.05, 0.05, 0.08, 1.0)), (3.0, track)] {
            for pair in stretch.windows(2) {
                let (a, b) = (to_screen(pair[0]), to_screen(pair[1]));
                draw_line(a.x, a.y, b.x, b.y, width, colour);
            }
        }
    }
    if let Some(target) = map.target {
        let t = to_screen(target);
        draw_circle(t.x, t.y, 5.0, ACCENT);
    }
    for &(p, colour) in &map.rivals {
        let q = to_screen(p);
        draw_circle(q.x, q.y, 4.0, colour);
    }
    let me = to_screen(map.player);
    draw_circle(me.x, me.y, 6.5, Color::new(0.05, 0.05, 0.08, 1.0));
    draw_circle(me.x, me.y, 5.0, WHITE);
}
