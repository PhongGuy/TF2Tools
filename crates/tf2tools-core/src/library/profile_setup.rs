//! What is installed now, read as the five profile slots, and saving it as a new profile.

use super::profile_slots::{ProfileGraphics, ProfileSounds, SlotMode};
use super::profiles::{
    Profile, ProfileCrosshair, ProfileDraft, ProfileItem, assigned_crosshairs, hud_item,
    sound_item, validated_name,
};
use super::{AddonName, HudStatus, Library, MastercomfigStatus, SoundKind, profile_db};
use crate::error::{ImportError, LibraryError, MastercomfigStatusError, ProfileError};
use crate::tf2::Tf2Install;

/// The game's setup as the library can name it, slot by slot.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CurrentSetup {
    /// Set: the managed HUD; None: no HUD; Leave: an unmanaged HUD or several.
    pub hud: SlotMode<ProfileItem>,
    /// The HUD folders in `tf/custom` while `hud` is Leave, sorted; empty otherwise.
    pub other_huds: Vec<String>,
    /// Each managed sound, else `None`.
    pub sounds: ProfileSounds,
    /// Whether a hitsound or killsound is in the game that no library sound matches.
    pub unmanaged_sounds: bool,
    /// The crosshair assignments, sorted by weapon script.
    pub crosshairs: Vec<ProfileCrosshair>,
    /// Whether `tf2tools-crosshairs` holds weapon scripts while the library assigns none.
    pub unmanaged_crosshairs: bool,
    /// Whether the library assigns crosshairs while `tf2tools-crosshairs` holds no weapon
    /// scripts, as after Remove from TF2.
    pub crosshairs_out_of_game: bool,
    /// Set: the managed choices; None: mastercomfig not installed; Leave: not managed.
    pub graphics: SlotMode<ProfileGraphics>,
    /// The installed library mastercomfig add-ons, sorted.
    pub addons: Vec<AddonName>,
}

fn adopt_err(e: ImportError) -> ProfileError {
    match e {
        ImportError::Io { path, source } => {
            ProfileError::Library(LibraryError::Io { path, source })
        }
        ImportError::Database { message } => ProfileError::Database { message },
        // Adoption only reads and copies files, so the import-only failures cannot occur.
        other @ (ImportError::Archive(_)
        | ImportError::NotAHud { .. }
        | ImportError::NoHudInFolder { .. }
        | ImportError::FolderTooLarge { .. }
        | ImportError::NotCopyable { .. }
        | ImportError::UnsupportedFile { .. }
        | ImportError::Wav(_)
        | ImportError::NotAVpk { .. }
        | ImportError::Vtf(_)
        | ImportError::UnsupportedProvenance) => ProfileError::Database {
            message: other.to_string(),
        },
    }
}

fn status_db(e: MastercomfigStatusError) -> ProfileError {
    match e {
        MastercomfigStatusError::Database { message } => ProfileError::Database { message },
    }
}

impl Library {
    /// Scans `tf/custom` and the library for the installed HUD, sounds, crosshairs,
    /// mastercomfig choices and add-ons. An empty add-on library is first filled from
    /// `tf/custom`, as the Add-ons page does, and a failed fill fails the read. Fails with
    /// `Library` when a scan fails and `Database` when a library read does. Blocking.
    pub fn current_setup(&self, tf2: &Tf2Install) -> Result<CurrentSetup, ProfileError> {
        // The HUD scan goes first, so a broken `tf/custom` fails as that scan's error.
        let (hud, other_huds) = match self.hud_status(tf2)? {
            HudStatus::Managed { id, .. } => {
                let item = self.db.read(|conn| Ok(hud_item(conn, &id)));
                (SlotMode::Set(item.map_err(profile_db)??), Vec::new())
            }
            HudStatus::NotInstalled => (SlotMode::None, Vec::new()),
            HudStatus::Unmanaged { folder_name } => (SlotMode::Leave, vec![folder_name]),
            HudStatus::Multiple { folder_names } => (SlotMode::Leave, folder_names),
        };
        let installed = self.installed_sounds(tf2)?;
        let sound = |kind| -> Result<Option<ProfileItem>, ProfileError> {
            let Some(id) = installed.slot(kind).managed() else {
                return Ok(None);
            };
            let item = self.db.read(|conn| Ok(sound_item(conn, id)));
            item.map_err(profile_db)?.map(Some)
        };
        let sounds = ProfileSounds {
            hit: sound(SoundKind::Hitsound)?,
            kill: sound(SoundKind::Killsound)?,
        };
        let unmanaged_sounds =
            [SoundKind::Hitsound, SoundKind::Killsound]
                .into_iter()
                .any(|kind| {
                    let slot = installed.slot(kind);
                    slot.active().is_some() && slot.managed().is_none()
                });
        let assignments = self.assignments()?;
        // An apply would rebuild or remove the folder from the assignments, so scripts
        // there with nothing assigned are someone else's, and assignments with no scripts
        // there are saved choices the game does not have.
        let in_game = self.installed_crosshairs(tf2)?.script_count() > 0;
        let unmanaged_crosshairs = assignments.is_empty() && in_game;
        let crosshairs_out_of_game = !assignments.is_empty() && !in_game;
        let crosshairs = self
            .db
            .read(|conn| Ok(assigned_crosshairs(conn, &assignments)))
            .map_err(profile_db)??;
        let graphics = match self.mastercomfig_status(tf2).map_err(status_db)? {
            MastercomfigStatus::NotInstalled => SlotMode::None,
            MastercomfigStatus::Managed { .. } => match self.mastercomfig_choices() {
                Ok(Some(choices)) => SlotMode::Set(ProfileGraphics { choices }),
                Ok(None) => SlotMode::Leave,
                Err(e) => return Err(status_db(e)),
            },
            MastercomfigStatus::Outside { .. } => SlotMode::Leave,
        };
        // Add-ons are listed from library rows, so a library never seeded would read as none on.
        self.adopt_installed_addons(tf2).map_err(adopt_err)?;
        let mut addons: Vec<AddonName> = self
            .list_addons(Some(tf2))?
            .into_iter()
            .filter(|a| a.is_installed())
            .map(|a| a.name().clone())
            .collect();
        addons.sort();
        Ok(CurrentSetup {
            hud,
            other_huds,
            sounds,
            unmanaged_sounds,
            crosshairs,
            unmanaged_crosshairs,
            crosshairs_out_of_game,
            graphics,
            addons,
        })
    }

    /// Creates a profile named `name` from `current_setup`, filled as
    /// `ProfileDraft::from_current` does. A blank name is refused before anything is scanned.
    pub fn save_current_profile(
        &self,
        name: &str,
        tf2: &Tf2Install,
    ) -> Result<Profile, ProfileError> {
        validated_name(&ProfileDraft::new(name))?;
        let setup = self.current_setup(tf2)?;
        self.create_profile(&ProfileDraft::from_current(name, &setup))
    }
}
