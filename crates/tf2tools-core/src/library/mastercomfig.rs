//! mastercomfig's base VPK in `tf/custom`: whether it is there, who manages it, its
//! version, its preset, taking over a hand install, writing back files another tool
//! cleared, and removing a TF2Tools-managed install with the files it wrote.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

use super::addons::{ADDONS_CFG, rewrite_addons_cfg};
use super::movement::restore_config;
use super::{
    Choices, IoFailure, Library, ModuleCatalog, ModuleChoice, game_custom_dir, io_at,
    remove_file_if_present,
};
use crate::db::Database;
use crate::error::{
    ApplyPresetError, MastercomfigStatusError, RemoveMastercomfigError, RestoreMastercomfigError,
    TakeOverError,
};
use crate::pak;
use crate::templates::{BASE_VPK, override_vpk};
use crate::tf2::Tf2Install;

/// The cfg mastercomfig's autoexec runs to pick the preset, relative to `tf/custom`.
const SETUP_HOOK: &str = "comfig-custom/cfg/app/setup_hook.cfg";
/// The first line of a `modules.cfg` TF2Tools wrote; any other file is the player's.
const MODULES_HEADER: &str = "// Written by TF2Tools; changes here are replaced";
/// Far above any hand-written modules.cfg, so only a wrong file reaches it.
const BACKUP_CAP: u64 = 64 * 1024;

/// A mastercomfig graphics preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Preset {
    /// Ultra.
    Ultra,
    /// High.
    High,
    /// Medium, mastercomfig's default.
    Medium,
    /// Low.
    Low,
    /// Custom: the player's own module choices over Medium.
    Custom,
}

impl Preset {
    /// The picker's order; Destitute is left out, as comfig-app does.
    pub const PICKER: [Preset; 5] = [
        Preset::Ultra,
        Preset::High,
        Preset::Medium,
        Preset::Low,
        Preset::Custom,
    ];

    /// mastercomfig's name: "ultra", "high", "medium", "low", "custom".
    pub fn name(self) -> &'static str {
        match self {
            Preset::Ultra => "ultra",
            Preset::High => "high",
            Preset::Medium => "medium",
            Preset::Low => "low",
            Preset::Custom => "custom",
        }
    }

    /// The preset `name` names, trimmed and ignoring case; None for anything else.
    pub fn from_name(name: &str) -> Option<Preset> {
        let name = name.trim();
        Self::PICKER
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name))
    }
}

/// Whether mastercomfig is in `tf/custom` and who looks after it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MastercomfigStatus {
    /// No `mastercomfig-base.vpk` in `tf/custom`.
    NotInstalled,
    /// Installed by TF2Tools, at the recorded version and preset.
    Managed {
        /// The installed release tag.
        version: String,
        /// The chosen preset.
        preset: Preset,
    },
    /// Installed by hand or another tool; the version is read from the VPK when it can be.
    Outside {
        /// The version the VPK names, if it is readable.
        version: Option<String>,
    },
}

/// The outcome of taking over a hand-installed mastercomfig.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TakenOver {
    status: MastercomfigStatus,
    imported: usize,
    unrecognised: Vec<String>,
}

impl TakenOver {
    /// The new Managed status.
    pub fn status(&self) -> &MastercomfigStatus {
        &self.status
    }

    /// How many module choices were read from the player's modules.cfg.
    pub fn imported(&self) -> usize {
        self.imported
    }

    /// The player's modules.cfg lines that were not module choices, trimmed and in file order;
    /// they were left out of the rewritten file and kept only in its backup. Comments and blank
    /// lines are not listed.
    pub fn unrecognised_lines(&self) -> &[String] {
        &self.unrecognised
    }
}

/// What applying module choices does with a `modules.cfg` TF2Tools did not write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ForeignModules {
    /// Change nothing and fail with `ApplyModulesError::ForeignModulesCfg`.
    Refuse,
    /// Read its module lines in, keep the file byte for byte as a backup and write ours.
    Import,
}

/// What an apply of module choices left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AppliedModules {
    dropped: Vec<String>,
    unread: Vec<String>,
}

impl AppliedModules {
    pub(crate) fn new(dropped: Vec<String>, unread: Vec<String>) -> Self {
        Self { dropped, unread }
    }

    /// Saved or chosen modules this mastercomfig version lacks, which went back to the preset.
    pub fn dropped(&self) -> &[String] {
        &self.dropped
    }

    /// Lines of an imported modules.cfg that were not written, trimmed: module lines the
    /// catalog rejects, then every other line that is not blank or only a comment.
    pub fn unread(&self) -> &[String] {
        &self.unread
    }
}

/// An old `modules.cfg.bak` holding module settings that are not in use.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModulesBackup {
    path: PathBuf,
    choices: BTreeMap<String, ModuleChoice>,
    unknown: Vec<String>,
    fingerprint: String,
}

impl ModulesBackup {
    /// The backup file, which is only ever read.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Its module choices the catalog knows, by name and value.
    pub fn choices(&self) -> &BTreeMap<String, ModuleChoice> {
        &self.choices
    }

    /// Its other lines, trimmed: module lines the catalog rejects, then the rest that are not
    /// blank or only a comment.
    pub fn unknown(&self) -> &[String] {
        &self.unknown
    }

    /// The SHA-256 of its bytes in lower-case hex, which changes whenever the file does.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// `saved` with this backup's choices on top.
    pub fn merged_into(&self, saved: &Choices) -> Choices {
        let mut modules = saved.modules().clone();
        modules.extend(self.choices.clone());
        Choices::from_saved(saved.preset(), modules)
    }
}

impl Library {
    /// The newest plain `tf/cfg/overrides/modules.cfg.bak[.N]` (highest N) of at most 64 KiB
    /// that TF2Tools did not write, read against `catalog`; None when there is none, it is
    /// unreadable, or every choice it holds is already in `saved`. A link, or a link on the
    /// way below `tf`, is never read. Blocking.
    pub fn modules_backup(
        &self,
        tf2: &Tf2Install,
        catalog: &ModuleCatalog,
        saved: &Choices,
    ) -> Option<ModulesBackup> {
        let dir = plain_dir(tf2.tf_dir(), &["cfg", "overrides"])?;
        let (_, path) = std::fs::read_dir(&dir)
            .ok()?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let n = backup_number(entry.file_name().to_str()?)?;
                let meta = std::fs::symlink_metadata(entry.path()).ok()?;
                (meta.is_file() && meta.len() <= BACKUP_CAP).then(|| (n, entry.path()))
            })
            .max_by_key(|(n, _)| *n)?;
        let bytes = std::fs::read(&path).ok()?;
        let first = bytes.split(|&b| b == b'\n').next().unwrap_or_default();
        if bytes.len() as u64 > BACKUP_CAP
            || first.strip_suffix(b"\r").unwrap_or(first) == MODULES_HEADER.as_bytes()
        {
            return None;
        }
        let (choices, unknown) =
            PlayerModules::parse(&String::from_utf8_lossy(&bytes)).split_known(catalog);
        if choices
            .iter()
            .all(|(name, choice)| saved.get(name) == Some(choice))
        {
            return None;
        }
        let fingerprint = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Some(ModulesBackup {
            path,
            choices,
            unknown,
            fingerprint,
        })
    }

    /// NotInstalled without `tf/custom/mastercomfig-base.vpk`; Managed when a state row exists;
    /// else Outside with the version read from the VPK. Blocking.
    pub fn mastercomfig_status(
        &self,
        tf2: &Tf2Install,
    ) -> Result<MastercomfigStatus, MastercomfigStatusError> {
        let base = tf2.custom_dir().join(BASE_VPK);
        if !base.is_file() {
            return Ok(MastercomfigStatus::NotInstalled);
        }
        let state = self
            .mastercomfig_state()
            .map_err(|e| MastercomfigStatusError::Database {
                message: e.to_string(),
            })?;
        Ok(match state {
            // A preset name this build does not know reads as mastercomfig's default.
            Some((version, preset)) => MastercomfigStatus::Managed {
                version,
                preset: Preset::from_name(&preset).unwrap_or(Preset::Medium),
            },
            None => MastercomfigStatus::Outside {
                version: read_base_version(&base),
            },
        })
    }

    /// Deletes the base VPK and its .sound.cache, the three override VPKs and their caches,
    /// `comfig-custom/cfg/app/setup_hook.cfg`, `tf/cfg/overrides/modules.cfg` when its first
    /// line is MODULES_HEADER, then the state row. Refuses an unmanaged install. Returns true
    /// when `config.cfg` had Null-Canceling Movement's binds put back on the stock commands.
    pub fn remove_mastercomfig(&self, tf2: &Tf2Install) -> Result<bool, RemoveMastercomfigError> {
        let db = |e: rusqlite::Error| RemoveMastercomfigError::Database {
            message: e.to_string(),
        };
        let custom = game_custom_dir(tf2)?;
        if self.mastercomfig_state().map_err(db)?.is_none() {
            return Err(RemoveMastercomfigError::NotManaged);
        }

        // Files go first and the row last, so a failed delete stays Managed and retryable.
        let overrides = (0..3).map(override_vpk);
        for vpk in std::iter::once(BASE_VPK.to_owned()).chain(overrides) {
            remove_file_if_present(&custom.join(&vpk))?;
            remove_file_if_present(&custom.join(format!("{vpk}.sound.cache")))?;
        }
        remove_file_if_present(&custom.join(SETUP_HOOK))?;
        let modules = modules_cfg_path(tf2);
        if written_by_us(&modules)? {
            remove_file_if_present(&modules)?;
        }
        // Without mastercomfig no addon runs, so keys left on +mf/+mb/+ml/+mr would not move.
        let restored = restore_config(&tf2.tf_dir())?;

        self.db
            .write(|conn| conn.execute("DELETE FROM mastercomfig_state", []))
            .map_err(db)?;
        Ok(restored)
    }

    /// The saved preset and module choices of a TF2Tools-managed install; None when not managed.
    /// A modules column that does not parse reads as no choices. Blocking.
    pub fn mastercomfig_choices(&self) -> Result<Option<Choices>, MastercomfigStatusError> {
        read_choices(&self.db).map_err(|e| MastercomfigStatusError::Database {
            message: e.to_string(),
        })
    }

    /// Writes `setup_hook.cfg` = "preset=<name>\n" and saves the preset. Needs a managed install.
    pub fn apply_preset(&self, tf2: &Tf2Install, preset: Preset) -> Result<(), ApplyPresetError> {
        let db = |e: rusqlite::Error| ApplyPresetError::Database {
            message: e.to_string(),
        };
        let custom = game_custom_dir(tf2)?;
        if self.mastercomfig_state().map_err(db)?.is_none() {
            return Err(ApplyPresetError::NotManaged);
        }
        // The file goes first, so a failed write leaves the saved preset matching the file.
        write_setup_hook(&custom, preset)?;
        self.db
            .write(|conn| {
                conn.execute(
                    "UPDATE mastercomfig_state SET preset = ?1 WHERE id = 1",
                    [preset.name()],
                )
            })
            .map_err(db)?;
        Ok(())
    }

    /// Records an installed but unmanaged base as managed: version from the VPK ("unknown" when
    /// unreadable), preset from an existing setup_hook.cfg's `preset=<name>` line (else Medium),
    /// and module choices from the `name=value` and `alias name` lines of a plain
    /// `tf/cfg/overrides/modules.cfg` (a link, or a link on the way below `tf`, is not read).
    /// With `catalog`, the cached catalog of that version, only lines naming its modules and
    /// values are imported. A modules.cfg TF2Tools did not write is renamed to the first free
    /// `modules.cfg.bak`, `.bak.1`, ... and rewritten as MODULES_HEADER plus the imported lines;
    /// the other lines stay only in the backup and come back in `TakenOver::unrecognised_lines`.
    pub fn take_over_mastercomfig(
        &self,
        tf2: &Tf2Install,
        catalog: Option<&ModuleCatalog>,
    ) -> Result<TakenOver, TakeOverError> {
        let db = |e: rusqlite::Error| TakeOverError::Database {
            message: e.to_string(),
        };
        let custom = tf2.custom_dir();
        let base = custom.join(BASE_VPK);
        if !base.is_file() {
            return Err(TakeOverError::NotInstalled);
        }
        if self.mastercomfig_state().map_err(db)?.is_some() {
            return Err(TakeOverError::AlreadyManaged);
        }
        let version = read_base_version(&base).unwrap_or_else(|| "unknown".to_owned());
        let preset = std::fs::read_to_string(custom.join(SETUP_HOOK))
            .ok()
            .and_then(|hook| preset_in(&hook))
            .unwrap_or(Preset::Medium);

        // The file is made ours before the row is written, so a failure stays retryable and
        // a retry reads back the same choices from the rewritten file.
        let mut imported = PlayerModules::default();
        if let Some(path) = plain_modules_cfg(tf2) {
            let text = std::fs::read(&path).map_err(io_at(&path))?;
            imported = PlayerModules::parse(&String::from_utf8_lossy(&text));
            if let Some(catalog) = catalog {
                imported.keep_known(catalog);
            }
            if !written_by_us(&path)? {
                back_up(&path)?;
                write_cfg(&path, &imported.cfg_text())?;
            }
        }
        let choices = Choices::from_saved(preset, imported.choices.iter().cloned().collect());
        let modules = modules_json(&choices);
        self.db
            .write(|conn| {
                conn.execute(
                    "INSERT INTO mastercomfig_state (id, version, preset, modules)
                     VALUES (1, ?1, ?2, ?3)",
                    [version.as_str(), preset.name(), modules.as_str()],
                )
            })
            .map_err(db)?;
        Ok(TakenOver {
            status: MastercomfigStatus::Managed { version, preset },
            imported: choices.modules().len(),
            unrecognised: imported.unrecognised,
        })
    }

    /// Writes back a missing setup_hook.cfg for a managed install with its base present, and a
    /// missing addons.cfg when addon VPKs sit in tf/custom. True when it wrote anything.
    pub fn restore_mastercomfig_files(
        &self,
        tf2: &Tf2Install,
    ) -> Result<bool, RestoreMastercomfigError> {
        // A game folder that moved away is not recreated; there is nothing to restore into.
        if !tf2.tf_dir().is_dir() {
            return Ok(false);
        }
        let custom = tf2.custom_dir();
        let mut wrote = false;

        let hook_missing = !custom.join(SETUP_HOOK).is_file();
        if hook_missing && custom.join(BASE_VPK).is_file() {
            let state =
                self.mastercomfig_state()
                    .map_err(|e| RestoreMastercomfigError::Database {
                        message: e.to_string(),
                    })?;
            if let Some((_, preset)) = state {
                write_setup_hook(
                    &custom,
                    Preset::from_name(&preset).unwrap_or(Preset::Medium),
                )?;
                wrote = true;
            }
        }

        // addons.cfg is TF2Tools' own addon list, kept even for a hand-installed mastercomfig;
        // regenerating it writes the file only when addon VPKs are present.
        let addons = ADDONS_CFG.iter().fold(custom.clone(), |p, c| p.join(c));
        if !addons.is_file() {
            rewrite_addons_cfg(&custom)?;
            wrote |= addons.is_file();
        }
        Ok(wrote)
    }

    /// The recorded (version, preset) of a TF2Tools-managed install, if there is one.
    fn mastercomfig_state(&self) -> rusqlite::Result<Option<(String, String)>> {
        self.db.read(|conn| {
            conn.query_row(
                "SELECT version, preset FROM mastercomfig_state WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })
    }
}

/// Records TF2Tools as managing mastercomfig at `version`, keeping a saved preset and
/// modules or starting on Medium with none. Returns the preset now in effect.
pub(crate) fn record_install(db: &Database, version: &str) -> rusqlite::Result<Preset> {
    let preset: String = db.write(|conn| {
        conn.execute(
            "INSERT INTO mastercomfig_state (id, version, preset, modules)
             VALUES (1, ?1, ?2, '{}')
             ON CONFLICT(id) DO UPDATE SET version = excluded.version",
            [version, Preset::Medium.name()],
        )?;
        conn.query_row(
            "SELECT preset FROM mastercomfig_state WHERE id = 1",
            [],
            |r| r.get(0),
        )
    })?;
    Ok(Preset::from_name(&preset).unwrap_or(Preset::Medium))
}

/// The saved preset and modules column as Choices; None without a state row.
pub(crate) fn read_choices(db: &Database) -> rusqlite::Result<Option<Choices>> {
    let row: Option<(String, String)> = db.read(|conn| {
        conn.query_row(
            "SELECT preset, modules FROM mastercomfig_state WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
    })?;
    Ok(row.map(|(preset, modules)| {
        Choices::from_saved(
            Preset::from_name(&preset).unwrap_or(Preset::Medium),
            parse_modules(&modules),
        )
    }))
}

/// Module choices from their saved `{"name":"value"|null}` JSON; unreadable JSON is none.
pub(crate) fn parse_modules(json: &str) -> BTreeMap<String, ModuleChoice> {
    let saved: BTreeMap<String, Option<String>> = serde_json::from_str(json).unwrap_or_default();
    saved
        .into_iter()
        .map(|(name, v)| (name, v.map_or(ModuleChoice::NotSet, ModuleChoice::Value)))
        .collect()
}

/// `choices`' modules as `{"name":"value"|null}` JSON, sorted by module name.
pub(crate) fn modules_json(choices: &Choices) -> String {
    let saved: BTreeMap<&str, Option<&str>> = choices
        .modules()
        .iter()
        .map(|(name, choice)| {
            let value = match choice {
                ModuleChoice::Value(v) => Some(v.as_str()),
                ModuleChoice::NotSet => None,
            };
            (name.as_str(), value)
        })
        .collect();
    // A map of strings always serialises; the fallback only keeps this infallible.
    serde_json::to_string(&saved).unwrap_or_else(|_| "{}".to_owned())
}

/// Saves `choices`' modules as `{"name":"value"|null}`, leaving the saved preset alone.
pub(crate) fn save_modules(db: &Database, choices: &Choices) -> rusqlite::Result<()> {
    let json = modules_json(choices);
    db.write(|conn| {
        conn.execute(
            "UPDATE mastercomfig_state SET modules = ?1 WHERE id = 1",
            [json],
        )
    })?;
    Ok(())
}

/// `tf/cfg/overrides/modules.cfg`, which mastercomfig runs for module choices.
pub(crate) fn modules_cfg_path(tf2: &Tf2Install) -> PathBuf {
    tf2.tf_dir().join("cfg/overrides/modules.cfg")
}

/// Writes MODULES_HEADER and one line per choice in catalog order: `name=value`, or
/// `alias name` to leave a module unset.
pub(crate) fn write_modules_cfg(
    path: &Path,
    catalog: &ModuleCatalog,
    choices: &Choices,
) -> Result<(), IoFailure> {
    let mut text = format!("{MODULES_HEADER}\n");
    let modules = catalog.categories().iter().flat_map(|c| c.modules());
    for (name, choice) in modules.filter_map(|m| Some((m.name(), choices.get(m.name())?))) {
        match choice {
            ModuleChoice::Value(v) => text.push_str(&format!("{name}={v}\n")),
            ModuleChoice::NotSet => text.push_str(&format!("alias {name}\n")),
        }
    }
    write_cfg(path, &text)
}

/// Writes `text` to `path` through a temp file beside it, renamed over it, so the game never
/// reads a half-written cfg.
fn write_cfg(path: &Path, text: &str) -> Result<(), IoFailure> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(io_at(dir))?;
    let mut part = tempfile::NamedTempFile::new_in(dir).map_err(io_at(dir))?;
    part.write_all(text.as_bytes())
        .map_err(io_at(part.path()))?;
    part.persist(path).map_err(|e| io_at(path)(e.error))?;
    Ok(())
}

/// `tf/cfg/overrides/modules.cfg` when it is a plain file and no folder on the way below `tf`
/// is a link, so take over never reads or replaces anything outside `tf/cfg`.
fn plain_modules_cfg(tf2: &Tf2Install) -> Option<PathBuf> {
    let dir = plain_dir(tf2.tf_dir(), &["cfg", "overrides"])?;
    let path = dir.join("modules.cfg");
    let meta = std::fs::symlink_metadata(&path).ok()?;
    meta.is_file().then_some(path)
}

/// `base` joined with `segments` when each step is a real folder and none is a link.
fn plain_dir(mut at: PathBuf, segments: &[&str]) -> Option<PathBuf> {
    for segment in segments {
        at.push(segment);
        let here = std::fs::symlink_metadata(&at).ok()?;
        if here.is_symlink() || !here.is_dir() {
            return None;
        }
    }
    Some(at)
}

/// The order of a `modules.cfg.bak` name: 0 for the plain one, N + 1 for `.bak.N`; None for
/// any other name.
fn backup_number(name: &str) -> Option<u64> {
    let rest = name.strip_prefix("modules.cfg.bak")?;
    if rest.is_empty() {
        return Some(0);
    }
    let digits = rest.strip_prefix('.')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_add(1)
}

/// The module lines of a player's modules.cfg, as mastercomfig reads them.
#[derive(Default)]
pub(crate) struct PlayerModules {
    /// Each module once, at its first line, holding its last value.
    choices: Vec<(String, ModuleChoice)>,
    /// Every other line that is not blank or only a comment, trimmed.
    unrecognised: Vec<String>,
}

impl PlayerModules {
    /// Reads `name=value` as a Value and `alias name` as NotSet, after cutting a `//` comment;
    /// a line with spaces around `=`, a name that is not plain letters, digits and `_` (so never
    /// `alias +jump`), or any other command is unrecognised.
    pub(crate) fn parse(text: &str) -> Self {
        let name_token = |t: &str| {
            t.starts_with(|c: char| c.is_ascii_alphabetic())
                && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        let token = |t: &str| {
            !t.is_empty()
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '+'))
        };
        let mut found = Self::default();
        for line in text.lines() {
            let code = line.split("//").next().unwrap_or_default().trim();
            let choice = match (code.split_once('='), code.strip_prefix("alias ")) {
                _ if code.is_empty() => continue,
                (Some((name, value)), _) if name_token(name) && token(value) => {
                    Some((name, ModuleChoice::Value(value.to_owned())))
                }
                (None, Some(name)) if name_token(name) => Some((name, ModuleChoice::NotSet)),
                _ => None,
            };
            match choice {
                Some((name, choice)) => match found.choices.iter_mut().find(|(n, _)| n == name) {
                    Some(seen) => seen.1 = choice,
                    None => found.choices.push((name.to_owned(), choice)),
                },
                None => found.unrecognised.push(line.trim().to_owned()),
            }
        }
        found
    }

    /// The choices `catalog` knows, by name and value, and every line it does not: rejected
    /// module lines as `write_modules_cfg` spells them, then the unrecognised lines.
    pub(crate) fn split_known(
        mut self,
        catalog: &ModuleCatalog,
    ) -> (BTreeMap<String, ModuleChoice>, Vec<String>) {
        self.keep_known(catalog);
        (self.choices.into_iter().collect(), self.unrecognised)
    }

    /// Moves the choices `catalog` does not know, as `write_modules_cfg` spells them, to the
    /// front of the unrecognised lines.
    fn keep_known(&mut self, catalog: &ModuleCatalog) {
        let mut rejected = Vec::new();
        self.choices.retain(|(name, choice)| {
            let known = catalog.knows(name, choice);
            if !known {
                rejected.push(module_line(name, choice));
            }
            known
        });
        rejected.append(&mut self.unrecognised);
        self.unrecognised = rejected;
    }

    /// MODULES_HEADER and one line per choice in file order, as `write_modules_cfg` spells them.
    fn cfg_text(&self) -> String {
        let mut text = format!("{MODULES_HEADER}\n");
        for (name, choice) in &self.choices {
            text.push_str(&module_line(name, choice));
            text.push('\n');
        }
        text
    }
}

/// One choice as modules.cfg spells it: `name=value`, or `alias name` to leave it unset.
fn module_line(name: &str, choice: &ModuleChoice) -> String {
    match choice {
        ModuleChoice::Value(v) => format!("{name}={v}"),
        ModuleChoice::NotSet => format!("alias {name}"),
    }
}

/// The module choices `catalog` knows in the player's own `tf/cfg/overrides/modules.cfg`, and
/// its other lines; nothing for a link, or a link on the way below `tf`.
pub(crate) fn read_player_modules(
    tf2: &Tf2Install,
    catalog: &ModuleCatalog,
) -> Result<(BTreeMap<String, ModuleChoice>, Vec<String>), IoFailure> {
    let Some(path) = plain_modules_cfg(tf2) else {
        return Ok((BTreeMap::new(), Vec::new()));
    };
    let bytes = std::fs::read(&path).map_err(io_at(&path))?;
    Ok(PlayerModules::parse(&String::from_utf8_lossy(&bytes)).split_known(catalog))
}

/// Renames the player's own `path` to the first free of `<name>.bak`, `.bak.1`, `.bak.2`, ...
pub(crate) fn back_up(path: &Path) -> Result<(), IoFailure> {
    let mut backup = path.as_os_str().to_owned();
    backup.push(".bak");
    let first = PathBuf::from(backup);
    let mut target = first.clone();
    let mut n = 0u32;
    while target.try_exists().map_err(io_at(&target))? {
        n += 1;
        let mut next = first.clone().into_os_string();
        next.push(format!(".{n}"));
        target = PathBuf::from(next);
    }
    std::fs::rename(path, &target).map_err(io_at(path))
}

/// Writes `comfig-custom/cfg/app/setup_hook.cfg` under `custom` so mastercomfig loads `preset`.
pub(crate) fn write_setup_hook(custom: &Path, preset: Preset) -> Result<(), IoFailure> {
    let hook = custom.join(SETUP_HOOK);
    if let Some(dir) = hook.parent() {
        std::fs::create_dir_all(dir).map_err(io_at(dir))?;
    }
    std::fs::write(&hook, format!("preset={}\n", preset.name())).map_err(io_at(&hook))
}

/// The first `preset=<name>` line naming a known preset, skipping `//` comments.
fn preset_in(hook: &str) -> Option<Preset> {
    hook.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter_map(|line| line.strip_prefix("preset="))
        .find_map(Preset::from_name)
}

/// Whether `path` is a `modules.cfg` TF2Tools wrote; a missing file is not.
pub(crate) fn written_by_us(path: &Path) -> Result<bool, IoFailure> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(io_at(path)(e)),
    };
    let first = bytes.split(|&b| b == b'\n').next().unwrap_or_default();
    Ok(first.strip_suffix(b"\r").unwrap_or(first) == MODULES_HEADER.as_bytes())
}

/// The release version the base VPK's `cfg/comfig/echo.cfg` names; None when unreadable.
fn read_base_version(vpk: &Path) -> Option<String> {
    const ECHO: &str = "cfg/comfig/echo.cfg";
    let pak = pak::open_vpk(vpk).ok()?;
    let data = pak::read_entry(vpk, ECHO, pak.tree.get(ECHO)?).ok()?;
    version_in(&String::from_utf8_lossy(&data))
}

/// The token after "mastercomfig version: " up to whitespace, a quote or a bar.
fn version_in(echo: &str) -> Option<String> {
    let rest = echo.split_once("mastercomfig version: ")?.1;
    let version: String = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '|')
        .collect();
    (!version.is_empty()).then_some(version)
}
