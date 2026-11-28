//! Tests for terrain lighting queries.

use super::*;

#[test]
fn sun_visibility_and_sun_visibility_at_agree_on_the_ground() {
    // sun_visibility is defined as sun_visibility_at evaluated at the
    // ground's own height - this is the acceptance test that the
    // refactor which split them did not change the terrain mesh's own
    // baked lighting, which still calls the two-argument form.
    let terrain = Terrain::new(7);
    let sun = sun_direction(34.0, 60.0);
    for (x, z) in sample_points() {
        let ground = terrain.height(x, z);
        assert_eq!(
            terrain.sun_visibility(x, z, sun),
            terrain.sun_visibility_at(x, z, ground, sun),
            "sun_visibility diverged from sun_visibility_at at ground height"
        );
    }
}

#[test]
fn sky_openness_and_sky_openness_at_agree_on_the_ground() {
    let terrain = Terrain::new(7);
    for (x, z) in sample_points() {
        let ground = terrain.height(x, z);
        assert_eq!(
            terrain.sky_openness(x, z),
            terrain.sky_openness_at(x, z, ground),
            "sky_openness diverged from sky_openness_at at ground height"
        );
    }
}

#[test]
fn a_point_in_a_ridges_shadow_differs_meaningfully_from_an_open_one() {
    // The plumbing this whole feature rests on: sun_visibility must
    // actually distinguish a shadowed spot from an open one, or baking it
    // onto scenery would just paint everything the same brightness.
    let terrain = Terrain::new(7);
    let low_sun = sun_direction(12.0, 50.0);

    let mut shadowed = None;
    let mut open = None;
    for x in (-800..800).step_by(25) {
        for z in (-800..800).step_by(25) {
            let (x, z) = (x as f32, z as f32);
            let visibility = terrain.sun_visibility(x, z, low_sun);
            if visibility < 0.15 {
                shadowed = Some((x, z, visibility));
            } else if visibility > 0.95 {
                open = Some((x, z, visibility));
            }
            if shadowed.is_some() && open.is_some() {
                break;
            }
        }
    }

    let (_, _, shadowed_visibility) =
        shadowed.expect("no shadowed point found under this seed's hills");
    let (_, _, open_visibility) = open.expect("no open point found under this seed's hills");
    assert!(
        open_visibility - shadowed_visibility > 0.5,
        "shadowed ({shadowed_visibility}) and open ({open_visibility}) sun visibility did \
         not differ meaningfully"
    );
}

#[test]
fn a_gully_loses_ambient_the_way_a_hilltop_does_not() {
    let terrain = Terrain::new(7);

    let mut gully = None;
    let mut hilltop = None;
    for x in (-800..800).step_by(25) {
        for z in (-800..800).step_by(25) {
            let (x, z) = (x as f32, z as f32);
            let openness = terrain.sky_openness(x, z);
            if gully.is_none_or(|(_, _, best)| openness < best) {
                gully = Some((x, z, openness));
            }
            if hilltop.is_none_or(|(_, _, best)| openness > best) {
                hilltop = Some((x, z, openness));
            }
        }
    }

    let (_, _, gully_openness) = gully.expect("no points sampled");
    let (_, _, hilltop_openness) = hilltop.expect("no points sampled");
    assert!(
        hilltop_openness - gully_openness > 0.1,
        "gully ({gully_openness}) and hilltop ({hilltop_openness}) sky openness did not \
         differ meaningfully"
    );
}

#[test]
fn climbing_above_a_shadowed_footprint_can_clear_the_ridge_that_casts_it() {
    // This is the reason scenery lighting has to be sampled per vertex
    // against that vertex's own height rather than once at the object's
    // base: a point standing in a ridge's shadow at ground level can see
    // the sun again once it is high enough, the same way a tree's canopy
    // clears a shadow its trunk sits inside.
    let terrain = Terrain::new(7);
    let low_sun = sun_direction(12.0, 50.0);

    let mut found = false;
    for x in (-800..800).step_by(25) {
        for z in (-800..800).step_by(25) {
            let (x, z) = (x as f32, z as f32);
            let ground = terrain.height(x, z);
            let at_ground = terrain.sun_visibility_at(x, z, ground, low_sun);
            if at_ground < 0.15 {
                let climbed = terrain.sun_visibility_at(x, z, ground + 60.0, low_sun);
                if climbed - at_ground > 0.5 {
                    found = true;
                }
            }
        }
    }
    assert!(
        found,
        "no shadowed footprint under this seed's hills cleared its shadow by climbing"
    );
}
