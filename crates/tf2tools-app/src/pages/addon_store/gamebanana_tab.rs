//! Pieces the GameBanana add-on tabs share: each section's search placeholder and the
//! subcategory and weapon Select rows.

use gpui_kit::component::select::SelectItem;
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, TestSupportExt as _, Window, div,
};
use tf2tools_core::{AddonCategory, AddonSection};

use crate::i18n::tr;
use crate::ids;

/// The search box's placeholder for `section`, naming it as its tab does ("Search GUIs..."),
/// in the player's language.
pub fn search_placeholder(section: AddonSection) -> SharedString {
    match section.key() {
        "skins" => tr!("addon_store.search.skins"),
        "effects" => tr!("addon_store.search.effects"),
        "guis" => tr!("addon_store.search.guis"),
        "textures" => tr!("addon_store.search.textures"),
        "gamefiles" => tr!("addon_store.search.gamefiles"),
        "maps" => tr!("maps.search"),
        _ => tr!("addon_store.search.items"),
    }
}

/// A subcategory Select row; `None` is the "All" row that lists the whole parent.
#[derive(Debug, Clone)]
pub struct CategoryOption {
    value: Option<u32>,
    title: SharedString,
    id: ElementId,
}

impl CategoryOption {
    /// A row titled `title` for `value`, keyed under `select` by its id ("all" for None).
    pub fn new(select: &str, value: Option<u32>, title: impl Into<SharedString>) -> Self {
        CategoryOption {
            value,
            title: title.into(),
            id: ids::select_option(select, &value.map_or("all".into(), |i| i.to_string())),
        }
    }

    // "All" first, titled `all`, then `children`.
    fn rows(select: &str, all: SharedString, children: &[AddonCategory]) -> Vec<CategoryOption> {
        std::iter::once(Self::new(select, None, all))
            .chain(
                children
                    .iter()
                    .map(|c| Self::new(select, Some(c.id()), c.name().to_owned())),
            )
            .collect()
    }
}

// Kit rows carry no test id, so each row draws its own for headless clicks and the pilot.
impl SelectItem for CategoryOption {
    type Value = Option<u32>;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(self.id.clone())
            .aria_label(self.title.clone())
            .test_support()
            .child(self.title.clone())
    }

    fn value(&self) -> &Option<u32> {
        &self.value
    }
}

// The subcategory Select's rows: "All" in the current language, then `children`.
pub(crate) fn category_rows(children: &[AddonCategory]) -> Vec<CategoryOption> {
    CategoryOption::rows(
        ids::ADDON_CATEGORY,
        tr!("addon_store.category.all"),
        children,
    )
}

// The weapon Select's rows: "All weapons" in the current language, then `children`.
pub(crate) fn weapon_rows(children: &[AddonCategory]) -> Vec<CategoryOption> {
    CategoryOption::rows(
        ids::ADDON_WEAPON,
        tr!("addon_store.category.all_weapons"),
        children,
    )
}
