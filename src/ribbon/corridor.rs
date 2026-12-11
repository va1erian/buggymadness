//! Per-chunk corridor assembly: ribbon cells plus the terrain cells they cut.

use super::*;

/// A chunk's corridor geometry: the soup to emit, and which grid cells it
/// replaces (row-major, `cells * cells`).
pub struct Corridor {
    pub built: Built,
    pub replaced: Vec<bool>,
}

/// One ribbon row as a clip region, with its bounding box.
struct RowRegion {
    convex: Convex,
    min: Vec2,
    max: Vec2,
}

impl RowRegion {
    fn overlaps(&self, min: Vec2, max: Vec2) -> bool {
        self.min.x <= max.x && self.max.x >= min.x && self.min.y <= max.y && self.max.y >= min.y
    }
}

fn bounds_of(poly: &[Vec2]) -> (Vec2, Vec2) {
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for &p in poly {
        min = min.min(p);
        max = max.max(p);
    }
    (min, max)
}

/// Builds the corridor geometry for one chunk from every ribbon that might
/// reach it, or `None` if none does. See the module docs.
pub fn corridor(ribbons: &[&Ribbon], grid: &Grid) -> Option<Corridor> {
    let size = grid.size();
    let tile_min = Vec2::ZERO;
    let tile_max = Vec2::splat(size);
    // Rows further than this outside the tile cannot affect it.
    let reach = 2.0 * grid.cell;

    // Per ribbon, per row that matters: the carriageway's own region and the
    // full width's (embankment included), each with its bounding box.
    struct Rows {
        row: usize,
        road: RowRegion,
        full: RowRegion,
    }
    let mut per_ribbon: Vec<Vec<Rows>> = Vec::new();
    for ribbon in ribbons {
        let mut rows = Vec::new();
        for i in 0..ribbon.row_count().saturating_sub(1) {
            let road_quad = [
                ribbon.point(i, 0, grid.origin),
                ribbon.point(i + 1, 0, grid.origin),
                ribbon.point(i + 1, ribbon.columns, grid.origin),
                ribbon.point(i, ribbon.columns, grid.origin),
            ];
            let (a, b) = (
                ribbon.outer(i, grid.origin),
                ribbon.outer(i + 1, grid.origin),
            );
            let full_quad = [a[0], b[0], b[1], a[1]];
            let (min, max) = bounds_of(&full_quad);
            if min.x > size + reach || max.x < -reach || min.y > size + reach || max.y < -reach {
                continue;
            }
            // Edges: 0 left outline, 1 front, 2 right outline, 3 back.
            // Transverse planes first - see `Convex::with_plane_order`.
            let region = |quad: &[Vec2; 4]| {
                let (min, max) = bounds_of(quad);
                RowRegion {
                    convex: Convex::from_polygon(quad).with_plane_order(&[1, 3, 0, 2]),
                    min,
                    max,
                }
            };
            rows.push(Rows {
                row: i,
                road: region(&road_quad),
                full: region(&full_quad),
            });
        }
        per_ribbon.push(rows);
    }
    if per_ribbon.iter().all(Vec::is_empty) {
        return None;
    }
    // The terrain grid is cut, and the touched cells decided, by the full
    // width: road and embankment together.
    let all_regions: Vec<&RowRegion> = per_ribbon.iter().flatten().map(|r| &r.full).collect();
    let road_regions: Vec<&RowRegion> = per_ribbon.iter().flatten().map(|r| &r.road).collect();
    // Where the lap passes over itself: the lower stretch's carriageway,
    // which the deck's cover gives way to, and the upper stretch's full
    // width, which the lower stretch's verges give way to.
    let mut lower_road: Vec<&RowRegion> = Vec::new();
    let mut over_full: Vec<&RowRegion> = Vec::new();
    for (ribbon, rows) in ribbons.iter().zip(&per_ribbon) {
        for r in rows {
            if ribbon.is_lower(r.row) {
                lower_road.push(&r.road);
            }
            if ribbon.is_over(r.row) {
                over_full.push(&r.full);
            }
        }
    }

    let mut soup = Soup::default();
    let mut replaced = vec![false; grid.cells * grid.cells];
    let cells = grid.cells as i64;
    let margin = Vec2::splat(WELD_TOLERANCE * 5.0);

    // Does the ribbon really enter this cell (signed indices: the ring of
    // cells just outside the tile is asked about too)? A cell is decided
    // from its own geometry and the regions alone, never from which chunk
    // asks - so two chunks looking at the same cell agree.
    let touched = |column: i64, row: i64| -> bool {
        let (cmin, cmax) = grid.cell_bounds(column, row);
        let cell_rect = expand_rect(
            &[
                cmin,
                Vec2::new(cmax.x, cmin.y),
                cmax,
                Vec2::new(cmin.x, cmax.y),
            ],
            margin,
        );
        all_regions
            .iter()
            .filter(|r| r.overlaps(cmin - margin, cmax + margin))
            .any(|r| !r.convex.split_if_met(&cell_rect).0.is_empty())
    };

    // A touched cell's two triangles, cut at the outline and the covered
    // part dropped; an untouched one's, whole. Pieces snap onto grid lines
    // and report every seam vertex they put on an edge shared with a
    // neighbour (`on_edge`).
    let pieces_of = |column: i64, row: i64, cut: bool, on_edge: &mut dyn FnMut(usize, usize)| {
        let (cmin, cmax) = grid.cell_bounds(column, row);
        let near: Vec<Convex> = if cut {
            all_regions
                .iter()
                .filter(|r| r.overlaps(cmin - margin, cmax + margin))
                .map(|r| r.convex.clone())
                .collect()
        } else {
            Vec::new()
        };
        // The whole cell, not the two triangles the ordinary grid splits it
        // into: the diagonal is internal to the cell (no neighbour shares
        // it), and an outline running nearly parallel to it made its
        // crossing ill-conditioned - the two triangles then disagreed on it
        // by millimetres and opened a sliver crack between them.
        let (tl, tr) = (cmin, Vec2::new(cmax.x, cmin.y));
        let (bl, br) = (Vec2::new(cmin.x, cmax.y), cmax);
        let mut out: Vec<Polygon> = Vec::new();
        for cell in [[tl, bl, br, tr]] {
            let pieces = if near.is_empty() {
                vec![cell.to_vec()]
            } else {
                clip::partition(&cell, &near).outside
            };
            for mut piece in pieces {
                for p in &mut piece {
                    *p = snap_to_grid_lines(*p, grid.cell);
                    grid.neighbours_across_edges(*p, &mut *on_edge);
                }
                out.push(piece);
            }
        }
        out
    };

    // Worklist: cutting a cell can put a vertex on the edge it shares with a
    // neighbour the ribbon never enters (an outline corner within
    // millimetres of the grid line, or a seam line of a cut plane running
    // on across the cell), and that neighbour must then be rebuilt too or
    // its straight edge would leave a T-junction against this one - with a
    // height error on steep ground far larger than the millimetres that
    // caused it. Rebuilt-only cells are not cut, just repaired.
    let mut pending: Vec<(usize, usize)> = Vec::new();
    let mut is_touched = vec![false; grid.cells * grid.cells];
    for row in 0..cells {
        for column in 0..cells {
            if touched(column, row) {
                is_touched[(row * cells + column) as usize] = true;
                pending.push((column as usize, row as usize));
            }
        }
    }
    // The ring of cells just outside the tile belongs to the neighbouring
    // chunks, which cut them the same way (see `touched`). Cut here too, only
    // to learn which vertices they put on the shared seam - adopted through
    // the same worklist and the weld - so the two chunks agree on the seam
    // to the vertex and the ground cannot open up between them.
    for row in -1..=cells {
        for column in -1..=cells {
            let interior = (0..cells).contains(&column) && (0..cells).contains(&row);
            if interior || !touched(column, row) {
                continue;
            }
            let mut visit = |c: usize, r: usize| pending.push((c, r));
            for piece in pieces_of(column, row, true, &mut visit) {
                soup.add(Kind::Ghost, piece);
            }
        }
    }
    while let Some((column, row)) = pending.pop() {
        if replaced[row * grid.cells + column] {
            continue;
        }
        replaced[row * grid.cells + column] = true;
        let cut = is_touched[row * grid.cells + column];
        let mut visit = |c: usize, r: usize| pending.push((c, r));
        for piece in pieces_of(column as i64, row as i64, cut, &mut visit) {
            soup.add(Kind::Terrain, piece);
        }
    }

    // Road: each ribbon's cells, minus earlier ribbons' roads, clipped to the
    // tile. Then the shoulder and embankment bands: minus *every* road (a
    // road always wins over any embankment) and earlier ribbons' full width.
    let mut earlier_road: Vec<&RowRegion> = Vec::new();
    let mut earlier_full: Vec<&RowRegion> = Vec::new();
    let subtract = |cell: &[Vec2; 4], blockers: &[&RowRegion]| -> Vec<Polygon> {
        let (cmin, cmax) = bounds_of(cell);
        let convexes: Vec<Convex> = blockers
            .iter()
            .filter(|r| r.overlaps(cmin, cmax))
            .map(|r| r.convex.clone())
            .collect();
        if convexes.is_empty() {
            vec![cell.to_vec()]
        } else {
            clip::partition(cell, &convexes).outside
        }
    };
    for (ribbon, rows) in ribbons.iter().zip(&per_ribbon) {
        for r in rows {
            let row = r.row;
            let covered = ribbon.is_covered(row);
            for column in 0..ribbon.columns {
                let cell = [
                    ribbon.point(row, column, grid.origin),
                    ribbon.point(row + 1, column, grid.origin),
                    ribbon.point(row + 1, column + 1, grid.origin),
                    ribbon.point(row, column + 1, grid.origin),
                ];
                let half = row >= ribbon.row_count() / 2;
                let kind = match (ribbon.race, ribbon.is_lower(row)) {
                    (true, true) => Kind::Lower(half),
                    (true, false) => Kind::Track(half),
                    _ => Kind::Road,
                };
                if !ribbon.is_gap(row) {
                    for piece in subtract(&cell, &earlier_road) {
                        soup.add(kind, clip::clip_to_rect(&piece, tile_min, tile_max));
                    }
                }
                // The ground over (or under) the carriageway, too - but
                // for a road passing under it.
                if covered {
                    for piece in subtract(&cell, &lower_road) {
                        soup.add(Kind::Cover, clip::clip_to_rect(&piece, tile_min, tile_max));
                    }
                }
            }

            let (near, far) = (ribbon.bank_offsets(row), ribbon.bank_offsets(row + 1));
            for side in [1.0f32, -1.0] {
                for band in 0..near.len() - 1 {
                    let cell = [
                        ribbon.across(row, side * near[band], grid.origin),
                        ribbon.across(row + 1, side * far[band], grid.origin),
                        ribbon.across(row + 1, side * far[band + 1], grid.origin),
                        ribbon.across(row, side * near[band + 1], grid.origin),
                    ];
                    if covered {
                        // Nothing else reaches a structure - no other road
                        // comes near enough to the circuit - but for the
                        // lap's own lower stretch under a deck.
                        for piece in subtract(&cell, &lower_road) {
                            soup.add(Kind::Cover, clip::clip_to_rect(&piece, tile_min, tile_max));
                        }
                        continue;
                    }
                    let under = if ribbon.is_lower(row) {
                        over_full.as_slice()
                    } else {
                        &[]
                    };
                    let blockers: Vec<&RowRegion> = road_regions
                        .iter()
                        .chain(&earlier_full)
                        .chain(under)
                        .copied()
                        .collect();
                    for piece in subtract(&cell, &blockers) {
                        soup.add(Kind::Bank, clip::clip_to_rect(&piece, tile_min, tile_max));
                    }
                }
            }
        }
        earlier_road.extend(rows.iter().map(|r| &r.road));
        earlier_full.extend(rows.iter().map(|r| &r.full));
    }

    Some(Corridor {
        built: soup.build(true),
        replaced,
    })
}

/// Moves a coordinate lying within [`WELD_TOLERANCE`] of a grid line exactly
/// onto it (as `index * cell`, the mesher's own expression for a grid
/// coordinate). Where the ribbon outline crosses a grid line at a shallow
/// angle the crossing lands a few millimetres to one side of it, which
/// leaves slivers against the neighbouring cell's straight grid edge;
/// putting such points on the line makes both cells agree on it.
fn snap_to_grid_lines(p: Vec2, cell: f32) -> Vec2 {
    let snap = |v: f32| {
        let line = (v / cell).round() * cell;
        if (v - line).abs() <= SNAP_TOLERANCE {
            line
        } else {
            v
        }
    };
    Vec2::new(snap(p.x), snap(p.y))
}

/// `rect` grown by `margin` on every side (axis-aligned rectangle input).
fn expand_rect(rect: &[Vec2; 4], margin: Vec2) -> [Vec2; 4] {
    let (min, max) = bounds_of(rect);
    let (min, max) = (min - margin, max + margin);
    [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)]
}
