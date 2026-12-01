//! The weapon cache's byte LRU and failed-path set.

use tf2tools_app::viewer::held::{ByteLru, FailedPaths};

#[test]
fn eviction_frees_the_least_recently_touched_bytes_first() {
    let mut lru = ByteLru::new(100);
    assert!(lru.insert("a".into(), 1, 40, 1).is_empty());
    assert!(lru.insert("b".into(), 2, 40, 2).is_empty());
    assert_eq!(lru.get("a", 3), Some(&1));
    assert_eq!(lru.insert("c".into(), 3, 40, 4), ["b"]);
    assert_eq!((lru.bytes(), lru.len()), (80, 2));
    assert!(lru.peek("b").is_none());
}

#[test]
fn an_entry_touched_this_frame_is_never_evicted() {
    let mut lru = ByteLru::new(100);
    lru.insert("a".into(), 1, 60, 5);
    assert!(lru.insert("b".into(), 2, 60, 5).is_empty());
    assert_eq!(lru.bytes(), 120);
    assert_eq!(lru.get("b", 6), Some(&2));
    assert_eq!(lru.insert("c".into(), 3, 10, 6), ["a"]);
    assert_eq!(lru.bytes(), 70);
}

#[test]
fn reinserting_a_key_replaces_its_bytes_and_peek_does_not_touch() {
    let mut lru = ByteLru::new(100);
    lru.insert("a".into(), 1, 40, 1);
    lru.insert("a".into(), 9, 10, 2);
    assert_eq!((lru.bytes(), lru.peek("a")), (10, Some(&9)));
    lru.insert("b".into(), 2, 50, 3);
    assert_eq!(lru.peek("a"), Some(&9));
    assert_eq!(
        lru.insert("c".into(), 3, 50, 4),
        ["a"],
        "peek must not have touched a"
    );
}

#[test]
fn removing_a_key_frees_its_bytes() {
    let mut lru = ByteLru::new(100);
    lru.insert("a".into(), 1, 40, 1);
    lru.insert("b".into(), 2, 30, 1);
    assert_eq!(lru.remove("a"), Some(1));
    assert_eq!((lru.bytes(), lru.len()), (30, 1));
    assert_eq!(lru.remove("a"), None);
}

#[test]
fn the_failed_set_stops_at_its_cap() {
    let mut failed = FailedPaths::new(2);
    assert!(failed.insert("x") && failed.insert("y"));
    assert!(failed.is_full());
    assert!(!failed.insert("z"));
    assert!(failed.contains("x") && !failed.contains("z"));
    assert!(failed.insert("x"), "a path already held stays held");
}
