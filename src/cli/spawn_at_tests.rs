//! Tests for `--spawn-at` argument parsing.

use super::parse_spawn_at;

#[test]
fn parses_five_comma_separated_numbers() {
    assert_eq!(
        parse_spawn_at("232,44,-81,-135,-29"),
        Some([232.0, 44.0, -81.0, -135.0, -29.0])
    );
}

#[test]
fn rejects_the_wrong_field_count() {
    assert_eq!(parse_spawn_at("1,2,3,4"), None);
    assert_eq!(parse_spawn_at("1,2,3,4,5,6"), None);
    assert_eq!(parse_spawn_at(""), None);
}

#[test]
fn rejects_a_non_numeric_field() {
    assert_eq!(parse_spawn_at("1,2,three,4,5"), None);
}

#[test]
fn tolerates_stray_whitespace_around_fields() {
    // A value copied out of a terminal or a screenshot filename by hand
    // can easily pick up a stray space after a comma.
    assert_eq!(
        parse_spawn_at(" 1, 2, 3, 4, 5 "),
        Some([1.0, 2.0, 3.0, 4.0, 5.0])
    );
}
