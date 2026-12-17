//! Reading what is installed now, and saving it as a profile.

use crate::common;

use common::{
    FLAT_ADDON as FLAT, LibraryEnv, PYRO_ADDON as PYRO, builtin_catalog, crosshair_env, gb,
    import_addon_as as addon, import_hud_as, import_png_as, import_wav_as, library_env,
    place_mastercomfig, set_mastercomfig_state, vpk_bytes, write_file,
};
use tf2tools_core::{
    CrosshairRef, Preset, ProfileCrosshairRef, ProfileItem, Provenance, SlotMode, SoundKind,
};

fn outside(env: &LibraryEnv) {
    place_mastercomfig(env, None);
}

fn managed(env: &LibraryEnv, preset: &str) {
    place_mastercomfig(env, Some(preset));
}

#[test]
fn the_current_setup_reads_the_installed_items() {
    let env = library_env();
    let hud = import_hud_as(&env, "budhud", gb(42));
    let hit = import_wav_as(&env, "Ding", Provenance::Local);
    let dot = import_png_as(&env, "Dot", Provenance::Local);
    env.lib.install_hud(hud.id(), &env.tf2).unwrap();
    env.lib
        .install_sound(hit.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    env.lib
        .assign(
            "tf_weapon_scattergun",
            &CrosshairRef::Builtin("cpma_9".into()),
        )
        .unwrap();
    env.lib
        .assign(
            "tf_weapon_rocketlauncher",
            &CrosshairRef::Library(dot.id().clone()),
        )
        .unwrap();

    let setup = env.lib.current_setup(&env.tf2).unwrap();
    let SlotMode::Set(item) = &setup.hud else {
        panic!("{:?}", setup.hud)
    };
    assert_eq!(item.folder_name(), hud.folder_name());
    assert_eq!(item.provenance(), &gb(42));
    assert_eq!(
        setup.sounds.hit.as_ref().map(ProfileItem::folder_name),
        Some(hit.folder_name())
    );
    assert_eq!(setup.sounds.kill, None);
    let refs: Vec<_> = setup
        .crosshairs
        .iter()
        .map(|c| (c.weapon_script(), c.crosshair().clone()))
        .collect();
    assert_eq!(
        refs,
        [
            (
                "tf_weapon_rocketlauncher",
                ProfileCrosshairRef::Library {
                    folder_name: dot.folder_name().to_owned()
                }
            ),
            (
                "tf_weapon_scattergun",
                ProfileCrosshairRef::Builtin("cpma_9".into())
            ),
        ]
    );
    assert_eq!(setup.graphics, SlotMode::None);
    assert!(setup.addons.is_empty());
}

#[test]
fn no_hud_is_none_and_a_hud_the_library_cannot_name_is_leave() {
    let env = library_env();
    let none = env.lib.current_setup(&env.tf2).unwrap();
    assert_eq!(none.hud, SlotMode::None);
    assert!(none.other_huds.is_empty());
    write_file(&env.tf2.custom_dir().join("foreign/info.vdf"), b"x");
    let one = env.lib.current_setup(&env.tf2).unwrap();
    assert_eq!(one.hud, SlotMode::Leave);
    assert_eq!(one.other_huds, ["foreign"]);
    // A second HUD folder is named beside it, sorted.
    write_file(&env.tf2.custom_dir().join("another/info.vdf"), b"x");
    let two = env.lib.current_setup(&env.tf2).unwrap();
    assert_eq!(two.hud, SlotMode::Leave);
    assert_eq!(two.other_huds, ["another", "foreign"]);
}

#[test]
fn graphics_is_the_managed_choices_or_leave_for_an_outside_install() {
    let env = library_env();
    outside(&env);
    assert_eq!(
        env.lib.current_setup(&env.tf2).unwrap().graphics,
        SlotMode::Leave
    );
    set_mastercomfig_state(&env.dir, "9.100.1", "high");
    let setup = env.lib.current_setup(&env.tf2).unwrap();
    let SlotMode::Set(graphics) = &setup.graphics else {
        panic!("{:?}", setup.graphics)
    };
    assert_eq!(graphics.choices.preset(), Preset::High);
}

#[test]
fn addons_are_the_installed_library_addons() {
    let env = library_env();
    managed(&env, "medium");
    let flat = addon(&env, FLAT);
    addon(&env, PYRO);
    env.lib.install_addon(&flat, &env.tf2).unwrap();
    assert_eq!(env.lib.current_setup(&env.tf2).unwrap().addons, [flat]);
}

#[test]
fn save_current_without_mastercomfig_takes_graphics_out_and_leaves_addons() {
    let env = library_env();
    let flat = addon(&env, FLAT);
    env.lib.install_addon(&flat, &env.tf2).unwrap();
    let p = env.lib.save_current_profile("Now", &env.tf2).unwrap();
    assert_eq!(p.hud(), &SlotMode::None);
    assert!(matches!(p.sounds(), SlotMode::Set(_)), "{:?}", p.sounds());
    assert!(
        matches!(p.crosshairs(), SlotMode::Set(_)),
        "{:?}",
        p.crosshairs()
    );
    assert_eq!(p.graphics(), &SlotMode::None);
    assert_eq!(p.addons(), &SlotMode::Leave);
}

#[test]
fn save_current_with_a_managed_mastercomfig_saves_its_choices_and_only_the_installed_addons() {
    let env = library_env();
    managed(&env, "low");
    let flat = addon(&env, FLAT);
    addon(&env, PYRO);
    env.lib.install_addon(&flat, &env.tf2).unwrap();
    let p = env.lib.save_current_profile("Now", &env.tf2).unwrap();
    let SlotMode::Set(graphics) = p.graphics() else {
        panic!("{:?}", p.graphics())
    };
    assert_eq!(graphics.choices.preset(), Preset::Low);
    let SlotMode::Set(addons) = p.addons() else {
        panic!("{:?}", p.addons())
    };
    assert_eq!(addons.on, [flat]);
    assert!(addons.only_these);
}

#[test]
fn save_current_over_an_outside_mastercomfig_leaves_graphics_and_sets_addons() {
    let env = library_env();
    outside(&env);
    let p = env.lib.save_current_profile("Now", &env.tf2).unwrap();
    assert_eq!(p.graphics(), &SlotMode::Leave);
    let SlotMode::Set(addons) = p.addons() else {
        panic!("{:?}", p.addons())
    };
    assert!(addons.on.is_empty() && addons.only_these);
}

#[test]
fn an_unmanaged_hud_is_leave_in_the_setup_and_in_a_saved_profile() {
    let env = library_env();
    write_file(&env.tf2.custom_dir().join("foreign/info.vdf"), b"x");
    assert_eq!(
        env.lib.current_setup(&env.tf2).unwrap().hud,
        SlotMode::Leave
    );
    let p = env.lib.save_current_profile("Mine", &env.tf2).unwrap();
    assert_eq!(p.hud(), &SlotMode::Leave);
}

#[test]
fn unmanaged_sounds_and_crosshairs_are_flagged_and_saved_as_leave() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    let hit = import_wav_as(&env, "Ding", Provenance::Local);
    env.lib
        .install_sound(hit.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    let setup = env.lib.current_setup(&env.tf2).unwrap();
    assert!(!setup.unmanaged_sounds && !setup.unmanaged_crosshairs);

    // One managed sound beside a foreign one still leaves the whole Sounds slot alone.
    write_file(&custom.join("tf2tools-killsound.vpk"), b"not ours");
    write_file(
        &custom.join("tf2tools-crosshairs/scripts/tf_weapon_scattergun.txt"),
        b"not ours",
    );
    let setup = env.lib.current_setup(&env.tf2).unwrap();
    assert!(setup.unmanaged_sounds && setup.unmanaged_crosshairs);
    let p = env.lib.save_current_profile("Mine", &env.tf2).unwrap();
    assert_eq!(p.sounds(), &SlotMode::Leave);
    assert_eq!(p.crosshairs(), &SlotMode::Leave);
}

#[test]
fn applying_a_fresh_profile_over_unmanaged_items_changes_nothing() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    let files = [
        custom.join("foreign/info.vdf"),
        custom.join("tf2tools-sounds/sound/ui/hitsound.wav"),
        custom.join("tf2tools-killsound.vpk"),
        custom.join("tf2tools-crosshairs/scripts/tf_weapon_scattergun.txt"),
    ];
    for file in &files {
        write_file(file, b"not ours");
    }
    let p = env.lib.save_current_profile("Mine", &env.tf2).unwrap();
    env.lib
        .apply_profile(p.id(), &env.tf2, &builtin_catalog(), false)
        .unwrap();
    for file in &files {
        assert_eq!(
            std::fs::read(file).unwrap(),
            b"not ours",
            "{}",
            file.display()
        );
    }
}

#[test]
fn crosshairs_taken_out_of_tf2_are_flagged_and_a_fresh_profile_leaves_them() {
    let env = crosshair_env();
    let catalog = builtin_catalog();
    let managed = env.tf2.custom_dir().join("tf2tools-crosshairs");
    env.lib
        .assign(
            "tf_weapon_scattergun",
            &CrosshairRef::Builtin("cpma_9".into()),
        )
        .unwrap();
    env.lib.apply_crosshairs(&env.tf2, &catalog).unwrap();
    let setup = env.lib.current_setup(&env.tf2).unwrap();
    assert!(!setup.crosshairs_out_of_game);

    // Remove from TF2 keeps the assignments in the library but nothing in the game.
    env.lib.remove_crosshairs(&env.tf2).unwrap();
    let setup = env.lib.current_setup(&env.tf2).unwrap();
    assert!(setup.crosshairs_out_of_game && !setup.unmanaged_crosshairs);
    assert_eq!(setup.crosshairs.len(), 1);
    let p = env.lib.save_current_profile("Mine", &env.tf2).unwrap();
    assert_eq!(p.crosshairs(), &SlotMode::Leave);
    env.lib
        .apply_profile(p.id(), &env.tf2, &catalog, false)
        .unwrap();
    assert!(!managed.exists(), "the profile put the crosshairs back");
}

fn raw_addon(env: &LibraryEnv, file: &str) {
    write_file(
        &env.tf2.custom_dir().join(file),
        &vpk_bytes(&[("cfg/addons/x.cfg", file.as_bytes())]),
    );
}

#[test]
fn the_current_setup_adopts_installed_addons_into_an_empty_library() {
    let env = library_env();
    managed(&env, "low");
    raw_addon(&env, FLAT);
    raw_addon(&env, PYRO);
    let setup = env.lib.current_setup(&env.tf2).unwrap();
    let names: Vec<&str> = setup.addons.iter().map(|a| a.as_str()).collect();
    assert_eq!(names, [FLAT, PYRO]);
    assert_eq!(env.lib.list_addons(None).unwrap().len(), 2);
}

#[test]
fn save_current_before_the_addons_page_keeps_the_installed_addons_on() {
    let env = library_env();
    managed(&env, "low");
    raw_addon(&env, FLAT);
    raw_addon(&env, PYRO);
    let p = env.lib.save_current_profile("Now", &env.tf2).unwrap();
    let SlotMode::Set(addons) = p.addons() else {
        panic!("{:?}", p.addons())
    };
    let on: Vec<&str> = addons.on.iter().map(|a| a.as_str()).collect();
    assert_eq!(on, [FLAT, PYRO]);
    assert!(addons.only_these);
}
