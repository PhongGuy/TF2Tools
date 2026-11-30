use tf2tools_app::store_pack::selection::{PackRow, PackSelection};
use tf2tools_core::{MemberRefusal, MemberVerdict};

fn row(key: &str, verdict: MemberVerdict, in_library: bool) -> PackRow {
    PackRow {
        key: key.to_owned(),
        label: key.to_owned(),
        size: 10,
        verdict,
        in_library,
        previewable: true,
    }
}

/// a ready, b converted, c ready but in the library, d refused.
fn rows() -> Vec<PackRow> {
    vec![
        row("a", MemberVerdict::Ready, false),
        row("b", MemberVerdict::Converted, false),
        row("c", MemberVerdict::Ready, true),
        row(
            "d",
            MemberVerdict::Refused(MemberRefusal::Compressed),
            false,
        ),
    ]
}

fn ticks(s: &PackSelection) -> Vec<bool> {
    (0..s.rows().len()).map(|i| s.is_ticked(i)).collect()
}

#[test]
fn every_usable_row_not_in_the_library_starts_ticked() {
    let s = PackSelection::new(rows());
    assert_eq!(ticks(&s), [true, true, true, false]);
    let open: Vec<bool> = s.rows().iter().map(PackRow::selectable).collect();
    assert_eq!(open, [true, true, false, false]);
    let usable: Vec<bool> = s.rows().iter().map(PackRow::usable).collect();
    assert_eq!(usable, [true, true, true, false]);
    assert_eq!(s.chosen(), ["a", "b"]);
    assert_eq!(s.count(), 2);
}

#[test]
fn only_selectable_rows_toggle() {
    let mut s = PackSelection::new(rows());
    s.toggle(0);
    s.toggle(2);
    s.toggle(3);
    s.toggle(99);
    assert_eq!(s.chosen(), ["b"]);
    assert!(s.is_ticked(2), "a library row stays ticked");
    assert!(!s.is_ticked(3));
    assert!(!s.is_ticked(99));
    s.toggle(0);
    assert_eq!(s.chosen(), ["a", "b"]);
}

#[test]
fn select_all_and_none_cover_only_selectable_rows() {
    let mut s = PackSelection::new(rows());
    assert!(s.all_selected());
    s.select_none();
    assert_eq!(s.count(), 0);
    assert!(!s.all_selected());
    assert!(s.is_ticked(2));
    s.select_all();
    assert_eq!(s.chosen(), ["a", "b"]);
    assert!(!s.is_ticked(3));
}

#[test]
fn nothing_selectable_is_never_all_selected() {
    let s = PackSelection::new(vec![row("c", MemberVerdict::Ready, true)]);
    assert!(!s.all_selected());
    assert_eq!(s.count(), 0);
    assert!(s.chosen().is_empty());
}

#[test]
fn a_refresh_keeps_the_players_ticks_and_leaves_new_rows_unticked() {
    let mut s = PackSelection::new(rows());
    s.toggle(1);
    let mut next = rows();
    next[0].in_library = true;
    next.push(row("e", MemberVerdict::Ready, false));
    s.refresh(next);
    assert_eq!(ticks(&s), [true, false, true, false, false]);
    assert!(s.chosen().is_empty());
    assert_eq!(s.rows().len(), 5);
}

#[test]
fn a_long_label_is_cut_with_an_ellipsis() {
    let mut r = row("k", MemberVerdict::Ready, false);
    r.label = "x".repeat(100);
    assert_eq!(r.shown_label(), format!("{}…", "x".repeat(60)));
    r.label = "é".repeat(60);
    assert_eq!(r.shown_label(), "é".repeat(60));
}
