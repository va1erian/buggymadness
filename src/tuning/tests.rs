//! Tests for the tuning table's defaults, desktop and handheld.

use super::*;

/// Every field of `tuning` lies inside the range its slider allows.
fn assert_in_range(mut tuning: Tuning) {
    for field in tuning.fields() {
        assert!(
            (field.min..=field.max).contains(field.value),
            "{} = {} is outside {}..={}",
            field.name,
            field.value,
            field.min,
            field.max
        );
    }
}

#[test]
fn desktop_defaults_are_inside_their_ranges() {
    assert_in_range(Tuning::default());
}

#[test]
fn handheld_defaults_are_inside_their_ranges() {
    let mut tuning = Tuning::default();
    tuning.handheld();
    assert_in_range(tuning);
}

#[test]
fn handheld_draws_less_than_a_desktop() {
    let desktop = Tuning::default();
    let mut handheld = desktop;
    handheld.handheld();
    assert!(handheld.near_view_radius < desktop.near_view_radius);
    assert!(handheld.scenery_view_radius < desktop.scenery_view_radius);
    assert!(handheld.far_view_radius < desktop.far_view_radius);
    assert!(handheld.shadow_distance < desktop.shadow_distance);
}

#[test]
fn only_the_draw_distances_change_on_a_handheld() {
    let desktop = Tuning::default();
    let mut handheld = desktop;
    handheld.handheld();
    let (mut a, mut b) = (desktop, handheld);
    let changed: Vec<_> = a
        .fields()
        .into_iter()
        .zip(b.fields())
        .filter(|(x, y)| x.value != y.value)
        .map(|(x, _)| x.name)
        .collect();
    assert_eq!(
        changed,
        [
            "near_view_radius",
            "scenery_view_radius",
            "far_tree_radius",
            "far_view_radius",
            "shadow_distance"
        ]
    );
}

#[test]
fn platform_default_is_the_plain_default_off_a_handheld() {
    if !crate::gfx::tier().is_handheld() {
        assert_eq!(Tuning::platform_default(), Tuning::default());
    }
}

/// Far trees count as off unless they would still stand past the near ring:
/// a distance that only shortened the near ring's own trees is worse than
/// none.
#[test]
fn far_trees_are_off_unless_they_reach_past_the_near_ring() {
    let mut tuning = Tuning::default();
    assert_eq!(tuning.tree_radius(), tuning.far_tree_radius);
    for too_short in [0.0, 400.0, 700.0, 850.0] {
        tuning.far_tree_radius = too_short;
        assert_eq!(tuning.tree_radius(), 0.0, "at {too_short} m");
    }
    tuning.far_tree_radius = 1_000.0;
    assert_eq!(tuning.tree_radius(), 1_000.0);
    // A wider near ring needs a longer tree distance to be worth it.
    tuning.near_view_radius = 10.0;
    assert_eq!(tuning.tree_radius(), 0.0);
}

/// A file saved by an older build still loads: the air control values it holds
/// no longer exist and are ignored, and values retuned since keep today's
/// defaults rather than the old ones.
#[test]
fn a_file_with_removed_and_retuned_names_still_loads() {
    let mut tuning = Tuning::default();
    tuning.apply_saved(
        "# buggymadness tuning v3\nair_pitch 11\nair_roll 12\nair_control_delay 0.35\n\
         mass 800\nsuspension_damp_bump 5000\nfar_view_radius 9\n",
    );
    let defaults = Tuning::default();
    assert_eq!(tuning.mass, defaults.mass);
    assert_eq!(tuning.suspension_damp_bump, defaults.suspension_damp_bump);
    assert_eq!(tuning.far_view_radius, 9.0);
}
