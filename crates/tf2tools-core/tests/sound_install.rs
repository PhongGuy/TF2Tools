//! Hitsound and killsound install into tf/custom and the installed-sound scan.

use crate::common;

use std::fs;

use common::{
    LibraryEnv, library_env, set_setting, setting, tree, vpk_bytes, wav_bytes, write_file,
};
use tf2tools_core::{
    InstallError, LibraryError, LibraryKind, Provenance, SoundEntry, SoundFormat, SoundId,
    SoundKind, inspect_wav, to_tf2_wav,
};

const UI: &str = "tf2tools-sounds/sound/ui";

fn good_wav() -> Vec<u8> {
    wav_bytes(1, 2, 44_100, 16, 8)
}

fn import_wav(env: &LibraryEnv, name: &str) -> SoundEntry {
    let src = write_file(&env.tmp.path().join(format!("in/{name}.wav")), &good_wav());
    env.lib.import_sound(&src, name, Provenance::Local).unwrap()
}

fn import_vpk(env: &LibraryEnv, name: &str) -> SoundEntry {
    let wav = good_wav();
    import_vpk_with(env, name, &[("sound/ui/hitsound.wav", wav.as_slice())])
}

fn import_vpk_with(env: &LibraryEnv, name: &str, entries: &[(&str, &[u8])]) -> SoundEntry {
    let bytes = vpk_bytes(entries);
    let src = write_file(&env.tmp.path().join(format!("in/{name}.vpk")), &bytes);
    env.lib.import_sound(&src, name, Provenance::Local).unwrap()
}

#[test]
fn installing_a_wav_fills_the_slot_and_clears_the_vpk_and_cache() {
    let env = library_env();
    let sound = import_wav(&env, "Ding");
    let custom = env.tf2.custom_dir();
    write_file(&custom.join("tf2tools-hitsound.vpk"), b"old");
    write_file(&custom.join("tf2tools-sounds/sound.cache"), b"cache");
    set_setting(&env.dir, "active_profile_id", "p1");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    assert_eq!(tree(&custom), [format!("{UI}/hitsound.wav")]);
    assert_eq!(
        fs::read(custom.join(UI).join("hitsound.wav")).unwrap(),
        good_wav()
    );
    assert_eq!(
        setting(&env.dir, "installed_hitsound_folder").as_deref(),
        Some(sound.folder_name())
    );
    assert_eq!(setting(&env.dir, "active_profile_id").as_deref(), Some(""));
}

#[test]
fn a_hitsound_vpk_installed_as_killsound_becomes_the_killsound_wav() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    let custom = env.tf2.custom_dir();
    write_file(&custom.join(UI).join("killsound.wav"), b"old");
    write_file(&custom.join("tf2tools-killsound.vpk"), b"legacy");
    env.lib
        .install_sound(sound.id(), SoundKind::Killsound, &env.tf2)
        .unwrap();
    assert_eq!(tree(&custom), [format!("{UI}/killsound.wav")]);
    assert_eq!(
        fs::read(custom.join(UI).join("killsound.wav")).unwrap(),
        good_wav()
    );
    assert_eq!(
        setting(&env.dir, "installed_killsound_folder").as_deref(),
        Some(sound.folder_name())
    );
}

#[test]
fn a_killsound_vpk_installed_as_hitsound_becomes_the_hitsound_wav() {
    let env = library_env();
    let wav = good_wav();
    let sound = import_vpk_with(&env, "Pack", &[("sound/ui/killsound.wav", wav.as_slice())]);
    let custom = env.tf2.custom_dir();
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    assert_eq!(tree(&custom), [format!("{UI}/hitsound.wav")]);
    assert_eq!(fs::read(custom.join(UI).join("hitsound.wav")).unwrap(), wav);
    assert_eq!(
        setting(&env.dir, "installed_hitsound_folder").as_deref(),
        Some(sound.folder_name())
    );
}

#[test]
fn a_vpk_with_both_wavs_installs_the_one_for_the_slot() {
    let env = library_env();
    let hit = wav_bytes(1, 2, 44_100, 16, 8);
    let kill = wav_bytes(1, 2, 44_100, 16, 16);
    let sound = import_vpk_with(
        &env,
        "Both",
        &[
            ("sound/ui/hitsound.wav", hit.as_slice()),
            ("sound/ui/killsound.wav", kill.as_slice()),
        ],
    );
    let custom = env.tf2.custom_dir();
    env.lib
        .install_sound(sound.id(), SoundKind::Killsound, &env.tf2)
        .unwrap();
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    assert_eq!(
        fs::read(custom.join(UI).join("killsound.wav")).unwrap(),
        kill
    );
    assert_eq!(fs::read(custom.join(UI).join("hitsound.wav")).unwrap(), hit);
}

#[test]
fn a_mono_wav_in_a_vpk_is_installed_as_stereo() {
    let env = library_env();
    let mono = wav_bytes(1, 1, 44_100, 16, 8);
    let sound = import_vpk_with(&env, "Mono", &[("sound/ui/hitsound.wav", mono.as_slice())]);
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    let installed = fs::read(env.tf2.custom_dir().join(UI).join("hitsound.wav")).unwrap();
    assert_eq!(installed, to_tf2_wav(&mono).unwrap().into_owned());
    assert_ne!(installed, mono);
}

#[test]
fn a_vpk_without_a_wav_fails_and_changes_nothing() {
    let env = library_env();
    let sound = import_vpk_with(&env, "Text", &[("sound/ui/readme.txt", b"hi".as_slice())]);
    let custom = env.tf2.custom_dir();
    write_file(&custom.join(UI).join("killsound.wav"), b"kept");
    set_setting(&env.dir, "installed_killsound_folder", "kept-folder");
    let err = env
        .lib
        .install_sound(sound.id(), SoundKind::Killsound, &env.tf2)
        .unwrap_err();
    assert!(
        matches!(err, InstallError::UnreadableSound { .. }),
        "{err:?}"
    );
    assert_eq!(tree(&custom), [format!("{UI}/killsound.wav")]);
    assert_eq!(
        fs::read(custom.join(UI).join("killsound.wav")).unwrap(),
        b"kept"
    );
    assert_eq!(
        setting(&env.dir, "installed_killsound_folder").as_deref(),
        Some("kept-folder")
    );
}

#[test]
fn a_vpk_entry_matches_the_slot_ignoring_case() {
    // HitSound sorts first by byte order, so only a case-blind slot match picks KillSound.
    let env = library_env();
    let hit = wav_bytes(1, 2, 44_100, 16, 8);
    let kill = wav_bytes(1, 2, 44_100, 16, 16);
    let sound = import_vpk_with(
        &env,
        "Cased",
        &[
            ("Sound/UI/HitSound.wav", hit.as_slice()),
            ("Sound/UI/KillSound.wav", kill.as_slice()),
        ],
    );
    env.lib
        .install_sound(sound.id(), SoundKind::Killsound, &env.tf2)
        .unwrap();
    assert_eq!(
        fs::read(env.tf2.custom_dir().join(UI).join("killsound.wav")).unwrap(),
        kill
    );
}

#[test]
fn a_malformed_library_vpk_fails_and_changes_nothing() {
    let env = library_env();
    let sound = import_vpk(&env, "Broken");
    let folder = env
        .dir
        .library_dir(LibraryKind::Sounds)
        .join(sound.folder_name());
    let library_vpk = fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "vpk"))
        .unwrap();
    // A VPK header whose directory tree claims far more bytes than the file holds.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x55aa_1234u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0xffff_fff0u32.to_le_bytes());
    bytes.extend_from_slice(b"\0\0\0");
    fs::write(&library_vpk, bytes).unwrap();
    let custom = env.tf2.custom_dir();
    write_file(&custom.join(UI).join("killsound.wav"), b"kept");
    set_setting(&env.dir, "installed_killsound_folder", "kept-folder");
    let err = env
        .lib
        .install_sound(sound.id(), SoundKind::Killsound, &env.tf2)
        .unwrap_err();
    assert!(
        matches!(err, InstallError::UnreadableSound { .. }),
        "{err:?}"
    );
    assert_eq!(tree(&custom), [format!("{UI}/killsound.wav")]);
    assert_eq!(
        fs::read(custom.join(UI).join("killsound.wav")).unwrap(),
        b"kept"
    );
    assert_eq!(
        setting(&env.dir, "installed_killsound_folder").as_deref(),
        Some("kept-folder")
    );
}

#[test]
fn uninstall_removes_both_forms_of_one_kind_and_clears_its_settings() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    write_file(&custom.join(UI).join("hitsound.wav"), b"w");
    write_file(&custom.join("tf2tools-hitsound.vpk"), b"v");
    write_file(&custom.join(UI).join("killsound.wav"), b"k");
    set_setting(&env.dir, "installed_hitsound_folder", "x");
    set_setting(&env.dir, "active_profile_id", "p1");
    env.lib
        .uninstall_sound(SoundKind::Hitsound, &env.tf2)
        .unwrap();
    assert_eq!(tree(&custom), [format!("{UI}/killsound.wav")]);
    assert_eq!(
        setting(&env.dir, "installed_hitsound_folder").as_deref(),
        Some("")
    );
    assert_eq!(setting(&env.dir, "active_profile_id").as_deref(), Some(""));
}

#[test]
fn installing_an_unknown_id_is_not_in_library() {
    let env = library_env();
    let err = env
        .lib
        .install_sound(&SoundId::new("nope"), SoundKind::Hitsound, &env.tf2)
        .unwrap_err();
    assert!(matches!(err, InstallError::NotInLibrary { .. }), "{err:?}");
    assert!(tree(&env.tf2.custom_dir()).is_empty());
}

#[test]
fn installed_sounds_reports_each_slot_and_foreign_sounds() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    let empty = env.lib.installed_sounds(&env.tf2).unwrap();
    for kind in [SoundKind::Hitsound, SoundKind::Killsound] {
        assert_eq!(empty.slot(kind).active(), None);
        assert_eq!(empty.slot(kind).managed(), None);
    }
    assert!(empty.conflicts().is_empty());

    let sound = import_wav(&env, "Ding");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    let scan = env.lib.installed_sounds(&env.tf2).unwrap();
    assert_eq!(
        scan.slot(SoundKind::Hitsound).active(),
        Some(SoundFormat::Wav)
    );
    assert_eq!(scan.slot(SoundKind::Hitsound).managed(), Some(sound.id()));

    write_file(&custom.join("tf2tools-hitsound.vpk"), b"v");
    write_file(&custom.join(UI).join("killsound.wav"), b"k");
    write_file(&custom.join("zpack/sound/ui/killsound.wav"), b"z");
    write_file(&custom.join("otherpack/sound/ui/hitsound.wav"), b"o");
    write_file(&custom.join("otherpack/sound/ui/killsound.wav"), b"o");
    let scan = env.lib.installed_sounds(&env.tf2).unwrap();
    let hit = scan.slot(SoundKind::Hitsound);
    assert_eq!(hit.active(), Some(SoundFormat::Vpk));
    let kill = scan.slot(SoundKind::Killsound);
    assert_eq!(kill.active(), Some(SoundFormat::Wav));
    assert_eq!(kill.managed(), None);
    let conflicts: Vec<(&str, SoundKind)> = scan
        .conflicts()
        .iter()
        .map(|c| (c.folder_name(), c.kind()))
        .collect();
    assert_eq!(
        conflicts,
        [
            ("otherpack", SoundKind::Hitsound),
            ("otherpack", SoundKind::Killsound),
            ("zpack", SoundKind::Killsound),
        ]
    );
}

#[test]
fn installed_sound_bytes_prefers_the_vpk() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    let err = env
        .lib
        .installed_sound_bytes(SoundKind::Hitsound, &env.tf2)
        .unwrap_err();
    assert!(matches!(err, LibraryError::NotFound { .. }), "{err:?}");

    let wav = wav_bytes(1, 2, 44_100, 16, 2);
    write_file(&custom.join(UI).join("hitsound.wav"), &wav);
    assert_eq!(
        env.lib
            .installed_sound_bytes(SoundKind::Hitsound, &env.tf2)
            .unwrap(),
        wav
    );

    let packed = wav_bytes(1, 2, 44_100, 16, 6);
    write_file(
        &custom.join("tf2tools-hitsound.vpk"),
        &vpk_bytes(&[("sound/ui/hitsound.wav", packed.as_slice())]),
    );
    assert_eq!(
        env.lib
            .installed_sound_bytes(SoundKind::Hitsound, &env.tf2)
            .unwrap(),
        packed
    );
}

#[test]
fn deleting_an_installed_vpk_sound_uninstalls_it() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    env.lib.delete_sound(sound.id(), Some(&env.tf2)).unwrap();
    assert!(!env.tf2.custom_dir().join("tf2tools-hitsound.vpk").exists());
    assert_eq!(
        setting(&env.dir, "installed_hitsound_folder").as_deref(),
        Some("")
    );
    assert!(env.lib.list_sounds().unwrap().is_empty());
}

#[test]
fn deleting_an_installed_vpk_sound_removes_its_sound_cache() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    let custom = env.tf2.custom_dir();
    write_file(&custom.join("tf2tools-hitsound.vpk.sound.cache"), b"cache");
    env.lib.delete_sound(sound.id(), Some(&env.tf2)).unwrap();
    assert!(tree(&custom).is_empty(), "{:?}", tree(&custom));
}

#[test]
fn deleting_an_installed_vpk_sound_removes_its_loose_wav() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    let custom = env.tf2.custom_dir();
    assert!(custom.join(UI).join("hitsound.wav").is_file());
    write_file(&custom.join("tf2tools-hitsound.vpk"), b"legacy");
    write_file(&custom.join("tf2tools-hitsound.vpk.sound.cache"), b"cache");
    env.lib.delete_sound(sound.id(), Some(&env.tf2)).unwrap();
    assert!(tree(&custom).is_empty(), "{:?}", tree(&custom));
}

#[test]
fn deleting_an_installed_wav_sound_uninstalls_it() {
    let env = library_env();
    let sound = import_wav(&env, "Ding");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    env.lib.delete_sound(sound.id(), Some(&env.tf2)).unwrap();
    assert!(!env.tf2.custom_dir().join(UI).join("hitsound.wav").exists());
    assert_eq!(
        setting(&env.dir, "installed_hitsound_folder").as_deref(),
        Some("")
    );
    let scan = env.lib.installed_sounds(&env.tf2).unwrap();
    assert_eq!(scan.slot(SoundKind::Hitsound).active(), None);
    assert!(env.lib.list_sounds().unwrap().is_empty());
}

#[test]
fn deleting_the_installed_sound_clears_the_active_profile() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    set_setting(&env.dir, "active_profile_id", "p1");
    env.lib.delete_sound(sound.id(), Some(&env.tf2)).unwrap();
    assert_eq!(setting(&env.dir, "active_profile_id").as_deref(), Some(""));
}

#[test]
fn deleting_a_sound_not_installed_keeps_the_active_profile() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    set_setting(&env.dir, "active_profile_id", "p1");
    env.lib.delete_sound(sound.id(), Some(&env.tf2)).unwrap();
    assert_eq!(
        setting(&env.dir, "active_profile_id").as_deref(),
        Some("p1")
    );
}

#[test]
fn uninstalling_a_vpk_sound_removes_its_sound_cache() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    let custom = env.tf2.custom_dir();
    write_file(&custom.join("tf2tools-hitsound.vpk.sound.cache"), b"cache");
    env.lib
        .uninstall_sound(SoundKind::Hitsound, &env.tf2)
        .unwrap();
    assert!(tree(&custom).is_empty(), "{:?}", tree(&custom));
}

#[test]
fn installing_a_wav_over_a_vpk_removes_the_vpk_sound_cache() {
    let env = library_env();
    let sound = import_wav(&env, "Ding");
    let custom = env.tf2.custom_dir();
    write_file(&custom.join("tf2tools-hitsound.vpk"), b"old");
    write_file(&custom.join("tf2tools-hitsound.vpk.sound.cache"), b"cache");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    assert_eq!(tree(&custom), [format!("{UI}/hitsound.wav")]);
}

#[test]
fn uninstalling_one_kind_keeps_the_other_kinds_cache() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    write_file(&custom.join("tf2tools-hitsound.vpk"), b"v");
    write_file(&custom.join("tf2tools-killsound.vpk"), b"k");
    write_file(&custom.join("tf2tools-killsound.vpk.sound.cache"), b"c");
    env.lib
        .uninstall_sound(SoundKind::Hitsound, &env.tf2)
        .unwrap();
    assert_eq!(
        tree(&custom),
        [
            "tf2tools-killsound.vpk",
            "tf2tools-killsound.vpk.sound.cache"
        ]
    );
}

#[test]
fn installing_a_vpk_over_a_vpk_removes_the_stale_sound_cache() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    let custom = env.tf2.custom_dir();
    write_file(&custom.join("tf2tools-hitsound.vpk"), b"old");
    write_file(&custom.join("tf2tools-hitsound.vpk.sound.cache"), b"cache");
    env.lib
        .install_sound(sound.id(), SoundKind::Hitsound, &env.tf2)
        .unwrap();
    assert_eq!(tree(&custom), [format!("{UI}/hitsound.wav")]);
}

/// The bytes of a sound's own file in its library folder.
fn library_bytes(env: &LibraryEnv, sound: &SoundEntry) -> Vec<u8> {
    let folder = env
        .dir
        .library_dir(LibraryKind::Sounds)
        .join(sound.folder_name());
    let file = fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.is_file())
        .unwrap();
    fs::read(file).unwrap()
}

#[test]
fn repair_turns_a_managed_legacy_vpk_into_the_slot_wav() {
    let env = library_env();
    let sound = import_vpk(&env, "Pack");
    let custom = env.tf2.custom_dir();
    write_file(
        &custom.join("tf2tools-killsound.vpk"),
        &library_bytes(&env, &sound),
    );
    write_file(&custom.join("tf2tools-killsound.vpk.sound.cache"), b"cache");
    set_setting(&env.dir, "installed_killsound_folder", sound.folder_name());
    set_setting(&env.dir, "active_profile_id", "7");
    env.lib.repair_sound_vpks(&env.tf2).unwrap();
    assert_eq!(tree(&custom), [format!("{UI}/killsound.wav")]);
    assert_eq!(
        fs::read(custom.join(UI).join("killsound.wav")).unwrap(),
        good_wav()
    );
    assert_eq!(setting(&env.dir, "active_profile_id").as_deref(), Some("7"));
    assert_eq!(
        setting(&env.dir, "installed_killsound_folder").as_deref(),
        Some(sound.folder_name())
    );
    let kill = env.lib.installed_sounds(&env.tf2).unwrap();
    let kill = kill.slot(SoundKind::Killsound);
    assert_eq!(kill.active(), Some(SoundFormat::Wav));
    assert_eq!(kill.managed(), Some(sound.id()));
}

#[test]
fn repair_leaves_an_unmanaged_legacy_vpk_alone() {
    // The hitsound VPK has no install setting; the killsound one names a WAV sound.
    let env = library_env();
    let wav_sound = import_wav(&env, "Ding");
    let custom = env.tf2.custom_dir();
    write_file(&custom.join("tf2tools-hitsound.vpk"), b"hit");
    write_file(&custom.join("tf2tools-killsound.vpk"), b"kill");
    set_setting(
        &env.dir,
        "installed_killsound_folder",
        wav_sound.folder_name(),
    );
    env.lib.repair_sound_vpks(&env.tf2).unwrap();
    assert_eq!(
        tree(&custom),
        ["tf2tools-hitsound.vpk", "tf2tools-killsound.vpk"]
    );
    assert_eq!(
        fs::read(custom.join("tf2tools-hitsound.vpk")).unwrap(),
        b"hit"
    );
    let scan = env.lib.installed_sounds(&env.tf2).unwrap();
    assert_eq!(
        scan.slot(SoundKind::Hitsound).active(),
        Some(SoundFormat::Vpk)
    );
    assert_eq!(
        scan.slot(SoundKind::Killsound).active(),
        Some(SoundFormat::Vpk)
    );

    // A setting naming a folder no library sound has is unmanaged too.
    set_setting(&env.dir, "installed_hitsound_folder", "gone-folder");
    env.lib.repair_sound_vpks(&env.tf2).unwrap();
    assert_eq!(
        tree(&custom),
        ["tf2tools-hitsound.vpk", "tf2tools-killsound.vpk"]
    );
}

#[test]
fn repair_with_nothing_installed_is_a_no_op() {
    let env = library_env();
    import_vpk(&env, "Pack");
    set_setting(&env.dir, "active_profile_id", "7");
    env.lib.repair_sound_vpks(&env.tf2).unwrap();
    assert!(tree(&env.tf2.custom_dir()).is_empty());
    assert_eq!(setting(&env.dir, "active_profile_id").as_deref(), Some("7"));
}

#[test]
fn repair_fixes_the_killsound_when_the_hitsound_fails() {
    // The hitsound's library VPK holds no WAV, so its repair fails; the killsound's is good.
    let env = library_env();
    let broken = import_vpk_with(&env, "Text", &[("sound/ui/readme.txt", b"hi".as_slice())]);
    let good = import_vpk(&env, "Pack");
    let custom = env.tf2.custom_dir();
    write_file(
        &custom.join("tf2tools-hitsound.vpk"),
        &library_bytes(&env, &broken),
    );
    write_file(
        &custom.join("tf2tools-killsound.vpk"),
        &library_bytes(&env, &good),
    );
    set_setting(&env.dir, "installed_hitsound_folder", broken.folder_name());
    set_setting(&env.dir, "installed_killsound_folder", good.folder_name());
    let err = env.lib.repair_sound_vpks(&env.tf2).unwrap_err();
    assert!(
        matches!(err, InstallError::UnreadableSound { .. }),
        "{err:?}"
    );
    assert_eq!(
        tree(&custom),
        [
            "tf2tools-hitsound.vpk".to_owned(),
            format!("{UI}/killsound.wav")
        ]
    );
    assert_eq!(
        fs::read(custom.join(UI).join("killsound.wav")).unwrap(),
        good_wav()
    );
    assert_eq!(
        fs::read(custom.join("tf2tools-hitsound.vpk")).unwrap(),
        library_bytes(&env, &broken)
    );
}

#[test]
fn installed_sound_bytes_plays_a_legacy_vpks_slot_wav() {
    // The hitsound entry sorts first, yet the killsound slot plays its own entry.
    let env = library_env();
    let hit = wav_bytes(1, 2, 44_100, 16, 2);
    let kill = wav_bytes(1, 2, 44_100, 16, 6);
    write_file(
        &env.tf2.custom_dir().join("tf2tools-killsound.vpk"),
        &vpk_bytes(&[
            ("sound/ui/hitsound.wav", hit.as_slice()),
            ("sound/ui/killsound.wav", kill.as_slice()),
        ]),
    );
    assert_eq!(
        env.lib
            .installed_sound_bytes(SoundKind::Killsound, &env.tf2)
            .unwrap(),
        kill
    );
}

/// The real-world case behind #1512: a store hitsound VPK holding only an 8-bit unsigned
/// mono 22,050 Hz `hitsound.wav`, which must reach the killsound slot in a form TF2 plays.
#[test]
fn an_8_bit_22_khz_hitsound_vpk_becomes_a_playable_killsound() {
    let assert_playable_killsound = |env: &LibraryEnv| {
        let custom = env.tf2.custom_dir();
        assert_eq!(tree(&custom), [format!("{UI}/killsound.wav")]);
        let info = inspect_wav(&fs::read(custom.join(UI).join("killsound.wav")).unwrap())
            .expect("TF2 plays the installed killsound");
        assert_eq!(
            (info.bits_per_sample(), info.sample_rate(), info.channels()),
            (16, 44_100, 2)
        );
    };
    let quake = wav_bytes(1, 1, 22_050, 8, 2_205);
    let entries: &[(&str, &[u8])] = &[("sound/ui/hitsound.wav", quake.as_slice())];

    let env = library_env();
    let sound = import_vpk_with(&env, "Quake III Hitsound", entries);
    env.lib
        .install_sound(sound.id(), SoundKind::Killsound, &env.tf2)
        .unwrap();
    assert_playable_killsound(&env);

    // An older build left the same VPK raw in tf/custom; the startup repair fixes it.
    let env = library_env();
    let sound = import_vpk_with(&env, "Quake III Hitsound", entries);
    let custom = env.tf2.custom_dir();
    write_file(&custom.join("tf2tools-killsound.vpk"), &vpk_bytes(entries));
    set_setting(&env.dir, "installed_killsound_folder", sound.folder_name());
    env.lib.repair_sound_vpks(&env.tf2).unwrap();
    assert_playable_killsound(&env);
}

#[test]
fn keeping_an_outside_wav_hitsound_imports_it_and_leaves_tf2_alone() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    write_file(&custom.join(UI).join("hitsound.wav"), &good_wav());
    let kept = env
        .lib
        .keep_installed_sound(SoundKind::Hitsound, &env.tf2, "Previous hitsound")
        .unwrap()
        .expect("the slot holds a sound");
    assert_eq!(kept.name(), "Previous hitsound");
    assert_eq!(kept.format(), SoundFormat::Wav);
    assert_eq!(library_bytes(&env, &kept), good_wav());
    assert_eq!(env.lib.list_sounds().unwrap(), [kept]);
    assert_eq!(tree(&custom), [format!("{UI}/hitsound.wav")]);
}

#[test]
fn keeping_an_outside_vpk_killsound_imports_the_vpk_the_game_plays() {
    let env = library_env();
    let custom = env.tf2.custom_dir();
    let wav = good_wav();
    let vpk = vpk_bytes(&[("sound/ui/killsound.wav", wav.as_slice())]);
    write_file(&custom.join(UI).join("killsound.wav"), b"shadowed");
    write_file(&custom.join("tf2tools-killsound.vpk"), &vpk);
    let kept = env
        .lib
        .keep_installed_sound(SoundKind::Killsound, &env.tf2, "Previous killsound")
        .unwrap()
        .expect("the slot holds a sound");
    assert_eq!(kept.format(), SoundFormat::Vpk);
    assert_eq!(library_bytes(&env, &kept), vpk);
    env.lib
        .install_sound(kept.id(), SoundKind::Killsound, &env.tf2)
        .unwrap();
    assert_eq!(
        fs::read(custom.join(UI).join("killsound.wav")).unwrap(),
        wav
    );
}

#[test]
fn keeping_an_empty_slot_imports_nothing() {
    let env = library_env();
    let kept = env
        .lib
        .keep_installed_sound(SoundKind::Hitsound, &env.tf2, "Previous hitsound")
        .unwrap();
    assert_eq!(kept, None);
    assert!(env.lib.list_sounds().unwrap().is_empty());
}
