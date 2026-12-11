//! A dedicated road ribbon mesh, decoupled from the terrain grid
//! (anxietism/buggymadness#74, broken down in #78).
//!
//! # What this builds
//!
//! Each road edge's smoothed centreline becomes a [`Ribbon`]: a strip of rows
//! (one left/right point pair every couple of metres along the road, so the
//! outline is a true curve rather than the terrain grid's staircase) split
//! into a few columns across. Per chunk, [`corridor`] then assembles:
//!
//! - the ribbon's own cells, clipped to the chunk rectangle, and
//! - every terrain-grid cell the ribbon touches, with the terrain triangles
//!   cut exactly at the ribbon's outline and the covered part dropped.
//!
//! Both are emitted as one polygon soup, then welded, T-junction-repaired and
//! triangulated by [`Soup::build`] - see that for the crack-freedom argument.
//!
//! # Coordinates
//!
//! Everything here runs in *chunk-local* 2D coordinates (world `x`/`z` minus
//! the chunk origin, so at most a tile's width): `f32` has several bits more
//! precision there than at world magnitudes, which is what lets shared edges
//! agree to well under a millimetre. Heights are not this module's business -
//! it produces positions only, and the mesher samples `Terrain::height` at
//! each one, so physics and rendering keep reading the same surface (#78 gap
//! 6).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use macroquad::math::Vec2;

use crate::clip::{self, Convex, Polygon};

mod corridor;
mod rows;
mod soup;

pub use corridor::{corridor, Corridor};

/// Distance below which two points are the same vertex, and within which a
/// vertex counts as lying on an edge. A few millimetres: far above the `f32`
/// rounding of chunk-local coordinates (~1e-5), far below anything visible.
const WELD_TOLERANCE: f32 = 1e-3;
/// How far off a grid line a clipped point may be and still be moved onto
/// it: only float noise. A real outline corner a few millimetres off a line
/// stays where it is (the T-junction repair puts it into the neighbouring
/// cell's edge); snapping it would slide it sideways off the outline, by up
/// to the snap distance over the sine of the crossing angle, and open a
/// sliver crack between it and the outline's true crossing of the line.
const SNAP_TOLERANCE: f32 = 2e-4;
/// Spatial-hash bucket for welding; must be at least [`WELD_TOLERANCE`].
const WELD_BUCKET: f32 = 2e-2;
/// Spatial-hash bucket for finding vertices near an edge.
const EDGE_BUCKET: f32 = 2.0;
/// Triangles under this doubled area (m^2) are welding slivers - dropped.
const MIN_TRIANGLE_DOUBLE_AREA: f32 = 1e-6;
/// Doubled area, in square metres, below which a welded polygon counts as a
/// sliver whose points take no part in T-junction repair - far above the
/// float noise two chunks' independent clips differ by, far below anything
/// that could leave a visible gap.
const MIN_LIVE_DOUBLE_AREA: f64 = 1e-5;

/// Debug switch (`--no-ribbon`): when off, the chunk mesher falls back to
/// drawing roads as ordinary corridor-subdivided terrain, for A/B comparison.
static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The flat shoulder past the road's own edge - the stamp's own
/// `road_geometry::SHOULDER`, so the band boundary always sits exactly where
/// the stamp's full-weight plateau ends.
const SHOULDER_BAND: f32 = crate::world::road_geometry::SHOULDER;

/// Where the embankment's lateral band boundaries fall, as fractions of the
/// span from the shoulder's edge to the outer extent: closer together near
/// the road, where the ground turns sharply from flat to slope, and where a
/// cut or fill face is steepest.
const BANK_FRACTIONS: [f32; 4] = [0.2, 0.45, 0.75, 1.0];

/// Never tessellate a verge narrower than this (metres beyond the shoulder),
/// however tight the bend caps it.
const MIN_BANK: f32 = 1.0;
/// Fraction of the local turn radius a verge may reach across on the inside
/// of a bend, before the cross-sections would cross over each other.
const BANK_TURN_FRACTION: f32 = 0.6;

#[derive(Clone, Copy, Debug)]
struct Row {
    centre: Vec2,
    normal: Vec2,
    /// Lateral distance to the outer edge of the embankment.
    extent: f32,
}

/// One road edge as a strip of cross-sections. Each row is a centre, the
/// unit normal it runs along, and how far out it reaches; across it the
/// ribbon has the carriageway (`columns` cells, `half_width` either side) and
/// then, on each side, a shoulder band and the embankment bands out to the
/// row's extent - all built from the same rows, so the whole verge is
/// tessellated as evenly as the road, however steep the face.
#[derive(Clone, Debug)]
pub struct Ribbon {
    rows: Vec<Row>,
    half_width: f32,
    columns: usize,
    min: Vec2,
    max: Vec2,
    /// The race circuit: its carriageway is drawn as a race track
    /// ([`Kind::Track`]), with markings that need [`Ribbon::locate`].
    race: bool,
    /// Arc length at each row's centre, along the chain of centres.
    along: Vec<f32>,
    /// Per strip (row `i` to row `i + 1`), whether a structure covers it - a
    /// tunnel's hill over the road, or the ground under a bridge's deck. Its
    /// verges and a second copy of its carriageway are then drawn as
    /// [`Kind::Cover`], at the natural ground's height, and the terrain under
    /// it is cut away as usual.
    covered: Vec<bool>,
    /// Per strip, whether it is a jump's gap: covered, and with no
    /// carriageway drawn over it at all - the ground under it is all there
    /// is.
    gaps: Vec<bool>,
    /// Per strip, whether it is the lower stretch where the lap passes
    /// under itself: its carriageway is drawn as [`Kind::Lower`], at the
    /// height of the ground under the deck, and its verges give way to the
    /// upper stretch's.
    lower: Vec<bool>,
    /// Per strip, whether it is the upper stretch round such a crossing,
    /// whose verges the lower stretch's give way to.
    over: Vec<bool>,
}

/// Where a point sits on a race ribbon: see [`Ribbon::locate`].
#[derive(Clone, Copy, Debug)]
pub struct TrackPoint {
    /// Arc length along the ribbon, in metres from its first row.
    pub s: f32,
    /// Signed distance from the centreline, positive towards the side the
    /// row normals point.
    pub lateral: f32,
    /// Signed curvature (1 / radius, per metre), positive when the road
    /// turns towards the side the normals point.
    pub curvature: f32,
}

/// The chunk's terrain grid, in the terms [`corridor`] needs.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    /// World `(x, z)` of the chunk's `(0, 0)` corner.
    pub origin: Vec2,
    /// Metres per grid cell.
    pub cell: f32,
    /// Cells per chunk side.
    pub cells: usize,
}

impl Grid {
    fn size(&self) -> f32 {
        self.cell * self.cells as f32
    }

    /// Chunk-local bounds of one cell, computed as `index * cell` - the
    /// mesher's own expression, so corners weld to its grid vertices.
    fn cell_bounds(&self, column: i64, row: i64) -> (Vec2, Vec2) {
        (
            Vec2::new(column as f32 * self.cell, row as f32 * self.cell),
            Vec2::new(
                (column + 1) as f32 * self.cell,
                (row + 1) as f32 * self.cell,
            ),
        )
    }

    /// If `p` (already snapped) lies on a grid line strictly between two
    /// corners, calls `visit` with both cells sharing that edge. A grid
    /// corner is a vertex every neighbour already has, so it needs nothing.
    fn neighbours_across_edges(&self, p: Vec2, visit: &mut dyn FnMut(usize, usize)) {
        let (fx, fy) = (p.x / self.cell, p.y / self.cell);
        let (line_x, line_y) = (fx.round(), fy.round());
        let on_x = (fx - line_x).abs() < 1e-4;
        let on_y = (fy - line_y).abs() < 1e-4;
        let cells = self.cells as i64;
        let mut visit_cell = |c: i64, r: i64| {
            if (0..cells).contains(&c) && (0..cells).contains(&r) {
                visit(c as usize, r as usize);
            }
        };
        if on_x && !on_y {
            let (k, r) = (line_x as i64, fy.floor() as i64);
            visit_cell(k - 1, r);
            visit_cell(k, r);
        }
        if on_y && !on_x {
            let (k, c) = (line_y as i64, fx.floor() as i64);
            visit_cell(c, k - 1);
            visit_cell(c, k);
        }
    }
}

/// Which mesh a polygon belongs to: they share outline *positions* but not
/// vertices, since road and terrain are shaded differently at the same spot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Terrain,
    Road,
    /// The race circuit's carriageway: a road, drawn as a race track. The
    /// flag says which half of the loop it is in (rows from halfway round
    /// on), so the arc length a vertex carries never has to jump from the
    /// lap's length back to zero inside one triangle.
    Track(bool),
    /// The race circuit's carriageway where it passes under itself: drawn
    /// as a track, at the height of the ground under the deck rather than
    /// the deck's (see [`Ribbon`]'s `lower`).
    Lower(bool),
    /// The shoulder and embankment: shaded like terrain, tessellated like the
    /// road (see [`Ribbon`]).
    Bank,
    /// The ground over a covered strip (see [`Ribbon`]'s `covered`): shaded
    /// like terrain and drawn at the height the ground had before any road
    /// was stamped into it - a tunnel's hill, the valley floor under a
    /// bridge - right across the road and its verges.
    Cover,
    /// A neighbouring chunk's cell, cut the way that chunk will cut it. Its
    /// points join the weld and the edge index - so this chunk's boundary
    /// cells learn which vertices the neighbour puts on the shared edge -
    /// but it is never triangulated or emitted.
    Ghost,
}

/// Polygons (convex, any winding) awaiting welding and triangulation.
#[derive(Default)]
pub struct Soup {
    polygons: Vec<(Kind, Polygon)>,
}

/// One output vertex: where it is, which mesh it belongs to, and the id of
/// its position (equal for the road and terrain copies of one outline point).
#[derive(Clone, Copy, Debug)]
pub struct BuiltVertex {
    pub pos: Vec2,
    pub kind: Kind,
    #[cfg_attr(not(test), allow(dead_code))]
    pub pos_id: u32,
}

/// A welded, T-junction-free triangle list. Triangles are counter-clockwise
/// (positive doubled area) in the `Vec2` plane.
#[derive(Default)]
pub struct Built {
    pub vertices: Vec<BuiltVertex>,
    pub triangles: Vec<[u32; 3]>,
}

#[cfg(test)]
mod tests;
