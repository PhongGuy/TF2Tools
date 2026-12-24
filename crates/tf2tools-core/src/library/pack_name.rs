//! Splits the stored name of a sound that came from a pack into its own name and the pack's.
//!
//! An import joins the two with " - ", and either may hold that text itself, so the cut comes
//! from the recorded member key and the store's name, never from the dash alone.

use crate::store::member_label_choices;

/// What an import puts between a member's label and its pack's name.
const JOIN: &str = " - ";

/// A pack sound's own name and the name of its pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PackName {
    pub(super) own: String,
    pub(super) pack: String,
}

/// What the library records about where a store sound came from.
pub(super) struct PackSource<'a> {
    /// The member key: the file's path through the download's archives.
    pub(super) member: &'a str,
    /// How many usable sounds the pack holds; `None` when it was not recorded.
    pub(super) size: Option<i64>,
    /// The item's name in the store list now, which may have changed since the import.
    pub(super) store_name: Option<&'a str>,
}

impl PackName {
    /// The two names inside `name`, or `None` when it is one name or the cut is in doubt.
    pub(super) fn split(name: &str, source: &PackSource<'_>) -> Option<Self> {
        // The only sound of its download took the store's name, whatever dashes that has.
        if source.size.is_some_and(|size| size < 2) || source.store_name == Some(name) {
            return None;
        }
        let labels = member_label_choices(source.member);
        // While the store still has the name the import used, it settles the cut.
        let by_store = source.store_name.and_then(|pack| {
            labels
                .iter()
                .find(|own| joined(own, pack) == name || joined(pack, own) == name)
                .map(|own| Self::new(own, pack))
        });
        if by_store.is_some() {
            return by_store;
        }
        // Otherwise the file alone has to: the sound must be known to come from a pack, and
        // only one of the labels its path can give may fit.
        if source.size.is_none() || labels.iter().any(|label| label == name) {
            return None;
        }
        let mut cuts: Vec<Self> = Vec::new();
        for own in &labels {
            let after = name.strip_prefix(own).and_then(|n| n.strip_prefix(JOIN));
            let before = name.strip_suffix(own).and_then(|n| n.strip_suffix(JOIN));
            let packs = [after, before].into_iter().flatten();
            for pack in packs.filter(|pack| !pack.trim().is_empty()) {
                let cut = Self::new(own, pack);
                if !cuts.contains(&cut) {
                    cuts.push(cut);
                }
            }
        }
        match cuts.len() {
            1 => cuts.pop(),
            _ => None,
        }
    }

    fn new(own: &str, pack: &str) -> Self {
        Self {
            own: own.to_owned(),
            pack: pack.to_owned(),
        }
    }
}

fn joined(first: &str, second: &str) -> String {
    format!("{first}{JOIN}{second}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(
        name: &str,
        member: &str,
        size: Option<i64>,
        store_name: Option<&str>,
    ) -> Option<(String, String)> {
        let source = PackSource {
            member,
            size,
            store_name,
        };
        PackName::split(name, &source).map(|n| (n.own, n.pack))
    }

    fn parts(own: &str, pack: &str) -> Option<(String, String)> {
        Some((own.to_owned(), pack.to_owned()))
    }

    #[test]
    fn a_pack_sound_splits_at_the_store_name() {
        let split = split("a - b - Pack", "a - b.wav", Some(3), Some("Pack"));
        assert_eq!(split, parts("a - b", "Pack"));
    }

    #[test]
    fn a_dash_in_the_pack_name_stays_with_the_pack() {
        let got = split("hit - My - Pack", "hit.wav", Some(2), Some("My - Pack"));
        assert_eq!(got, parts("hit", "My - Pack"));
    }

    #[test]
    fn the_older_order_with_the_pack_first_splits_too() {
        let got = split("Pack - hit", "x/hit.wav", Some(2), Some("Pack"));
        assert_eq!(got, parts("hit", "Pack"));
    }

    #[test]
    fn a_label_taken_from_the_folders_is_recognised() {
        let got = split(
            "Sound 1 - Pack",
            "Sound 1.zip/hitsound.wav",
            Some(14),
            Some("Pack"),
        );
        assert_eq!(got, parts("Sound 1", "Pack"));
    }

    #[test]
    fn a_pack_renamed_or_gone_from_the_store_splits_by_the_file_alone() {
        for store in [None, Some("Pack 2.0")] {
            let got = split("hit - Pack", "hit.wav", Some(2), store);
            assert_eq!(got, parts("hit", "Pack"), "{store:?}");
        }
    }

    #[test]
    fn a_name_that_splits_two_ways_stays_whole_without_the_store() {
        // "b" in folder "a" could be "a" of "b - Pack" or "a - b" of "Pack".
        let name = "a - b - Pack";
        assert_eq!(split(name, "a/b.wav", Some(2), None), None);
        let got = split(name, "a/b.wav", Some(2), Some("Pack"));
        assert_eq!(got, parts("a - b", "Pack"));
    }

    #[test]
    fn a_sound_that_was_never_joined_stays_whole() {
        // A download of one sound takes the store's name, dash and all.
        let store = Some("hit - Loud");
        assert_eq!(split("hit - Loud", "hit.wav", Some(1), store), None);
        assert_eq!(split("hit - Loud", "hit.wav", None, store), None);
        assert_eq!(split("hit - Loud", "hit.wav", None, None), None);
        // With no store row at import, the label was the whole name.
        assert_eq!(split("a - b", "a/b.wav", Some(2), None), None);
        assert_eq!(split("My own name", "hit.wav", Some(2), Some("Pack")), None);
    }

    #[test]
    fn a_row_without_a_pack_size_splits_only_at_the_store_name() {
        let got = split("hit - Pack", "hit.wav", None, Some("Pack"));
        assert_eq!(got, parts("hit", "Pack"));
    }
}
