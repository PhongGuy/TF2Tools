//! The file types the next open-file dialog offers, set by the app just before it asks.

use std::cell::RefCell;

thread_local! {
    static NEXT: RefCell<Vec<(String, Vec<String>)>> = const { RefCell::new(Vec::new()) };
}

/// Sets the file types the next `prompt_for_paths` on this thread offers, as (label, patterns)
/// pairs with the first one preselected; an empty list offers every file. That call takes them.
pub fn set_next_open_filters(filters: Vec<(String, Vec<String>)>) {
    NEXT.with(|next| *next.borrow_mut() = filters);
}

/// Takes the file types set for this dialog, leaving none for the next one.
#[allow(dead_code)]
pub(crate) fn take_next_open_filters() -> Vec<(String, Vec<String>)> {
    NEXT.with(RefCell::take)
}
