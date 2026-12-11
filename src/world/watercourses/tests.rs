//! Tests for the watercourses: their courses, surfaces and carving.

use super::*;

/// One world's rivers, built the way `Terrain::new` builds them.
fn rivers(seed: u64) -> (WorldField, Watercourses) {
    let mut field = WorldField::empty(seed);
    let traces = crate::world::erosion::generate(&mut field, seed);
    crate::world::biomes::generate(&mut field, seed);
    let rivers = build(&mut field, seed, &traces);
    (field, rivers)
}

/// Every river has water in it from source to end, never runs uphill, never
/// sits under the lake plane and stays within its widths.
#[test]
fn rivers_never_climb() {
    let (_, rivers) = rivers(3);
    assert!(
        rivers.rivers.len() >= 5,
        "only {} rivers",
        rivers.rivers.len()
    );
    assert!(
        rivers.total_length() > 1500.0,
        "{} m",
        rivers.total_length()
    );
    for river in &rivers.rivers {
        for pair in river.points.windows(2) {
            assert!(pair[1].surface <= pair[0].surface + 1e-4, "{pair:?}");
            assert!(pair[1].travel > pair[0].travel);
        }
        for p in &river.points {
            assert!(p.surface >= crate::config::WATER_LEVEL);
            assert!((2.5..=16.0).contains(&p.half_width), "{p:?}");
            assert!(p.speed > 0.0);
        }
    }
}

/// The water lies in a carved bed: under its surface mid-stream, with banks
/// standing over it just past its edge.
#[test]
fn the_water_sits_between_its_banks() {
    let seed = 1000;
    let (field, rivers) = rivers(seed);
    let params = AnalyticParams::derive(seed, field.scale());
    let ground = |p: Vec2| pregen_height(&field, &params, seed, p.x, p.y);
    let (mut checked, mut wet, mut banked) = (0, 0, 0);
    for river in &rivers.rivers {
        for pair in river.points.windows(2) {
            let p = pair[0];
            // Where it runs into a lake or another river, that one decides.
            if p.surface < crate::config::WATER_LEVEL + 0.5
                || rivers
                    .rivers
                    .iter()
                    .filter(|r| r.points.iter().any(|q| q.pos.distance(p.pos) < 20.0))
                    .count()
                    > 1
            {
                continue;
            }
            let flow = (pair[1].pos - p.pos).normalize();
            let left = Vec2::new(-flow.y, flow.x);
            checked += 1;
            wet += usize::from(ground(p.pos) < p.surface);
            let bank = p.half_width + 1.5;
            banked += usize::from(
                ground(p.pos + left * bank) > p.surface && ground(p.pos - left * bank) > p.surface,
            );
        }
    }
    assert!(checked > 100);
    // The bed is carved on a 4 m grid and read back through a smooth
    // sampler, so a brook's edges are approximate - but only just.
    assert!(
        wet * 100 >= checked * 97,
        "{wet}/{checked} points dry mid-stream"
    );
    assert!(
        banked * 100 >= checked * 90,
        "{banked}/{checked} points without banks"
    );
}

/// The same seed traces and carves the same rivers.
#[test]
fn watercourses_are_deterministic() {
    let (a_field, a) = rivers(77);
    let (b_field, b) = rivers(77);
    assert_eq!(a_field.content_hash(), b_field.content_hash());
    assert_eq!(a.rivers.len(), b.rivers.len());
    for (x, y) in a.rivers.iter().zip(&b.rivers) {
        assert_eq!(x.points.len(), y.points.len());
        for (p, q) in x.points.iter().zip(&y.points) {
            assert_eq!(p.pos, q.pos);
            assert_eq!(p.surface.to_bits(), q.surface.to_bits());
        }
    }
}

/// A point on a river finds it, with the water's height and a current
/// running down it; a point well clear of every river finds none.
#[test]
fn a_river_is_found_where_it_runs() {
    let (_, rivers) = rivers(3);
    let river = rivers
        .rivers
        .iter()
        .max_by(|a, b| a.length().total_cmp(&b.length()))
        .unwrap();
    let mid = river.points[river.points.len() / 2];
    let hit = rivers
        .at(mid.pos, 0.0)
        .expect("a river under its own centreline");
    assert!((hit.surface - mid.surface).abs() < 0.5);
    assert!(hit.current().length() > 0.3);
    assert!(rivers.at(Vec2::new(1.0e5, 1.0e5), MAX_MARGIN).is_none());
}
