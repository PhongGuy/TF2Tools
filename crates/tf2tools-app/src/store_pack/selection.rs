//! Which members of a sound pack the player has ticked for import. Pure state, no gpui.

use tf2tools_core::{MemberVerdict, PackMember};

/// Shown labels longer than this many chars are cut and end in "…".
const LABEL_CHARS: usize = 60;

/// One pack member as the dialog lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackRow {
    pub key: String,
    pub label: String,
    pub size: u64,
    pub verdict: MemberVerdict,
    pub in_library: bool,
    pub previewable: bool,
}

impl PackRow {
    /// Whether import takes this member: it plays as is or gets converted.
    pub fn usable(&self) -> bool {
        matches!(
            self.verdict,
            MemberVerdict::Ready | MemberVerdict::Converted
        )
    }

    /// Whether the player can tick it: usable and not already in the library.
    pub fn selectable(&self) -> bool {
        self.usable() && !self.in_library
    }

    /// The label cut to `LABEL_CHARS` chars plus "…" when longer.
    pub fn shown_label(&self) -> String {
        cut(&self.label, LABEL_CHARS)
    }
}

impl From<&PackMember> for PackRow {
    fn from(member: &PackMember) -> Self {
        Self {
            key: member.key().to_owned(),
            label: member.label().to_owned(),
            size: member.size(),
            verdict: member.verdict().clone(),
            in_library: member.in_library(),
            previewable: member.previewable(),
        }
    }
}

/// Cuts `text` to `max` chars, counting chars rather than bytes, and marks the cut with "…".
pub(crate) fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// The listed rows and a tick beside each. In-library rows always read ticked but never count.
#[derive(Debug, Clone, Default)]
pub struct PackSelection {
    rows: Vec<PackRow>,
    ticks: Vec<bool>,
}

impl PackSelection {
    /// Lists `rows` with every selectable row ticked.
    pub fn new(rows: Vec<PackRow>) -> Self {
        let ticks = rows.iter().map(PackRow::selectable).collect();
        Self { rows, ticks }
    }

    pub fn rows(&self) -> &[PackRow] {
        &self.rows
    }

    /// Whether row `index` shows a tick; false out of range.
    pub fn is_ticked(&self, index: usize) -> bool {
        self.rows
            .get(index)
            .is_some_and(|row| row.in_library || self.ticks[index])
    }

    /// Flips the tick on a selectable row; anything else is left alone.
    pub fn toggle(&mut self, index: usize) {
        if self.rows.get(index).is_some_and(PackRow::selectable) {
            self.ticks[index] = !self.ticks[index];
        }
    }

    pub fn select_all(&mut self) {
        self.set_all(true);
    }

    pub fn select_none(&mut self) {
        self.set_all(false);
    }

    /// Whether any row can be ticked at all.
    pub fn any_selectable(&self) -> bool {
        self.rows.iter().any(PackRow::selectable)
    }

    /// Whether every selectable row is ticked; false when none is selectable.
    pub fn all_selected(&self) -> bool {
        let mut open = self.selectable_ticks().peekable();
        open.peek().is_some() && open.all(|ticked| ticked)
    }

    /// How many selectable rows are ticked.
    pub fn count(&self) -> usize {
        self.selectable_ticks().filter(|ticked| *ticked).count()
    }

    /// The keys of the ticked selectable rows, in row order.
    pub fn chosen(&self) -> Vec<String> {
        self.rows
            .iter()
            .zip(&self.ticks)
            .filter(|(row, ticked)| row.selectable() && **ticked)
            .map(|(row, _)| row.key.clone())
            .collect()
    }

    /// Replaces the rows after a re-listing, keeping each key's tick; keys not seen before start unticked.
    pub fn refresh(&mut self, rows: Vec<PackRow>) {
        let ticks = rows
            .iter()
            .map(|row| {
                row.selectable()
                    && self
                        .rows
                        .iter()
                        .zip(&self.ticks)
                        .any(|(old, ticked)| old.key == row.key && *ticked)
            })
            .collect();
        self.rows = rows;
        self.ticks = ticks;
    }

    fn set_all(&mut self, on: bool) {
        for (row, tick) in self.rows.iter().zip(self.ticks.iter_mut()) {
            if row.selectable() {
                *tick = on;
            }
        }
    }

    fn selectable_ticks(&self) -> impl Iterator<Item = bool> + '_ {
        self.rows
            .iter()
            .zip(&self.ticks)
            .filter(|(row, _)| row.selectable())
            .map(|(_, ticked)| *ticked)
    }
}
