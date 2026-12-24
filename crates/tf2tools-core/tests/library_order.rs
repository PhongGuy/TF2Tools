//! The library lists sort by name whatever its case, and always the same way.

use crate::common;

use common::{library_env, sql};
use tf2tools_core::ProfileDraft;

// Added out of order, with two names that differ only in case and two that are the same.
const ADDED: [&str; 6] = ["Quake Hit", "beep", "Alpha", "Beep", "alpha 2", "Quake Hit"];
const LISTED: [&str; 6] = ["Alpha", "alpha 2", "Beep", "beep", "Quake Hit", "Quake Hit"];

#[test]
fn library_lists_ignore_case_and_keep_equal_names_in_the_order_added() {
    let env = library_env();
    let db = sql(&env.dir);
    for (ix, name) in ADDED.iter().enumerate() {
        // Ids fall as rows are added, so an order by id would show.
        let (id, folder) = (format!("id-{}", 9 - ix), format!("folder-{ix}"));
        for insert in [
            "INSERT INTO library_huds (id, folder_name, name, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'x', 'x')",
            "INSERT INTO library_sounds (id, folder_name, name, original_filename, created_at)
                 VALUES (?1, ?2, ?3, 'a.wav', 'x')",
            "INSERT INTO library_crosshairs (id, folder_name, name, source_type, created_at)
                 VALUES (?1, ?2, ?3, 'png', 'x')",
        ] {
            db.execute(insert, [id.as_str(), &folder, name]).unwrap();
        }
    }
    let huds = env.lib.list_huds().unwrap();
    let sounds = env.lib.list_sounds().unwrap();
    let crosshairs = env.lib.list_crosshairs().unwrap();
    assert_eq!(huds.iter().map(|h| h.name()).collect::<Vec<_>>(), LISTED);
    assert_eq!(sounds.iter().map(|s| s.name()).collect::<Vec<_>>(), LISTED);
    assert_eq!(
        crosshairs.iter().map(|c| c.name()).collect::<Vec<_>>(),
        LISTED
    );
    let twins: Vec<_> = sounds[4..].iter().map(|s| s.folder_name()).collect();
    assert_eq!(twins, ["folder-0", "folder-5"]);
}

#[test]
fn addons_ignore_case_too() {
    let env = library_env();
    for (ix, name) in ["Quake", "beep", "Alpha"].iter().enumerate() {
        sql(&env.dir)
            .execute(
                "INSERT INTO library_addons
                     (asset_name, display_name, installed_tag, created_at, updated_at)
                     VALUES (?1, ?2, 'v1', 'x', 'x')",
                [&format!("mastercomfig-addon-{ix}.vpk"), *name],
            )
            .unwrap();
    }
    let addons = env.lib.list_addons(None).unwrap();
    let names: Vec<_> = addons.iter().map(|a| a.display_name()).collect();
    assert_eq!(names, ["Alpha", "beep", "Quake"]);
}

#[test]
fn profiles_ignore_case_too() {
    let env = library_env();
    for name in ["Quake", "beep", "Alpha"] {
        env.lib.create_profile(&ProfileDraft::new(name)).unwrap();
    }
    let profiles = env.lib.profiles().unwrap();
    let names: Vec<_> = profiles.iter().map(|p| p.name()).collect();
    assert_eq!(names, ["Alpha", "beep", "Quake"]);
}
