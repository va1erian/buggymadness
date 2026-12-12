//! Tests for the country round the towns: that every kind of it grows, in
//! its order outwards, clear of the roads and of itself.

use macroquad::math::Vec3;

use super::*;

const SEEDS: [u64; 3] = [2, 7, 14];

fn worlds() -> Vec<Terrain> {
    SEEDS.iter().map(|&seed| Terrain::new(seed)).collect()
}

fn outskirts(town: &Town) -> &[Building] {
    &town.buildings[town.core..]
}

/// Across a few seeds, every kind of outskirts turns up: suburbs, strip
/// malls with their car parks, industrial yards, farmsteads and fields -
/// and the trees keep off them.
#[test]
fn every_kind_of_outskirts_grows_and_keeps_the_trees_off() {
    let mut lots = [0usize; 4];
    let mut uses = [0usize; 4];
    for terrain in worlds() {
        for town in terrain.towns() {
            for lot in &town.lots {
                let k = match lot.cover {
                    Cover::Lawn => 0,
                    Cover::Parking => 1,
                    Cover::Hardstand => 2,
                    Cover::Field(_) => 3,
                    _ => continue,
                };
                lots[k] += 1;
                match lot.cover {
                    Cover::Field(_) => assert!(terrain.on_farmland(lot.centre)),
                    Cover::Parking | Cover::Hardstand => {
                        assert!(terrain.in_built_up(lot.centre, 0.0))
                    }
                    _ => {}
                }
            }
            for b in outskirts(town) {
                let k = match b.kind {
                    Use::House => 0,
                    Use::Mall => 1,
                    Use::Hangar => 2,
                    Use::Barn => 3,
                    other => panic!("a {other:?} in {}'s outskirts", town.name),
                };
                uses[k] += 1;
            }
        }
    }
    assert!(
        lots.iter().all(|&n| n > 0),
        "lawns, car parks, yards, fields: {lots:?}"
    );
    assert!(
        uses.iter().all(|&n| n > 0),
        "houses, malls, hangars, barns: {uses:?}"
    );
}

/// The country grades outwards from each town: its lawns lie nearer the
/// town than its fields do, and none of it is inside the town's own grid.
#[test]
fn suburbs_lie_nearer_town_than_farmland() {
    let (mut near, mut far, mut towns) = (0.0f32, 0.0f32, 0);
    for terrain in worlds() {
        for town in terrain.towns() {
            let mean = |pick: fn(Cover) -> bool| {
                let d: Vec<f32> = town
                    .lots
                    .iter()
                    .filter(|l| pick(l.cover))
                    .map(|l| l.centre.distance(town.centre))
                    .collect();
                (!d.is_empty()).then(|| d.iter().sum::<f32>() / d.len() as f32)
            };
            if let (Some(lawn), Some(field)) = (
                mean(|c| c == Cover::Lawn),
                mean(|c| matches!(c, Cover::Field(_))),
            ) {
                near += lawn;
                far += field;
                towns += 1;
            }
            for b in outskirts(town) {
                assert!(
                    !town.contains(b.centre, 0.0),
                    "{} sprawls into its grid",
                    town.name
                );
            }
        }
    }
    assert!(towns > 0, "no town has both suburbs and fields");
    assert!(near < far, "lawns average {near} m out, fields {far} m");
}

/// Nothing in the outskirts stands on a road, and no prop stands in a
/// building.
#[test]
fn outskirts_keep_off_the_roads_and_out_of_the_buildings() {
    for terrain in worlds() {
        let roads = terrain.road_centrelines();
        let off_road = |p: Vec2, clearance: f32| {
            roads.iter().all(|line| {
                line.windows(2)
                    .all(|pair| segment_distance(p, pair[0], pair[1]) >= clearance)
            })
        };
        for town in terrain.towns() {
            for prop in &town.props {
                assert!(
                    off_road(prop.centre, KERB),
                    "a {:?} of {} stands on a road at {}",
                    prop.kind,
                    town.name,
                    prop.centre
                );
                for b in &town.buildings {
                    assert!(
                        !rects_overlap(
                            (prop.centre, prop.along, prop.half),
                            (b.centre, b.along, b.half),
                            0.0
                        ),
                        "a {:?} of {} stands in a building",
                        prop.kind,
                        town.name
                    );
                }
            }
            for lot in town.lots.iter().filter(|l| l.cover.levelled()) {
                for corner in lot.corners() {
                    assert!(
                        off_road(corner, KERB),
                        "{}'s car park or yard is on a road",
                        town.name
                    );
                }
            }
        }
    }
}

#[test]
fn the_same_seed_grows_the_same_outskirts() {
    let (a, b) = (Terrain::new(SEEDS[0]), Terrain::new(SEEDS[0]));
    for (x, y) in a.towns().iter().zip(b.towns()) {
        assert_eq!(x.core, y.core);
        assert_eq!(x.lots.len(), y.lots.len());
        assert_eq!(x.props.len(), y.props.len());
        for (p, q) in x.props.iter().zip(&y.props) {
            assert_eq!(p.centre, q.centre);
            assert_eq!(p.base, q.base);
        }
    }
}

/// A lot paints the ground under it and nothing past its edge; a later lot
/// paints over an earlier one.
#[test]
fn a_lot_paints_only_its_own_ground() {
    let lot = |cover, centre| Lot {
        centre,
        along: Vec2::X,
        front: Vec2::Y,
        half: Vec2::new(20.0, 10.0),
        cover,
    };
    let lots = [
        lot(Cover::Field(Crop::Rapeseed), Vec2::ZERO),
        lot(Cover::Parking, Vec2::new(30.0, 0.0)),
    ];
    let painter = Painter {
        lots: lots.iter().collect(),
        cell: 1.6,
    };
    let ground = Vec3::new(0.3, 0.45, 0.2);
    assert_eq!(painter.paint(Vec2::new(0.0, 30.0), ground), ground);
    let field = painter.paint(Vec2::new(-10.0, 0.0), ground);
    assert!(
        field.x > 0.7 && field.z < 0.3,
        "rapeseed paints yellow: {field}"
    );
    let tarmac = painter.paint(Vec2::new(15.0, 0.0), ground);
    assert!(
        tarmac.max_element() < 0.25,
        "the car park paints over the field: {tarmac}"
    );
}
