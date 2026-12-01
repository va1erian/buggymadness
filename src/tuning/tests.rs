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
    if !cfg!(target_os = "android") {
        assert_eq!(Tuning::platform_default(), Tuning::default());
    }
}
