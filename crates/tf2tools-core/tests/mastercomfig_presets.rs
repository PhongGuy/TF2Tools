//! Picking a preset, taking over a hand install, and writing back cleared files.

use crate::common;

use std::fs;

use common::{LibraryEnv, library_env, mastercomfig_base, set_mastercomfig_state, write_file};
use tf2tools_core::{ApplyPresetError, MastercomfigStatus, ModuleChoice, Preset, TakeOverError};

const BASE: &str = "mastercomfig-base.vpk";
const HOOK: &str = "comfig-custom/cfg/app/setup_hook.cfg";
const ADDONS_CFG: &str = "comfig-custom/cfg/app/addons.cfg";
const MODULES: &str = "cfg/overrides/modules.cfg";
const HEADER: &str = "// Written by TF2Tools; changes here are replaced\n";

fn hook(env: &LibraryEnv) -> Option<String> {
    fs::read_to_string(env.tf2.custom_dir().join(HOOK)).ok()
}

fn managed(env: &LibraryEnv, preset: &str) {
    write_file(
        &env.tf2.custom_dir().join(BASE),
        &mastercomfig_base("9.100.1"),
    );
    set_mastercomfig_state(&env.dir, "9.100.1", preset);
}

fn status_of(version: &str, preset: Preset) -> MastercomfigStatus {
    MastercomfigStatus::Managed {
        version: version.to_owned(),
        preset,
    }
}

#[test]
fn apply_preset_writes_setup_hook_and_saves_the_choice() {
    let env = library_env();
    managed(&env, "medium");
    env.lib.apply_preset(&env.tf2, Preset::Ultra).unwrap();
    assert_eq!(hook(&env).as_deref(), Some("preset=ultra\n"));
    assert_eq!(
        env.lib.mastercomfig_status(&env.tf2).unwrap(),
        status_of("9.100.1", Preset::Ultra)
    );
}

#[test]
fn apply_preset_refuses_an_install_tf2tools_does_not_manage() {
    let env = library_env();
    write_file(
        &env.tf2.custom_dir().join(BASE),
        &mastercomfig_base("9.100.1"),
    );
    let err = env.lib.apply_preset(&env.tf2, Preset::High).unwrap_err();
    assert!(matches!(err, ApplyPresetError::NotManaged), "{err:?}");
    assert_eq!(hook(&env), None);
}

#[test]
fn take_over_records_the_vpk_version_and_the_existing_preset() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    write_file(&custom.join(BASE), &mastercomfig_base("9.99.0"));
    write_file(&custom.join(HOOK), b"// comfig-app\npreset=low\n");
    let autoexec = write_file(
        &custom.join("comfig-custom/cfg/app/autoexec.cfg"),
        b"echo app\n",
    );
    let taken = env.lib.take_over_mastercomfig(&env.tf2, None).unwrap();
    let status = taken.status().clone();
    assert_eq!(status, status_of("9.99.0", Preset::Low));
    assert!(taken.unrecognised_lines().is_empty());
    assert_eq!(env.lib.mastercomfig_status(&env.tf2).unwrap(), status);
    assert!(
        !env.tf2.tf_dir().join(MODULES).exists(),
        "without a modules.cfg none is written"
    );
    assert!(
        env.lib
            .mastercomfig_choices()
            .unwrap()
            .unwrap()
            .modules()
            .is_empty()
    );
    assert_eq!(hook(&env).as_deref(), Some("// comfig-app\npreset=low\n"));
    assert!(
        autoexec.is_file(),
        "take over leaves every file where it is"
    );
    let again = env.lib.take_over_mastercomfig(&env.tf2, None).unwrap_err();
    assert!(matches!(again, TakeOverError::AlreadyManaged), "{again:?}");
}

#[test]
fn take_over_defaults_to_medium_and_an_unreadable_version_is_unknown() {
    let env = library_env();
    write_file(&env.tf2.custom_dir().join(BASE), b"not a vpk");
    let taken = env.lib.take_over_mastercomfig(&env.tf2, None).unwrap();
    assert_eq!(taken.status(), &status_of("unknown", Preset::Medium));
}

#[test]
fn take_over_needs_the_base_vpk() {
    let env = library_env();
    let err = env.lib.take_over_mastercomfig(&env.tf2, None).unwrap_err();
    assert!(matches!(err, TakeOverError::NotInstalled), "{err:?}");
}

fn value(v: &str) -> ModuleChoice {
    ModuleChoice::Value(v.to_owned())
}

fn hand_install(env: &LibraryEnv) {
    write_file(
        &env.tf2.custom_dir().join(BASE),
        &mastercomfig_base("9.100.1"),
    );
}

#[test]
fn take_over_imports_the_players_modules_cfg_and_marks_it_as_ours() {
    let env = library_env();
    hand_install(&env);
    let original =
        "lod=low\r\n\nphong=off // shiny\nalias motion_blur\nhud_avatars=friends\nlod=medium\n";
    let modules = write_file(&env.tf2.tf_dir().join(MODULES), original.as_bytes());
    let taken = env.lib.take_over_mastercomfig(&env.tf2, None).unwrap();
    assert!(taken.unrecognised_lines().is_empty());
    let choices = env.lib.mastercomfig_choices().unwrap().unwrap();
    assert_eq!(choices.preset(), Preset::Medium);
    assert_eq!(
        choices.get("lod"),
        Some(&value("medium")),
        "the last line wins"
    );
    assert_eq!(choices.get("phong"), Some(&value("off")));
    assert_eq!(choices.get("hud_avatars"), Some(&value("friends")));
    assert_eq!(choices.get("motion_blur"), Some(&ModuleChoice::NotSet));
    assert_eq!(choices.modules().len(), 4);
    assert_eq!(
        fs::read_to_string(&modules).unwrap(),
        format!("{HEADER}lod=medium\nphong=off\nalias motion_blur\nhud_avatars=friends\n")
    );
    let backup = env.tf2.tf_dir().join("cfg/overrides/modules.cfg.bak");
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
}

#[test]
fn take_over_names_the_lines_it_cannot_carry_and_keeps_them_in_the_backup() {
    let env = library_env();
    hand_install(&env);
    let original = "// my settings\nlod=low\nexec mine\nwater=low\nbandwidth=2.5Mbps\nlod = high\n";
    let modules = write_file(&env.tf2.tf_dir().join(MODULES), original.as_bytes());
    let taken = env.lib.take_over_mastercomfig(&env.tf2, None).unwrap();
    assert_eq!(taken.unrecognised_lines(), ["exec mine", "lod = high"]);
    assert_eq!(taken.imported(), 3, "lod, water and bandwidth");
    let choices = env.lib.mastercomfig_choices().unwrap().unwrap();
    assert_eq!(choices.get("lod"), Some(&value("low")));
    assert_eq!(choices.get("water"), Some(&value("low")));
    assert_eq!(choices.get("bandwidth"), Some(&value("2.5Mbps")));
    assert_eq!(
        fs::read_to_string(&modules).unwrap(),
        format!("{HEADER}lod=low\nwater=low\nbandwidth=2.5Mbps\n")
    );
    let backup = env.tf2.tf_dir().join("cfg/overrides/modules.cfg.bak");
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
}

#[test]
fn take_over_reads_a_modules_cfg_tf2tools_wrote_without_a_backup() {
    let env = library_env();
    hand_install(&env);
    let ours = format!("{HEADER}fpscap=120\n");
    let modules = write_file(&env.tf2.tf_dir().join(MODULES), ours.as_bytes());
    env.lib.take_over_mastercomfig(&env.tf2, None).unwrap();
    let choices = env.lib.mastercomfig_choices().unwrap().unwrap();
    assert_eq!(choices.get("fpscap"), Some(&value("120")));
    assert_eq!(fs::read_to_string(&modules).unwrap(), ours);
    assert_eq!(
        common::tree(&env.tf2.tf_dir().join("cfg/overrides")),
        ["modules.cfg"]
    );
}

#[cfg(unix)]
#[test]
fn take_over_never_follows_a_linked_modules_cfg_or_folder() {
    for linked_dir in [false, true] {
        let env = library_env();
        hand_install(&env);
        let outside = env.tmp.path().join("outside");
        write_file(&outside.join("modules.cfg"), b"lod=low\n");
        let overrides = env.tf2.tf_dir().join("cfg/overrides");
        if linked_dir {
            fs::create_dir_all(overrides.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&outside, &overrides).unwrap();
        } else {
            fs::create_dir_all(&overrides).unwrap();
            std::os::unix::fs::symlink(outside.join("modules.cfg"), overrides.join("modules.cfg"))
                .unwrap();
        }
        let taken = env.lib.take_over_mastercomfig(&env.tf2, None).unwrap();
        assert!(taken.unrecognised_lines().is_empty());
        let choices = env.lib.mastercomfig_choices().unwrap().unwrap();
        assert!(choices.modules().is_empty(), "linked_dir={linked_dir}");
        assert_eq!(common::tree(&outside), ["modules.cfg"]);
        assert_eq!(
            fs::read_to_string(outside.join("modules.cfg")).unwrap(),
            "lod=low\n"
        );
        assert!(
            fs::symlink_metadata(overrides.join("modules.cfg"))
                .is_ok_and(|m| m.is_symlink() || linked_dir)
        );
    }
}

#[test]
fn restore_writes_back_files_another_tool_cleared() {
    let env = library_env();
    managed(&env, "high");
    write_file(
        &env.tf2
            .custom_dir()
            .join("mastercomfig-addon-flat-mouse.vpk"),
        b"a",
    );
    assert!(env.lib.restore_mastercomfig_files(&env.tf2).unwrap());
    assert_eq!(hook(&env).as_deref(), Some("preset=high\n"));
    let addons = fs::read_to_string(env.tf2.custom_dir().join(ADDONS_CFG)).unwrap();
    assert_eq!(addons, "exec addons/flat-mouse.cfg\n");
    assert!(
        !env.lib.restore_mastercomfig_files(&env.tf2).unwrap(),
        "nothing is missing the second time"
    );
}

#[test]
fn restore_leaves_an_unmanaged_game_and_an_existing_preset_file_alone() {
    let env = library_env();
    write_file(
        &env.tf2.custom_dir().join(BASE),
        &mastercomfig_base("9.100.1"),
    );
    assert!(!env.lib.restore_mastercomfig_files(&env.tf2).unwrap());
    assert_eq!(hook(&env), None);
    set_mastercomfig_state(&env.dir, "9.100.1", "high");
    write_file(&env.tf2.custom_dir().join(HOOK), b"preset=low\n");
    assert!(!env.lib.restore_mastercomfig_files(&env.tf2).unwrap());
    assert_eq!(hook(&env).as_deref(), Some("preset=low\n"));
}

#[test]
fn restore_writes_the_addon_list_even_when_mastercomfig_is_not_managed() {
    let env = library_env();
    write_file(
        &env.tf2.custom_dir().join(BASE),
        &mastercomfig_base("9.100.1"),
    );
    write_file(
        &env.tf2
            .custom_dir()
            .join("mastercomfig-addon-flat-mouse.vpk"),
        b"a",
    );
    assert!(env.lib.restore_mastercomfig_files(&env.tf2).unwrap());
    let addons = fs::read_to_string(env.tf2.custom_dir().join(ADDONS_CFG)).unwrap();
    assert_eq!(addons, "exec addons/flat-mouse.cfg\n");
    assert_eq!(
        hook(&env),
        None,
        "the preset file is only restored for a managed install"
    );
}

#[test]
fn take_over_with_a_cached_catalog_keeps_only_its_modules() {
    let env = library_env();
    hand_install(&env);
    let original = "lod=low\nalias motion_blur\nexec=x\nalias water\nphong=shiny\nalias +jump\n";
    let modules = write_file(&env.tf2.tf_dir().join(MODULES), original.as_bytes());
    let catalog = common::module_catalog();
    let taken = env
        .lib
        .take_over_mastercomfig(&env.tf2, Some(&catalog))
        .unwrap();
    assert_eq!(
        taken.unrecognised_lines(),
        ["exec=x", "alias water", "phong=shiny", "alias +jump"]
    );
    assert_eq!(taken.imported(), 2);
    assert_eq!(
        fs::read_to_string(&modules).unwrap(),
        format!("{HEADER}lod=low\nalias motion_blur\n")
    );
    let backup = env.tf2.tf_dir().join("cfg/overrides/modules.cfg.bak");
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
}

#[test]
fn take_over_without_a_catalog_never_writes_an_alias_on_a_command() {
    let env = library_env();
    hand_install(&env);
    let original = "lod=low\nalias +jump\nalias -attack\n";
    let modules = write_file(&env.tf2.tf_dir().join(MODULES), original.as_bytes());
    let taken = env.lib.take_over_mastercomfig(&env.tf2, None).unwrap();
    assert_eq!(taken.unrecognised_lines(), ["alias +jump", "alias -attack"]);
    assert_eq!(
        fs::read_to_string(&modules).unwrap(),
        format!("{HEADER}lod=low\n")
    );
}
