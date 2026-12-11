//! Tests for the caves: that every cave set piece is bored, and that its
//! floor, walls and ceiling hold where the physics and the hill need them.

use super::*;
use crate::terrain::{Terrain, HILL_REACH};
use crate::world::circuit::features::Kind as FeatureKind;
use crate::world::structures::{Structure, HALF_WIDTH};

/// Seeds with a cave on them: a chamber with a pool lit by crystals, and a
/// chain of chambers with pillars lit by lamps.
const SEEDS: [u64; 2] = [10, 16];

fn caves(terrain: &Terrain) -> Vec<&Structure> {
    terrain
        .structures()
        .tunnels()
        .filter(|t| t.cave.as_ref().is_some_and(|c| !c.chambers.is_empty()))
        .collect()
}

/// A cave set piece always gets its tunnel, with chambers in it.
#[test]
fn every_cave_is_bored_with_chambers() {
    let mut styles = Vec::new();
    for seed in SEEDS {
        let terrain = Terrain::new(seed);
        let sites = terrain
            .circuit_features()
            .iter()
            .filter(|f| f.kind == FeatureKind::Cave)
            .count();
        assert_eq!(sites, 1, "seed {seed} has no cave set piece");
        let caves = caves(&terrain);
        assert_eq!(caves.len(), 1, "seed {seed}: the cave is not bored");
        let bore = caves[0].cave.as_ref().unwrap();
        styles.push(bore.style);
        for c in &bore.chambers {
            assert!(
                c.top() >= 11.0 && c.top() <= 31.0,
                "a {:.0} m chamber",
                c.top()
            );
            assert!(c.radii.y >= 10.0 && c.radii.y <= 31.0);
        }
    }
    assert!(styles.contains(&Style::Pool) && styles.contains(&Style::Chain));
}

/// Nowhere does a cavern's ceiling come within [`HILL_REACH`] of the hill's
/// surface over it: what stands that near the hill's surface stands on the
/// hill, never in the cave.
#[test]
fn a_caverns_ceiling_stays_under_the_hill() {
    for seed in SEEDS {
        let terrain = Terrain::new(seed);
        for tunnel in caves(&terrain) {
            let bore = tunnel.cave.as_ref().unwrap();
            let mut s = STUB;
            let mut highest = f32::NEG_INFINITY;
            while s < bore.length() - STUB {
                let mut l = -bore.lateral;
                while l <= bore.lateral {
                    // The open space's top over this column.
                    let mut y = bore.height;
                    while y > 0.0 && bore.density(s, l, y) > 0.0 {
                        y -= 0.25;
                    }
                    if y > 0.0 {
                        let top = bore.frames.world(s, l, y);
                        let hill = terrain.natural_height(top.x, top.z);
                        assert!(
                            top.y < hill - HILL_REACH,
                            "seed {seed}: the cave's ceiling at {top} is {:.2} m under the hill",
                            hill - top.y
                        );
                        highest = highest.max(y);
                    }
                    l += 2.0;
                }
                s += 3.0;
            }
            assert!(highest > 11.0, "seed {seed}: no chamber stands tall");
        }
    }
}

/// The road's own channel is never walled off: every wall a cave's slice
/// raises stands clear of the carriageway.
#[test]
fn a_caves_walls_keep_off_the_road() {
    for seed in SEEDS {
        let terrain = Terrain::new(seed);
        for tunnel in caves(&terrain) {
            let bore = tunnel.cave.as_ref().unwrap();
            assert!(bore.walls.len() > 50, "seed {seed}: a cave with no walls");
            for wall in &bore.walls {
                for p in [wall.a, wall.b, (wall.a + wall.b) * 0.5] {
                    let at = tunnel.locate(p).expect("a wall off its tunnel");
                    assert!(
                        at.lateral.abs() > HALF_WIDTH + 0.2,
                        "seed {seed}: a wall {:.2} m across the road",
                        at.lateral
                    );
                }
            }
        }
    }
}

/// Off the road in a chamber, a car drives on the cave's floor, stamped
/// into the overlay; up on the hill over it, it stays on the hill.
#[test]
fn a_chambers_floor_is_driven_on_under_the_hill() {
    let terrain = Terrain::new(SEEDS[0]);
    let tunnel = caves(&terrain)[0];
    let bore = tunnel.cave.as_ref().unwrap();
    let c = bore.chambers[0];
    let side = if c.l >= 0.0 { 1.0 } else { -1.0 };
    let l = side * (HALF_WIDTH + 4.0);
    let s = c.s - c.radii.x * 0.5;
    let p = bore.frames.world(s, l, bore.floor(s, l));
    let floor = terrain.ground(p.x, p.z, p.y + 1.0);
    assert!(
        (floor - p.y).abs() < 0.1,
        "the floor is at {floor}, not {}",
        p.y
    );
    let hill = terrain.natural_height(p.x, p.z);
    assert!(hill > p.y + 15.0);
    let on_top = terrain.ground(p.x, p.z, hill + 0.5);
    assert!(
        (on_top - hill).abs() < 0.01,
        "a car on the hill falls into the cave"
    );
    assert!(terrain.structures().cave_floor(Vec2::new(p.x, p.z)));
}

/// A cave's tunnel runs the length of its massif in one bore: on seed 23 a
/// cave across a valley between two long climbs had its road held up the
/// valley's sides, and the hill over it came out in two thin tunnels with
/// no room for a chamber - such a site is now turned down.
#[test]
fn a_cave_is_one_long_bore_or_none() {
    for seed in [16, 23] {
        let terrain = Terrain::new(seed);
        for feature in terrain.circuit_features() {
            if feature.kind != FeatureKind::Cave {
                continue;
            }
            let bored: Vec<&Structure> = terrain
                .structures()
                .tunnels()
                .filter(|t| t.sections.iter().any(|s| feature.zone.contains(s.pos, 0.0)))
                .collect();
            assert_eq!(bored.len(), 1, "seed {seed}: the cave is bored in pieces");
            let bore = bored[0].cave.as_ref().expect("a cave's tunnel is rock");
            assert!(
                !bore.chambers.is_empty(),
                "seed {seed}: a cave with no chamber"
            );
            assert!(bored[0].length() > 150.0, "seed {seed}: a short cave");
        }
    }
    let valley = Terrain::new(23);
    assert!(valley
        .circuit_features()
        .iter()
        .all(|f| f.kind != FeatureKind::Cave));
}
