//! Writing the player's module choices to tf/cfg/overrides/modules.cfg and saving them.

use crate::common;

use ForeignModules::{Import, Refuse};
use common::{
    StoreEnv, mastercomfig_base, module_catalog, set_mastercomfig_state, sql, store_env, tree,
    write_file,
};
use tempfile::TempDir;
use tf2tools_core::{
    AppliedModules, ApplyModulesError, Choices, ForeignModules, ModuleChoice, Preset, Tf2Install,
};

const HEADER: &str = "// Written by TF2Tools; changes here are replaced\n";

fn value(v: &str) -> ModuleChoice {
    ModuleChoice::Value(v.to_owned())
}

/// A TF2 tree with mastercomfig's base in tf/custom, managed by TF2Tools on `preset`.
fn managed_game(env: &StoreEnv, preset: &str) -> (TempDir, Tf2Install) {
    let (tmp, game) = common::temp_tf2_tree();
    let tf2 = Tf2Install::from_path(&game).unwrap();
    write_file(
        &tf2.custom_dir().join("mastercomfig-base.vpk"),
        &mastercomfig_base("9.100.1"),
    );
    set_mastercomfig_state(&env.dir, "9.100.1", preset);
    (tmp, tf2)
}

fn modules_cfg(tf2: &Tf2Install) -> String {
    std::fs::read_to_string(tf2.tf_dir().join("cfg/overrides/modules.cfg")).unwrap()
}

async fn apply(
    env: &StoreEnv,
    tf2: &Tf2Install,
    choices: &Choices,
    foreign: ForeignModules,
) -> Result<AppliedModules, ApplyModulesError> {
    env.client
        .apply_mastercomfig_modules(tf2, &module_catalog(), choices, foreign)
        .await
}

fn medium_choices() -> Choices {
    let catalog = module_catalog();
    let mut choices = Choices::new(Preset::Medium);
    choices.set(&catalog, "hud_avatars", value("friends"));
    choices.set(&catalog, "fpscap", value("120"));
    choices.set(&catalog, "lod", ModuleChoice::NotSet);
    choices
}

#[tokio::test]
async fn choices_are_written_in_catalog_order_and_saved() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let choices = medium_choices();
    assert!(
        apply(&env, &tf2, &choices, Refuse)
            .await
            .unwrap()
            .dropped()
            .is_empty()
    );
    assert_eq!(
        modules_cfg(&tf2),
        format!("{HEADER}alias lod\nfpscap=120\nhud_avatars=friends\n")
    );
    assert_eq!(env.lib.mastercomfig_choices().unwrap(), Some(choices));
    let saved: String = sql(&env.dir)
        .query_row("SELECT modules FROM mastercomfig_state", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        saved,
        r#"{"fpscap":"120","hud_avatars":"friends","lod":null}"#
    );
}

#[tokio::test]
async fn a_file_tf2tools_wrote_is_replaced_and_no_choices_leave_only_the_first_line() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let overrides = tf2.tf_dir().join("cfg/overrides");
    write_file(
        &overrides.join("modules.cfg"),
        b"// Written by TF2Tools; changes here are replaced\r\nfpscap=60\r\n",
    );
    apply(&env, &tf2, &medium_choices(), Refuse).await.unwrap();
    apply(&env, &tf2, &Choices::new(Preset::Medium), Refuse)
        .await
        .unwrap();
    assert_eq!(modules_cfg(&tf2), HEADER);
    assert_eq!(
        tree(&overrides),
        ["modules.cfg"],
        "our own file gets no backup"
    );
    assert!(
        env.lib
            .mastercomfig_choices()
            .unwrap()
            .unwrap()
            .modules()
            .is_empty()
    );
}

#[tokio::test]
async fn a_setting_the_catalog_lacks_is_dropped_and_named() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let catalog = module_catalog();
    let mut choices = Choices::new(Preset::Medium);
    choices.set(&catalog, "gone", value("on"));
    choices.set(&catalog, "fpscap", value("60"));
    assert_eq!(
        apply(&env, &tf2, &choices, Refuse).await.unwrap().dropped(),
        ["gone"]
    );
    assert_eq!(modules_cfg(&tf2), format!("{HEADER}fpscap=60\n"));
    assert_eq!(
        env.lib.mastercomfig_choices().unwrap().unwrap().get("gone"),
        None
    );
}

#[tokio::test]
async fn a_foreign_modules_cfg_is_refused_then_kept_as_numbered_backups() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let overrides = tf2.tf_dir().join("cfg/overrides");
    write_file(&overrides.join("modules.cfg"), b"fpscap=60\n");
    write_file(&overrides.join("autoexec.cfg"), b"echo mine\n");
    write_file(&overrides.join("setup_hook.cfg"), b"echo hook\n");
    let choices = medium_choices();
    let err = apply(&env, &tf2, &choices, Refuse).await.unwrap_err();
    assert!(
        matches!(err, ApplyModulesError::ForeignModulesCfg { .. }),
        "{err:?}"
    );
    assert_eq!(modules_cfg(&tf2), "fpscap=60\n");
    assert!(
        env.lib
            .mastercomfig_choices()
            .unwrap()
            .unwrap()
            .modules()
            .is_empty(),
        "nothing saved"
    );

    apply(&env, &tf2, &choices, Import).await.unwrap();
    assert!(modules_cfg(&tf2).starts_with(HEADER));
    for (n, mine) in [(1, "fpscap=30\n"), (2, "fpscap=75\n")] {
        write_file(&overrides.join("modules.cfg"), mine.as_bytes());
        apply(&env, &tf2, &choices, Import).await.unwrap();
        let backup = overrides.join(format!("modules.cfg.bak.{n}"));
        assert_eq!(std::fs::read_to_string(backup).unwrap(), mine);
    }
    let first = std::fs::read_to_string(overrides.join("modules.cfg.bak")).unwrap();
    assert_eq!(first, "fpscap=60\n");
    assert_eq!(
        tree(&overrides),
        [
            "autoexec.cfg",
            "modules.cfg",
            "modules.cfg.bak",
            "modules.cfg.bak.1",
            "modules.cfg.bak.2",
            "setup_hook.cfg"
        ]
    );
    assert_eq!(
        std::fs::read_to_string(overrides.join("autoexec.cfg")).unwrap(),
        "echo mine\n"
    );
    assert_eq!(
        std::fs::read_to_string(overrides.join("setup_hook.cfg")).unwrap(),
        "echo hook\n"
    );
}

#[tokio::test]
async fn an_install_tf2tools_does_not_manage_is_refused() {
    let env = store_env().await;
    let (_game, game) = common::temp_tf2_tree();
    let tf2 = Tf2Install::from_path(&game).unwrap();
    write_file(
        &tf2.custom_dir().join("mastercomfig-base.vpk"),
        &mastercomfig_base("9.100.1"),
    );
    let err = apply(&env, &tf2, &medium_choices(), Refuse)
        .await
        .unwrap_err();
    assert!(matches!(err, ApplyModulesError::NotManaged), "{err:?}");
    assert!(!tf2.tf_dir().join("cfg").exists());
    assert_eq!(env.lib.mastercomfig_choices().unwrap(), None);
}

#[tokio::test]
async fn choices_survive_a_preset_switch_even_when_they_now_match_it() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let catalog = module_catalog();
    let mut choices = Choices::new(Preset::Medium);
    choices.set(&catalog, "lod", value("high"));
    apply(&env, &tf2, &choices, Refuse).await.unwrap();
    env.lib.apply_preset(&tf2, Preset::High).unwrap();
    let saved = env.lib.mastercomfig_choices().unwrap().unwrap();
    assert_eq!(saved.preset(), Preset::High);
    assert_eq!(saved.get("lod"), Some(&value("high")));
    assert_eq!(modules_cfg(&tf2), format!("{HEADER}lod=high\n"));
}

#[test]
fn a_preset_switch_keeps_every_module_choice() {
    let choices = medium_choices();
    let high = choices.with_preset(Preset::High);
    assert_eq!(high.preset(), Preset::High);
    assert_eq!(high.modules(), choices.modules());
    assert_eq!(
        choices.preset(),
        Preset::Medium,
        "the original is untouched"
    );
    let back = high.with_preset(Preset::Medium);
    assert_eq!(back, choices);
}

#[tokio::test]
async fn after_take_over_one_change_keeps_every_imported_setting() {
    let env = store_env().await;
    let (_game, tf2) = common::temp_tf2_tree();
    let tf2 = Tf2Install::from_path(&tf2).unwrap();
    write_file(
        &tf2.custom_dir().join("mastercomfig-base.vpk"),
        &mastercomfig_base("9.100.1"),
    );
    let overrides = tf2.tf_dir().join("cfg/overrides");
    write_file(
        &overrides.join("modules.cfg"),
        b"lod=low\nhud_avatars=off\nphong=off\n",
    );
    env.lib.take_over_mastercomfig(&tf2, None).unwrap();
    let mut choices = env.lib.mastercomfig_choices().unwrap().unwrap();
    choices.set(&module_catalog(), "fpscap", value("144"));
    assert!(
        apply(&env, &tf2, &choices, Refuse)
            .await
            .unwrap()
            .dropped()
            .is_empty(),
        "the imported file is no longer foreign"
    );
    assert_eq!(
        modules_cfg(&tf2),
        format!("{HEADER}lod=low\nphong=off\nfpscap=144\nhud_avatars=off\n")
    );
    assert_eq!(tree(&overrides), ["modules.cfg", "modules.cfg.bak"]);
}

#[tokio::test]
async fn importing_a_foreign_file_lets_it_beat_saved_choices_and_the_new_edit_beat_both() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let catalog = module_catalog();
    let mut saved = Choices::new(Preset::Medium);
    saved.set(&catalog, "fpscap", value("120"));
    saved.set(&catalog, "lod", value("high"));
    saved.set(&catalog, "hud_avatars", value("friends"));
    saved.set(&catalog, "motion_blur", value("high"));
    apply(&env, &tf2, &saved, Refuse).await.unwrap();

    let overrides = tf2.tf_dir().join("cfg/overrides");
    let mine = "fpscap=60\nlod=low\nphong=off\nmotion_blur=low\ndecals=shiny\n";
    let mine = format!("{mine}exec=x\nalias +jump\nbind w +jump\n// a note\n");
    write_file(&overrides.join("modules.cfg"), mine.as_bytes());

    // The edit: fpscap to 144, hud_avatars to off and motion_blur back to the preset.
    let mut edited = saved.clone();
    edited.set(&catalog, "fpscap", value("144"));
    edited.set(&catalog, "hud_avatars", value("off"));
    edited.reset("motion_blur");
    let applied = apply(&env, &tf2, &edited, Import).await.unwrap();

    assert_eq!(
        modules_cfg(&tf2),
        format!("{HEADER}lod=low\nphong=off\nfpscap=144\nhud_avatars=off\n")
    );
    assert_eq!(
        applied.unread(),
        ["decals=shiny", "exec=x", "alias +jump", "bind w +jump"]
    );
    assert!(applied.dropped().is_empty());
    let now = env.lib.mastercomfig_choices().unwrap().unwrap();
    assert_eq!(now.get("lod"), Some(&value("low")));
    assert_eq!(now.get("phong"), Some(&value("off")));
    assert_eq!(now.get("fpscap"), Some(&value("144")));
    assert_eq!(now.get("motion_blur"), None);
    assert_eq!(
        std::fs::read_to_string(overrides.join("modules.cfg.bak")).unwrap(),
        mine,
        "the player's file is kept byte for byte"
    );
}

#[tokio::test]
async fn importing_writes_no_line_outside_the_catalog() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let overrides = tf2.tf_dir().join("cfg/overrides");
    write_file(
        &overrides.join("modules.cfg"),
        b"exec=x\nalias lod\ngone=on\nalias +jump\n",
    );
    let applied = apply(&env, &tf2, &Choices::new(Preset::Medium), Import)
        .await
        .unwrap();
    assert_eq!(modules_cfg(&tf2), format!("{HEADER}alias lod\n"));
    assert_eq!(applied.unread(), ["exec=x", "gone=on", "alias +jump"]);
}

/// Writes `text` as `name` beside modules.cfg.
fn write_overrides(tf2: &Tf2Install, name: &str, text: &str) -> std::path::PathBuf {
    write_file(
        &tf2.tf_dir().join("cfg/overrides").join(name),
        text.as_bytes(),
    )
}

#[tokio::test]
async fn the_newest_backup_is_offered_with_what_it_cannot_read() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let catalog = module_catalog();
    write_overrides(&tf2, "modules.cfg.bak", "fpscap=30\n");
    write_overrides(&tf2, "modules.cfg.bak.2", "lod=low\nalias +jump\nexec=x\n");
    write_overrides(
        &tf2,
        "modules.cfg.bak.10",
        "fpscap=60\nlod=low\nbind x y\nexec=x\n",
    );
    write_overrides(&tf2, "modules.cfg.bak.old", "fpscap=75\n");
    let saved = Choices::new(Preset::Medium);
    let backup = env.lib.modules_backup(&tf2, &catalog, &saved).unwrap();
    assert!(backup.path().ends_with("modules.cfg.bak.10"));
    assert_eq!(backup.choices().get("fpscap"), Some(&value("60")));
    assert_eq!(backup.choices().get("lod"), Some(&value("low")));
    assert_eq!(backup.choices().len(), 2);
    assert_eq!(backup.unknown(), ["exec=x", "bind x y"]);

    let merged = backup.merged_into(&medium_choices());
    assert_eq!(merged.get("fpscap"), Some(&value("60")), "the backup wins");
    assert_eq!(merged.get("lod"), Some(&value("low")));
    assert_eq!(merged.get("hud_avatars"), Some(&value("friends")));
    assert_eq!(merged.preset(), Preset::Medium);
}

#[tokio::test]
async fn a_backup_is_offered_only_while_its_settings_are_not_in_use() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let catalog = module_catalog();
    let bak = write_overrides(&tf2, "modules.cfg.bak", "fpscap=60\nexec=x\n");
    let before = std::fs::read(&bak).unwrap();
    let saved = Choices::new(Preset::Medium);
    let offer = env.lib.modules_backup(&tf2, &catalog, &saved).unwrap();
    let in_use = offer.merged_into(&saved);
    assert_eq!(env.lib.modules_backup(&tf2, &catalog, &in_use), None);

    // Different bytes are a different fingerprint; the same bytes keep theirs.
    let again = env.lib.modules_backup(&tf2, &catalog, &saved).unwrap();
    assert_eq!(again.fingerprint(), offer.fingerprint());
    write_overrides(&tf2, "modules.cfg.bak", "fpscap=60\nexec=y\n");
    let changed = env.lib.modules_backup(&tf2, &catalog, &saved).unwrap();
    assert_ne!(changed.fingerprint(), offer.fingerprint());
    assert_eq!(offer.fingerprint().len(), 64);
    write_file(&bak, &before);
    assert_eq!(
        std::fs::read(&bak).unwrap(),
        before,
        "the backup is only read"
    );
}

#[tokio::test]
async fn no_backup_is_offered_from_a_link_our_own_file_or_a_huge_one() {
    let env = store_env().await;
    let (_game, tf2) = managed_game(&env, "medium");
    let catalog = module_catalog();
    let saved = Choices::new(Preset::Medium);
    write_overrides(&tf2, "modules.cfg.bak", &format!("{HEADER}fpscap=60\n"));
    assert_eq!(env.lib.modules_backup(&tf2, &catalog, &saved), None);
    let huge = format!("fpscap=60\n{}", "// pad\n".repeat(10_000));
    write_overrides(&tf2, "modules.cfg.bak", &huge);
    assert_eq!(env.lib.modules_backup(&tf2, &catalog, &saved), None);
    write_overrides(&tf2, "modules.cfg.bak", "exec=x\n");
    assert_eq!(
        env.lib.modules_backup(&tf2, &catalog, &saved),
        None,
        "nothing it can read"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_linked_backup_or_folder_is_never_read() {
    for linked_dir in [false, true] {
        let env = store_env().await;
        let (game, tf2) = managed_game(&env, "medium");
        let outside = game.path().join("outside");
        write_file(&outside.join("modules.cfg.bak.5"), b"fpscap=60\n");
        let overrides = tf2.tf_dir().join("cfg/overrides");
        if linked_dir {
            std::fs::create_dir_all(overrides.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&outside, &overrides).unwrap();
        } else {
            write_file(&overrides.join("modules.cfg.bak"), b"lod=low\n");
            std::os::unix::fs::symlink(
                outside.join("modules.cfg.bak.5"),
                overrides.join("modules.cfg.bak.5"),
            )
            .unwrap();
        }
        let saved = Choices::new(Preset::Medium);
        let offer = env.lib.modules_backup(&tf2, &module_catalog(), &saved);
        match linked_dir {
            true => assert_eq!(offer, None),
            false => {
                let offer = offer.unwrap();
                assert!(
                    offer.path().ends_with("modules.cfg.bak"),
                    "the link is skipped"
                );
                assert_eq!(offer.choices().get("lod"), Some(&value("low")));
            }
        }
    }
}
