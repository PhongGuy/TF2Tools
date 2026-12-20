//! The curated HUD model and v5's store filters.
//!
//! `CuratedHud` reads a hud-db record out of a store row; `CuratedFilter` narrows a list
//! of them in memory with v5's rules (`store-state.svelte.ts`).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use gpui_kit::SharedString;
use serde_json::Value;
use tf2tools_core::{StoreItem, StoreItemId, StoreKind};

use crate::i18n::tr;
use crate::links::web_page;

/// An operating system a curated HUD declares support for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    /// Every OS, in filter order.
    pub const ALL: [Os; 3] = [Os::Windows, Os::Mac, Os::Linux];

    /// The OS this build runs on; anything that is neither macOS nor Linux counts as Windows.
    pub fn current() -> Os {
        match std::env::consts::OS {
            "macos" => Os::Mac,
            "linux" => Os::Linux,
            _ => Os::Windows,
        }
    }

    /// The value hud-db uses in `traits.os`.
    pub fn key(self) -> &'static str {
        match self {
            Os::Windows => "windows",
            Os::Mac => "mac",
            Os::Linux => "linux",
        }
    }

    /// The display label.
    pub fn label(self) -> &'static str {
        match self {
            Os::Windows => "Windows",
            Os::Mac => "Mac",
            Os::Linux => "Linux",
        }
    }

    /// The OS hud-db means by a `traits.os` value, or None for one it does not list.
    pub fn from_key(key: &str) -> Option<Os> {
        Os::ALL.into_iter().find(|os| os.key() == key)
    }

    /// The system's proper name, the same in every language; the filter keeps v5's short label.
    pub fn name(self) -> &'static str {
        match self {
            Os::Windows => "Windows",
            Os::Mac => "macOS",
            Os::Linux => "Linux",
        }
    }
}

/// A multi-value attribute the store filters on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Facet {
    Flag,
    Tag,
    Gamemode,
    Resolution,
}

impl Facet {
    /// The facet's id key: "flag", "tag", "gamemode" or "resolution".
    pub fn key(self) -> &'static str {
        match self {
            Facet::Flag => "flag",
            Facet::Tag => "tag",
            Facet::Gamemode => "gamemode",
            Facet::Resolution => "resolution",
        }
    }
}

/// A curated HUD: the store row plus the fields of its hud-db record.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CuratedHud {
    pub hud_id: String,
    pub name: String,
    pub author: String,
    pub repo: Option<String>,
    pub images: Vec<String>,
    pub verified: bool,
    pub prerelease: bool,
    pub release_date: Option<String>,
    pub contributors: Vec<String>,
    pub flags: Vec<String>,
    pub tags: Vec<String>,
    pub os: Vec<String>,
    pub gamemodes: Vec<String>,
    pub resolutions: Vec<String>,
    /// (key, value), sorted by key.
    pub socials: Vec<(String, String)>,
}

/// The web page a hud-db social opens, from its key and stored value. hud-db stores handles
/// (`discord: "/hTdtK9vBhE"`, `steam_group: "rayshud"`), so each key v5 knows gains its site's
/// address; a value that is already a web page (`links::web_page`) opens as it is. `None` hides
/// the social, as it does any other link.
pub fn social_url(key: &str, value: &str) -> Option<String> {
    let value = value.trim();
    if value.contains("://") {
        return web_page(value).map(str::to_string);
    }
    let handle = value.trim_start_matches('/');
    if handle.is_empty() {
        return None;
    }
    let site = match key {
        "discord" => "https://discord.gg",
        "steam_group" => "https://steamcommunity.com/groups",
        "steam_profile" => "https://steamcommunity.com/profiles",
        "twitter" => "https://twitter.com",
        "youtube" => "https://youtube.com",
        "twitch" => "https://twitch.tv",
        "github" => "https://github.com",
        _ => return None,
    };
    let url = format!("{site}/{handle}");
    web_page(&url).is_some().then_some(url)
}

impl CuratedHud {
    /// Builds a HUD from its row fields and hud-db JSON. Unparseable JSON gives the row
    /// fields only, as v5's `{}` fallback.
    pub fn parse(
        hud_id: &str,
        name: &str,
        author: &str,
        repo: Option<&str>,
        images: Vec<String>,
        data_json: &str,
    ) -> Self {
        let data: Value = serde_json::from_str(data_json).unwrap_or(Value::Null);
        let traits = &data["traits"];
        // Socials are sorted explicitly so the order never depends on serde_json's map type.
        let mut socials: Vec<(String, String)> = data["social"]
            .as_object()
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        socials.sort();
        Self {
            hud_id: hud_id.to_string(),
            name: name.to_string(),
            author: author.to_string(),
            // The repository is opened as a link, so only a web page is kept.
            repo: repo.and_then(web_page).map(str::to_string),
            images,
            verified: data["verified"].as_bool().unwrap_or(false),
            prerelease: data["prerelease"].as_bool().unwrap_or(false),
            release_date: data["releaseDate"].as_str().map(str::to_string),
            contributors: strings(&data["contributors"]),
            flags: strings(&data["flags"]),
            tags: strings(&data["tags"]),
            os: strings(&traits["os"]),
            gamemodes: strings(&traits["gamemode"]),
            resolutions: strings(&traits["res"]),
            socials,
        }
    }

    /// Reads a curated store row; `None` for any other store's item.
    pub fn from_item(item: &StoreItem) -> Option<Self> {
        let StoreItemId::Curated(hud_id) = item.id() else {
            return None;
        };
        Some(Self::parse(
            hud_id,
            item.name(),
            item.author(),
            item.repo(),
            item.images().to_vec(),
            item.data_json().unwrap_or("{}"),
        ))
    }

    /// The HUD's values for one facet.
    pub fn values(&self, facet: Facet) -> &[String] {
        match facet {
            Facet::Flag => &self.flags,
            Facet::Tag => &self.tags,
            Facet::Gamemode => &self.gamemodes,
            Facet::Resolution => &self.resolutions,
        }
    }
}

/// The string items of a JSON array; anything else reads as empty.
fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The Curated tab's filter state. An empty set leaves its facet unfiltered.
#[derive(Clone, Debug, PartialEq)]
pub struct CuratedFilter {
    pub search: String,
    pub os: BTreeSet<Os>,
    pub hide_prerelease: bool,
    pub flags: BTreeSet<String>,
    pub tags: BTreeSet<String>,
    pub gamemodes: BTreeSet<String>,
    pub resolutions: BTreeSet<String>,
}

impl CuratedFilter {
    /// The first-load state: the given OS preset and prereleases hidden.
    pub fn new(os: Os) -> Self {
        let mut filter = Self {
            search: String::new(),
            os: BTreeSet::new(),
            hide_prerelease: true,
            flags: BTreeSet::new(),
            tags: BTreeSet::new(),
            gamemodes: BTreeSet::new(),
            resolutions: BTreeSet::new(),
        };
        filter.os.insert(os);
        filter
    }

    /// Whether a HUD passes: search on name or author, flags all-of, everything else any-of.
    pub fn matches(&self, hud: &CuratedHud) -> bool {
        self.matches_query(hud, &self.search.to_lowercase())
    }

    // `matches` with the search already lowercased, so `apply` lowercases it once per list.
    fn matches_query(&self, hud: &CuratedHud, query: &str) -> bool {
        let searched = query.is_empty()
            || hud.name.to_lowercase().contains(query)
            || hud.author.to_lowercase().contains(query);
        // Facet values match ignoring case, as hud-db spells one tag several ways.
        let has = |have: &[String], value: &str| have.iter().any(|v| v.eq_ignore_ascii_case(value));
        let any_of = |wanted: &BTreeSet<String>, have: &[String]| {
            wanted.is_empty() || wanted.iter().any(|w| has(have, w))
        };
        searched
            && !(self.hide_prerelease && hud.prerelease)
            // A HUD that lists no OS claims none, so the OS filter cannot rule it out.
            && (self.os.is_empty()
                || hud.os.is_empty()
                || self
                    .os
                    .iter()
                    .any(|os| hud.os.iter().any(|v| v == os.key())))
            && self.flags.iter().all(|f| has(&hud.flags, f))
            && any_of(&self.tags, &hud.tags)
            && any_of(&self.gamemodes, &hud.gamemodes)
            && any_of(&self.resolutions, &hud.resolutions)
    }

    /// v5's `hasActiveFilters`: a search, an OS, any facet value, or prereleases shown.
    pub fn is_active(&self) -> bool {
        !self.search.is_empty()
            || !self.os.is_empty()
            || !self.hide_prerelease
            || [Facet::Flag, Facet::Tag, Facet::Gamemode, Facet::Resolution]
                .into_iter()
                .any(|facet| !self.selected(facet).is_empty())
    }

    /// The indices of the HUDs that pass, in list order.
    pub fn apply(&self, huds: &[CuratedHud]) -> Vec<usize> {
        let query = self.search.to_lowercase();
        (0..huds.len())
            .filter(|&i| self.matches_query(&huds[i], &query))
            .collect()
    }

    /// Selects a facet value, or deselects it when already selected in any spelling.
    pub fn toggle(&mut self, facet: Facet, value: &str) {
        let set = self.selected_mut(facet);
        let before = set.len();
        set.retain(|v| !v.eq_ignore_ascii_case(value));
        if set.len() == before {
            set.insert(value.to_string());
        }
    }

    /// Whether `value` is selected on `facet`, ignoring case.
    pub fn is_selected(&self, facet: Facet, value: &str) -> bool {
        self.selected(facet)
            .iter()
            .any(|v| v.eq_ignore_ascii_case(value))
    }

    /// Selects an OS, or deselects it when already selected.
    pub fn toggle_os(&mut self, os: Os) {
        if !self.os.remove(&os) {
            self.os.insert(os);
        }
    }

    /// The selected values of one facet.
    pub fn selected(&self, facet: Facet) -> &BTreeSet<String> {
        match facet {
            Facet::Flag => &self.flags,
            Facet::Tag => &self.tags,
            Facet::Gamemode => &self.gamemodes,
            Facet::Resolution => &self.resolutions,
        }
    }

    fn selected_mut(&mut self, facet: Facet) -> &mut BTreeSet<String> {
        match facet {
            Facet::Flag => &mut self.flags,
            Facet::Tag => &mut self.tags,
            Facet::Gamemode => &mut self.gamemodes,
            Facet::Resolution => &mut self.resolutions,
        }
    }

    /// v5's `clearFilters`: everything empty, including the OS preset, and prereleases hidden.
    pub fn clear(&mut self) {
        *self = Self {
            os: BTreeSet::new(),
            ..Self::new(Os::Windows)
        };
    }
}

/// How the Curated tab orders its HUDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CuratedSort {
    Name,
    Newest,
}

/// The sort menu: the Select value, then the sort. The first is the default.
pub const CURATED_SORTS: [(&str, CuratedSort); 2] =
    [("Name", CuratedSort::Name), ("Newest", CuratedSort::Newest)];

/// The sort menu's label for `sort`, in the player's language.
pub fn sort_label(sort: CuratedSort) -> SharedString {
    match sort {
        CuratedSort::Name => tr!("hud_store.curated.sort.name"),
        CuratedSort::Newest => tr!("hud_store.curated.sort.newest"),
    }
}

/// Orders `shown`, indices into `huds`, by `sort`. Name ignores case; Newest is hud-db's
/// release date, newest first, a HUD with no readable date last. Ties go by name, then id.
pub fn sort_shown(huds: &[CuratedHud], shown: &mut [usize], sort: CuratedSort) {
    let by_name = |hud: &CuratedHud| (hud.name.to_lowercase(), hud.hud_id.clone());
    match sort {
        CuratedSort::Name => shown.sort_by_cached_key(|&ix| by_name(&huds[ix])),
        // No date orders below every date, so reversed it lands after the oldest HUD.
        CuratedSort::Newest => shown.sort_by_cached_key(|&ix| {
            let hud = &huds[ix];
            let released = hud
                .release_date
                .as_deref()
                .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok());
            (Reverse(released), by_name(hud))
        }),
    }
}

/// Every value of a facet across the HUDs, one per spelling ignoring case, sorted. Each is
/// named by its commonest spelling, a tie going to the lowercase one.
pub fn facets(huds: &[CuratedHud], facet: Facet) -> Vec<String> {
    let mut spellings: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
    for value in huds.iter().flat_map(|h| h.values(facet)) {
        let counts = spellings.entry(value.to_ascii_lowercase()).or_default();
        *counts.entry(value.as_str()).or_default() += 1;
    }
    spellings
        .into_values()
        .filter_map(|counts| {
            // Uppercase sorts first, so the last of the commonest is the lowercase one.
            let top = counts.values().copied().max()?;
            let (name, _) = counts.into_iter().rev().find(|(_, n)| *n == top)?;
            Some(name.to_owned())
        })
        .collect()
}

/// The count line: "{shown} of {total} HUDs".
pub fn count_label(shown: usize, total: usize) -> String {
    crate::store_grid::count_text(StoreKind::CuratedHuds, shown, total).to_string()
}
