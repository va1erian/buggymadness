//! Tests for the picker's paging, selection and keep holding.

use super::lru::Lru;
use super::*;

#[test]
fn pages_move_by_nine_and_stop_at_the_ends() {
    assert_eq!(paged(1000, 1), 1009);
    assert_eq!(paged(1000, -2), 982);
    assert_eq!(paged(4, -1), 0);
    assert_eq!(paged(MAX_SEED - 3, 1), MAX_SEED - 8);
}

#[test]
fn stepping_off_the_side_turns_the_page() {
    // Middle tile, right: stays on the page.
    assert_eq!(stepped(4, 1, 0), (5, 0));
    // Right edge, right: next page, left column, same row.
    assert_eq!(stepped(5, 1, 0), (3, 1));
    // Left edge, left: previous page, right column.
    assert_eq!(stepped(6, -1, 0), (8, -1));
    // Up and down stop at the top and bottom rows.
    assert_eq!(stepped(1, 0, -1), (1, 0));
    assert_eq!(stepped(7, 0, 1), (7, 0));
    assert_eq!(stepped(1, 0, 1), (4, 0));
}

#[test]
fn a_seed_off_the_page_gets_a_page_of_its_own() {
    let mut picker = Picker::default();
    picker.set_base(100);
    picker.show_seed(104);
    assert_eq!((picker.base(), picker.selected()), (100, 4));
    picker.show_seed(5000);
    assert_eq!((picker.base(), picker.selected()), (5000, 0));
    assert_eq!(picker.selected_seed(), 5000);
    picker.step(-1, 0);
    assert_eq!((picker.base(), picker.selected_seed()), (4991, 4993));
}

#[test]
fn the_lru_keeps_the_newest_and_hands_back_the_rest() {
    let mut lru = Lru::new(2);
    assert!(lru.put(1, "a").is_none());
    assert!(lru.put(2, "b").is_none());
    assert_eq!(lru.put(3, "c"), Some("a"));
    assert!(!lru.contains(&1) && lru.contains(&2) && lru.contains(&3));
    assert_eq!(lru.put(2, "B"), Some("b"), "the old value under a key goes");
    assert_eq!(lru.take(&2), Some("B"));
    assert!(lru.take(&2).is_none());
    assert_eq!(lru.drain(), vec!["c"]);
    let mut one = Lru::new(1);
    one.put(1, "a");
    assert_eq!(one.put(2, "b"), Some("a"));
}
