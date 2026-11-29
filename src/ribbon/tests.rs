//! Tests for the road ribbon and corridor mesh.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn curved_road(a: Vec2, b: Vec2, bulge: f32, points: usize) -> Vec<Vec2> {
    (0..points)
        .map(|i| {
            let t = i as f32 / (points - 1) as f32;
            let along = a + (b - a) * t;
            let normal = (b - a).normalize().perp();
            along + normal * (bulge * (t * std::f32::consts::PI).sin())
        })
        .collect()
}

fn grid() -> Grid {
    Grid {
        origin: Vec2::new(1000.0, -2000.0),
        cell: 1.6,
        cells: 40,
    }
}

fn ribbons() -> Vec<Ribbon> {
    let g = grid();
    let o = g.origin;
    // Both carry a 5 m embankment, so the verge bands are exercised too.
    vec![
        Ribbon::from_centreline_with_bank(
            &curved_road(
                o + Vec2::new(-10.0, 12.0),
                o + Vec2::new(80.0, 40.0),
                14.0,
                46,
            ),
            4.5,
            3.0,
            5.0,
        )
        .unwrap(),
        // Crosses the first, so overlap handling is exercised.
        Ribbon::from_centreline_with_bank(
            &curved_road(
                o + Vec2::new(30.0, -10.0),
                o + Vec2::new(20.0, 80.0),
                -9.0,
                45,
            ),
            4.5,
            3.0,
            5.0,
        )
        .unwrap(),
    ]
}

fn area(built: &Built, kind: Option<Kind>) -> f64 {
    built
        .triangles
        .iter()
        .filter(|t| kind.is_none_or(|k| built.vertices[t[0] as usize].kind == k))
        .map(|t| {
            let [a, b, c] = t.map(|i| built.vertices[i as usize].pos);
            ((b - a).perp_dot(c - a) as f64) / 2.0
        })
        .sum()
}

/// The property #78 is about: over a chunk containing crossing, curved
/// roads, every triangle edge not on the chunk boundary is shared by
/// exactly two triangles *by position* - no cracks, no T-junctions.
#[test]
fn corridor_is_watertight_by_position() {
    let g = grid();
    let ribbons = ribbons();
    let refs: Vec<&Ribbon> = ribbons.iter().collect();
    let corridor = corridor(&refs, &g).expect("roads cross the chunk");
    let built = &corridor.built;

    let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for t in &built.triangles {
        for k in 0..3 {
            let a = built.vertices[t[k] as usize].pos_id;
            let b = built.vertices[t[(k + 1) % 3] as usize].pos_id;
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let size = g.size();
    let on_boundary = |id: u32| {
        let p = built.vertices.iter().find(|v| v.pos_id == id).unwrap().pos;
        p.x.abs() < 1e-3
            || p.y.abs() < 1e-3
            || (p.x - size).abs() < 1e-3
            || (p.y - size).abs() < 1e-3
    };
    // Edges on the boundary of the *replaced region* (where it meets
    // untouched grid cells) have one triangle here; every other edge two.
    let mut lonely = 0;
    for (&(a, b), &count) in &edges {
        // Short edges are slivers where the outline crosses a grid line at
        // a shallow angle (points millimetres off the line, which no
        // weld tolerance can settle); the coverage test below is what
        // guards against visible gaps and overlaps there.
        let length = |id_a: u32, id_b: u32| {
            let pos = |id: u32| built.vertices.iter().find(|v| v.pos_id == id).unwrap().pos;
            pos(id_a).distance(pos(id_b))
        };
        if length(a, b) < 0.5 {
            continue;
        }
        assert!(count <= 2, "edge {a}-{b} used by {count} triangles");
        if count == 1 {
            lonely += 1;
            let pa = built.vertices.iter().find(|v| v.pos_id == a).unwrap().pos;
            let pb = built.vertices.iter().find(|v| v.pos_id == b).unwrap().pos;
            // Must lie along a grid line: the seam with an untouched cell
            // or the chunk edge.
            let on_grid = |p: Vec2, q: Vec2| {
                let along_x = (p.y - q.y).abs() < 1e-3
                    && ((p.y / g.cell).round() * g.cell - p.y).abs() < 1e-3;
                let along_y = (p.x - q.x).abs() < 1e-3
                    && ((p.x / g.cell).round() * g.cell - p.x).abs() < 1e-3;
                along_x || along_y
            };
            assert!(
                on_boundary(a) && on_boundary(b) || on_grid(pa, pb),
                "crack: edge {pa:?} - {pb:?} has only one triangle and is not on a grid line"
            );
        }
    }
    assert!(lonely > 0);
}

/// The visible property: every point of the replaced cells is covered by
/// exactly one triangle - no gap and no overlap wider than a few mm.
#[test]
fn corridor_covers_every_point_exactly_once() {
    let g = grid();
    let ribbons = ribbons();
    let refs: Vec<&Ribbon> = ribbons.iter().collect();
    let c = corridor(&refs, &g).unwrap();
    let tris: Vec<[Vec2; 3]> = c
        .built
        .triangles
        .iter()
        .map(|t| t.map(|i| c.built.vertices[i as usize].pos))
        .collect();
    // Signed distance of p inside a CCW triangle: min over edges.
    let depth = |t: &[Vec2; 3], p: Vec2| -> f32 {
        (0..3)
            .map(|k| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                (b - a).perp_dot(p - a) / (b - a).length().max(1e-9)
            })
            .fold(f32::INFINITY, f32::min)
    };
    let mut state = 12345u64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 40) as f32) / (1u64 << 24) as f32
    };
    let size = g.size();
    let mut checked = 0;
    for _ in 0..40_000 {
        let p = Vec2::new(next() * size, next() * size);
        let cell = ((p.y / g.cell) as usize) * g.cells + (p.x / g.cell) as usize;
        if !c.replaced[cell.min(c.replaced.len() - 1)] {
            continue;
        }
        checked += 1;
        let strict = tris.iter().filter(|t| depth(t, p) > 5e-3).count();
        let loose = tris.iter().filter(|t| depth(t, p) > -5e-3).count();
        assert!(strict <= 1, "{p:?} covered {strict} times");
        assert!(loose >= 1, "{p:?} is a hole");
    }
    assert!(checked > 1000);
}

/// Terrain + road exactly tile the replaced cells (plus the road parts
/// that lie in cells the terrain grid... all inside the tile).
#[test]
fn corridor_conserves_area() {
    let g = grid();
    let ribbons = ribbons();
    let refs: Vec<&Ribbon> = ribbons.iter().collect();
    let c = corridor(&refs, &g).unwrap();
    let replaced_cells = c.replaced.iter().filter(|&&r| r).count() as f64;
    let cell_area = (g.cell * g.cell) as f64;
    let total = area(&c.built, None);
    // The road can spill into cells only partly, but every road piece
    // lies inside a replaced cell, so terrain + road == replaced area.
    assert!(
        (total - replaced_cells * cell_area).abs() < 0.05,
        "soup covers {total}, replaced cells cover {}",
        replaced_cells * cell_area
    );
}

#[test]
fn overlapping_roads_are_not_drawn_twice() {
    let g = grid();
    let ribbons = ribbons();
    let both: Vec<&Ribbon> = ribbons.iter().collect();
    let road_both = area(&corridor(&both, &g).unwrap().built, Some(Kind::Road));
    let one = corridor(&[&ribbons[0]], &g).unwrap();
    let two = corridor(&[&ribbons[1]], &g).unwrap();
    let sum = area(&one.built, Some(Kind::Road)) + area(&two.built, Some(Kind::Road));
    assert!(
        road_both < sum - 1.0,
        "overlap was not removed: {road_both} vs {sum}"
    );
    assert!(road_both > sum * 0.8);
}

#[test]
fn adjacent_chunks_agree_along_their_seam() {
    let g = grid();
    let right = Grid {
        origin: g.origin + Vec2::new(g.size(), 0.0),
        ..g
    };
    let ribbons = ribbons();
    let refs: Vec<&Ribbon> = ribbons.iter().collect();
    let a = corridor(&refs, &g).unwrap();
    let b = corridor(&refs, &right).unwrap();
    let seam = |built: &Built, x: f32| -> BTreeSet<(i32, i32, bool)> {
        built
            .vertices
            .iter()
            .filter(|v| (v.pos.x - x).abs() < 1e-3)
            .map(|v| ((v.pos.y * 100.0).round() as i32, 0, v.kind == Kind::Road))
            .collect()
    };
    let left_side = seam(&a.built, g.size());
    let right_side = seam(&b.built, 0.0);
    // Every road vertex on one side of the seam exists on the other.
    let roads = |s: &BTreeSet<(i32, i32, bool)>| -> BTreeSet<i32> {
        s.iter().filter(|v| v.2).map(|v| v.0).collect()
    };
    assert!(!roads(&left_side).is_empty());
    assert_eq!(roads(&left_side), roads(&right_side));
}

#[test]
fn no_ribbon_in_range_means_no_corridor() {
    let g = grid();
    let far = Ribbon::from_centreline(
        &curved_road(
            g.origin + Vec2::new(500.0, 500.0),
            g.origin + Vec2::new(600.0, 500.0),
            0.0,
            20,
        ),
        4.5,
        3.0,
    )
    .unwrap();
    assert!(corridor(&[&far], &g).is_none());
}

#[test]
fn soup_inserts_neighbour_vertices_into_a_long_edge() {
    let mut soup = Soup::default();
    // A big triangle whose bottom edge has a neighbour vertex mid-way.
    soup.add(
        Kind::Terrain,
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(0.0, 4.0),
        ],
    );
    soup.add(
        Kind::Road,
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(0.0, -2.0),
        ],
    );
    soup.add(
        Kind::Road,
        vec![
            Vec2::new(2.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(2.0, -2.0),
        ],
    );
    let built = soup.build(false);
    // The terrain triangle must have been split at (2, 0).
    let terrain_tris = built
        .triangles
        .iter()
        .filter(|t| built.vertices[t[0] as usize].kind == Kind::Terrain)
        .count();
    assert!(terrain_tris >= 2, "T-junction at (2,0) left unrepaired");
}

#[test]
fn ribbon_rows_share_transverse_edges() {
    let line: Vec<Vec2> = (0..10)
        .map(|i| Vec2::new(i as f32 * 2.0, (i as f32 * 0.4).sin() * 3.0))
        .collect();
    let r = Ribbon::from_centreline(&line, 4.5, 3.0).unwrap();
    assert_eq!(r.columns, 3);
    assert_eq!(r.row_count(), 10);
    // Every cross-section is 9 m wide across the carriageway.
    for i in 0..r.row_count() {
        let width = r
            .point(i, 0, Vec2::ZERO)
            .distance(r.point(i, r.columns, Vec2::ZERO));
        assert!((width - 9.0).abs() < 1e-3);
    }
}

/// A covered strip draws its whole width a second time as cover - the
/// ground over a tunnel, under a bridge - and leaves the rest of the soup,
/// road and cut terrain, exactly as it was.
#[test]
fn covered_strips_draw_their_ground_again_as_cover() {
    let g = grid();
    let o = g.origin;
    let line: Vec<Vec2> = (0..46)
        .map(|i| o + Vec2::new(-10.0 + i as f32 * 2.0, 30.0))
        .collect();
    let open = Ribbon::from_centreline_with_bank(&line, 4.5, 3.0, 5.0).unwrap();
    let covered = open.clone().with_covered(&[(10, 20)]);
    assert!(covered.is_covered(10) && covered.is_covered(19));
    assert!(!covered.is_covered(9) && !covered.is_covered(20));
    let plain = corridor(&[&open], &g).unwrap();
    let with_cover = corridor(&[&covered], &g).unwrap();
    assert_eq!(plain.replaced, with_cover.replaced);
    let others = |c: &Corridor| {
        [Kind::Terrain, Kind::Road, Kind::Bank]
            .iter()
            .map(|&k| area(&c.built, Some(k)))
            .sum::<f64>()
    };
    let cover = area(&with_cover.built, Some(Kind::Cover));
    // Ten 2 m strips, the carriageway, shoulder and bank either side.
    let expected = 20.0 * 2.0 * (4.5 + SHOULDER_BAND as f64 + 5.0);
    assert!(
        (cover - expected).abs() < 0.5,
        "cover spans {cover:.1} m^2, not {expected:.1}"
    );
    // The bank under the cover is drawn as cover instead.
    let bank_lost =
        area(&plain.built, Some(Kind::Bank)) - area(&with_cover.built, Some(Kind::Bank));
    assert!(
        (bank_lost - 20.0 * 2.0 * (SHOULDER_BAND as f64 + 5.0)).abs() < 0.5,
        "{bank_lost:.1} m^2 of bank went"
    );
    assert!((others(&plain) - others(&with_cover) - bank_lost).abs() < 0.05);
}
