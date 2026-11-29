//! Tests for the texture recipes and the language they are written in.

use super::recipe::parse;
use super::*;

/// Every channel of every built-in recipe tiles: shifting a lookup by one
/// whole tile, either way on either axis, gives the same value - so the
/// right edge continues into the left with no seam.
#[test]
fn the_textures_tile() {
    for (name, packed) in BUILT_IN {
        let recipe = parse(&packed.text()).unwrap_or_else(|e| panic!("{name}: {e}"));
        for i in 0..24 {
            for j in 0..24 {
                let (u, v) = (i as f32 / 24.0 + 0.013, j as f32 / 24.0 + 0.007);
                let here = recipe.texel(u, v);
                for (du, dv) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
                    let there = recipe.texel(u + du, v + dv);
                    for k in 0..4 {
                        assert!(
                            (here[k] - there[k]).abs() < 0.01,
                            "{name} channel {k} at ({u}, {v}) shifted by ({du}, {dv}): {} vs {}",
                            here[k],
                            there[k]
                        );
                    }
                }
            }
        }
    }
}

/// Each channel actually varies - a recipe that silently produced a flat
/// channel (a misnamed store, say) would still tile.
#[test]
fn every_channel_has_detail() {
    for (name, packed) in BUILT_IN {
        let recipe = parse(&packed.text()).unwrap();
        let samples: Vec<[f32; 4]> = (0..400)
            .map(|i| recipe.texel((i % 20) as f32 / 20.0 + 0.01, (i / 20) as f32 / 20.0 + 0.02))
            .collect();
        for k in 0..4 {
            let (lo, hi) = samples.iter().fold((f32::MAX, f32::MIN), |(lo, hi), s| {
                (lo.min(s[k]), hi.max(s[k]))
            });
            assert!(hi - lo > 0.2, "{name} channel {k} spans only {lo}..{hi}");
        }
    }
}

fn error_of(text: &str) -> String {
    parse(text).expect_err("the recipe should have been rejected")
}

#[test]
fn a_recipe_needs_its_header_size_and_outputs() {
    assert!(error_of("size 8 8\n").contains("texgen-recipe 1"));
    assert!(
        error_of("texgen-recipe 1\nflat value=1\nstore name=a\nout r=a g=a b=a a=a\n")
            .contains("size")
    );
    assert!(error_of("texgen-recipe 1\nsize 8 8\nflat value=1\nstore name=a\n").contains("out"));
    assert!(error_of("texgen-recipe 1\nsize 12 12\n").contains("power of two"));
}

#[test]
fn mistakes_are_reported_with_their_line() {
    let base = "texgen-recipe 1\nsize 8 8\n";
    let unknown_op = error_of(&format!("{base}sparkle seed=1\n"));
    assert!(unknown_op.contains("line 3") && unknown_op.contains("sparkle"));
    let unknown_key = error_of(&format!("{base}noise freq_x=2 freq_y=2 sede=4\n"));
    assert!(unknown_key.contains("line 3") && unknown_key.contains("sede"));
    let missing = error_of(&format!("{base}noise freq_x=2\n"));
    assert!(missing.contains("freq_y"));
    let bad_number = error_of(&format!("{base}pow exp=lots\n"));
    assert!(bad_number.contains("exp=lots"));
    let unstored = error_of(&format!("{base}flat value=1\nmerge with=ghost\n"));
    assert!(unstored.contains("line 4") && unstored.contains("ghost"));
}

#[test]
fn comments_and_defaults_work() {
    let recipe = parse(
        "texgen-recipe 1\n# a comment\nsize 8 8\n\nflat value=0.25\nmad mul=2\nstore name=x\n\
         flat value=1\nmerge mode=subtract with=x amount=0.5\nstore name=y\nout r=x g=y b=x a=y\n",
    )
    .unwrap();
    assert_eq!(recipe.texel(0.3, 0.6), [0.5, 0.75, 0.5, 0.75]);
}

/// Values that read as numbers but would make the bake panic or hang are
/// refused when the recipe is read, so an override can never crash the
/// game while baking.
#[test]
fn values_that_would_break_the_bake_are_refused() {
    let base = "texgen-recipe 1\nsize 8 8\n";
    for bad in [
        "cells freq=0",
        "cells freq=4 jitter=3",
        "clamp lo=1 hi=0",
        "clamp lo=nan",
        "range in_low=0.5 in_high=0.5",
        "smooth lo=0.2 hi=0.2",
        "noise freq_x=2 freq_y=2 octaves=40",
        "mad mul=inf",
    ] {
        let error = error_of(&format!("{base}{bad}\n"));
        assert!(error.contains("line 3"), "`{bad}` gave: {error}");
    }
    assert!(error_of("texgen-recipe 1\nsize 256 x 256\n").contains("power of two"));
}

#[test]
fn a_comment_can_follow_an_operation() {
    let recipe = parse(
        "texgen-recipe 1\nsize 8 8\nflat value=0.5 # half\nstore name=x\nout r=x g=x b=x a=x\n",
    )
    .unwrap();
    assert_eq!(recipe.texel(0.1, 0.1), [0.5; 4]);
}
