//! GameBanana tags as players see them: technical metadata dropped, TF2 gamemode codes named.
//! Every reader of a GameBanana tag list goes through `clean_tags`, so cards, details and the
//! tag filter agree whatever an older sync stored.

/// Titled GameBanana attributes that describe how a file was made, not what it is.
/// Keys come from the recorded listings; other titled tags such as "Casual Compatibility" stay.
const TECHNICAL_KEYS: &[&str] = &[
    "Development State",
    "Texture",
    "Software Used",
    "Purity",
    "Bitrate",
];

/// Titles under which GameBanana lists gamemode codes.
const GAMEMODE_KEYS: &[&str] = &["Gamemode", "Gamemodes", "Game Mode", "Game Modes"];

/// TF2 gamemode codes (map prefixes) and the names players know them by.
const GAMEMODES: &[(&str, &str)] = &[
    ("ad", "Attack/Defend"),
    ("arena", "Arena"),
    ("cp", "Control Points"),
    ("ctf", "Capture the Flag"),
    ("jump", "Jump"),
    ("koth", "King of the Hill"),
    ("mge", "MGE"),
    ("mvm", "Mann vs. Machine"),
    ("pass", "PASS Time"),
    ("pd", "Player Destruction"),
    ("pl", "Payload"),
    ("plr", "Payload Race"),
    ("rd", "Robot Destruction"),
    ("sd", "Special Delivery"),
    ("surf", "Surf"),
    ("tc", "Territorial Control"),
    ("tr", "Training"),
    ("trade", "Trade"),
    ("vsh", "Versus Saxton Hale"),
    ("zi", "Zombie Infection"),
];

/// `raw` as players see it, in order and without repeats.
pub(crate) fn clean_tags(raw: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |tag: String| {
        if !out.contains(&tag) {
            out.push(tag);
        }
    };
    for tag in raw {
        // A titled tag is "Key: value"; free tags carry no ": ".
        if let Some((key, value)) = tag.split_once(": ") {
            if has_key(TECHNICAL_KEYS, key) {
                continue;
            }
            if has_key(GAMEMODE_KEYS, key) {
                codes(value).for_each(&mut push);
                continue;
            }
        }
        // A bare list is split only when it names a gamemode, so "hello, world" stays whole.
        if tag.split(',').any(|part| gamemode(part.trim()).is_some()) {
            codes(&tag).for_each(&mut push);
        } else {
            push(tag);
        }
    }
    out
}

fn has_key(keys: &[&str], key: &str) -> bool {
    keys.iter().any(|k| k.eq_ignore_ascii_case(key.trim()))
}

fn gamemode(code: &str) -> Option<&'static str> {
    GAMEMODES
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(code))
        .map(|(_, name)| *name)
}

/// The comma-separated entries of `list`, each code named and anything else kept as written.
fn codes(list: &str) -> impl Iterator<Item = String> + '_ {
    list.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| gamemode(part).unwrap_or(part).to_owned())
}

/// Whether the stored JSON list `json` carries `tag` once cleaned; the tag filter's SQL function.
pub(crate) fn json_has_tag(json: &str, tag: &str) -> bool {
    clean_tags_json(json).iter().any(|t| t == tag)
}

/// The cleaned tags of a stored JSON list; empty when the column holds anything else.
pub(crate) fn clean_tags_json(json: &str) -> Vec<String> {
    clean_tags(super::items::string_list(json))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(raw: &[&str]) -> Vec<String> {
        clean_tags(raw.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn technical_titled_tags_are_dropped() {
        let raw = [
            "Development State: Final",
            "Texture: Default",
            "Software Used: VTFEdit",
            "Purity: Fun",
            "Bitrate: 1024 kbit/s",
            "software used: GIMP",
        ];
        assert!(clean(&raw).is_empty(), "{:?}", clean(&raw));
    }

    #[test]
    fn ordinary_and_other_titled_tags_are_kept_in_order() {
        assert_eq!(
            clean(&["medigun", "Resolution: 1920x1080", "a cappella", "Fun"]),
            ["medigun", "Resolution: 1920x1080", "a cappella", "Fun"]
        );
    }

    #[test]
    fn gamemode_codes_become_names_and_a_joined_list_splits() {
        assert_eq!(
            clean(&["ad, pd, rd", "koth", "CTF"]),
            [
                "Attack/Defend",
                "Player Destruction",
                "Robot Destruction",
                "King of the Hill",
                "Capture the Flag"
            ]
        );
    }

    #[test]
    fn a_gamemode_titled_tag_lists_its_codes() {
        assert_eq!(
            clean(&["Gamemode: pl, plr", "Gamemodes: mvm"]),
            ["Payload", "Payload Race", "Mann vs. Machine"]
        );
    }

    #[test]
    fn unknown_codes_pass_through_and_repeats_collapse() {
        assert_eq!(
            clean(&["cp, xyz", "Control Points", "bball", "hello, world"]),
            ["Control Points", "xyz", "bball", "hello, world"]
        );
    }

    #[test]
    fn a_stored_list_is_cleaned_and_a_malformed_one_is_empty() {
        assert_eq!(
            clean_tags_json(r#"["Purity: Pure","pl","medigun"]"#),
            ["Payload", "medigun"]
        );
        assert!(clean_tags_json("not json").is_empty());
    }
}
