//! File and folder pickers behind one trait, so tests and the pilot can script the answers.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use gpui_kit::{App, PathPromptOptions, SharedString, Task};

use crate::i18n::tr;

/// What the user is being asked to pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickKind {
    HudArchive,
    SoundFile,
    CrosshairImage,
    Tf2Folder,
    MakerPng,
    ExportPng,
    FontFile,
    /// A recipe file to preview and use.
    Recipe,
    /// Where to save the HUD shared as a recipe.
    RecipeExport,
    /// A PNG, JPEG or WebP to draw behind the HUD Maker's canvas.
    Backdrop,
    /// A PNG or JPEG for a HUD part's picture or the main menu's background.
    HudPicture,
    /// Where to save a logs.tf log's raw zip.
    LogZip,
    /// Where to save a demos.tf demo.
    Demo,
}

/// Asks the user for one path; `None` means cancelled or unavailable.
pub trait PathPicker: Send + Sync {
    fn pick(&self, kind: PickKind, cx: &App) -> Task<Option<PathBuf>>;
    /// Asks where to save a new file, suggesting `suggested_name`; `None` means cancelled.
    fn save_to(&self, kind: PickKind, suggested_name: &str, cx: &App) -> Task<Option<PathBuf>>;
    /// Shows `path` in the system file manager.
    fn reveal(&self, path: &Path, cx: &App);
}

/// The platform's file dialog: `Tf2Folder` picks a directory, every other kind a file.
pub struct NativePicker;

impl PathPicker for NativePicker {
    fn pick(&self, kind: PickKind, cx: &App) -> Task<Option<PathBuf>> {
        let folder = kind == PickKind::Tf2Folder;
        // The platform takes the file types as it opens the dialog; clearing after keeps them
        // from leaking into a later dialog on a platform that never reads them.
        set_next_open_filters(platform_filters(kind));
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: None,
        });
        set_next_open_filters(Vec::new());
        // A dialog that fails to open (no portal) reads as a cancel; pages offer manual entry.
        cx.background_executor()
            .spawn(async move { answer.await.ok()?.ok()??.into_iter().next() })
    }

    fn save_to(&self, kind: PickKind, suggested_name: &str, cx: &App) -> Task<Option<PathBuf>> {
        let dir = save_dir(kind, cx);
        let answer = cx.prompt_for_new_path(&dir, Some(suggested_name));
        cx.background_executor()
            .spawn(async move { answer.await.ok()?.ok()? })
    }

    fn reveal(&self, path: &Path, cx: &App) {
        cx.reveal_path(path);
    }
}

/// The folder a demo's save dialog opens in: `tf_dir`'s demos folder, else `tf_dir` itself,
/// else `downloads`, whichever exists first; `home` when none does.
pub fn demo_save_dir(tf_dir: Option<&Path>, downloads: Option<&Path>, home: &Path) -> PathBuf {
    let demos = tf_dir.map(|tf| tf.join("demos"));
    [demos.as_deref(), tf_dir, downloads]
        .into_iter()
        .flatten()
        .find(|dir| dir.is_dir())
        .map_or_else(|| home.to_owned(), Path::to_owned)
}

// Where a save dialog for `kind` opens: TF2's own demos folder for a demo, home otherwise.
fn save_dir(kind: PickKind, cx: &App) -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(std::env::temp_dir);
    if kind != PickKind::Demo {
        return home;
    }
    let tf_dir = cx
        .try_global::<crate::services::Tf2Global>()
        .and_then(|tf2| tf2.0.read(cx).install().map(|install| install.tf_dir()));
    demo_save_dir(tf_dir.as_deref(), dirs::download_dir().as_deref(), &home)
}

/// One entry in an open dialog's file-type list: a translated label and the lowercase
/// extensions it shows, without dots; no extensions means every file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileType {
    pub label: SharedString,
    pub extensions: &'static [&'static str],
}

/// The file types an open dialog for `kind` offers: the page's own first, "All files" last.
/// Folder and save dialogs offer none.
pub fn file_types(kind: PickKind) -> Vec<FileType> {
    // Each list is what the page's import reads: HUD archives by magic bytes (zip, 7z, RAR,
    // VPK), sounds as WAV or VPK, crosshairs as PNG or VTF, pictures as the `image` decoders.
    let own: (SharedString, &'static [&'static str]) = match kind {
        PickKind::HudArchive => (
            tr!("picker.filter.hud_archives"),
            &["zip", "7z", "rar", "vpk"],
        ),
        PickKind::SoundFile => (tr!("picker.filter.sounds"), &["wav", "vpk"]),
        PickKind::CrosshairImage => (tr!("picker.filter.crosshairs"), &["png", "vtf"]),
        PickKind::MakerPng => (tr!("picker.filter.png_images"), &["png"]),
        PickKind::FontFile => (tr!("picker.filter.fonts"), &["ttf", "otf"]),
        PickKind::Recipe => (tr!("picker.filter.hud_recipes"), &["json"]),
        PickKind::Backdrop => (tr!("picker.filter.images"), &["png", "jpg", "jpeg", "webp"]),
        PickKind::HudPicture => (tr!("picker.filter.images"), &["png", "jpg", "jpeg"]),
        PickKind::Tf2Folder
        | PickKind::ExportPng
        | PickKind::RecipeExport
        | PickKind::LogZip
        | PickKind::Demo => return Vec::new(),
    };
    vec![
        FileType {
            label: own.0,
            extensions: own.1,
        },
        FileType {
            label: tr!("picker.filter.all_files"),
            extensions: &[],
        },
    ]
}

/// A glob for files ending `.{ext}` in any case, as `*.[pP][nN][gG]`: the XDG portal's globs
/// are case-sensitive, so a plain `*.png` would hide `IMAGE.PNG`.
pub fn case_blind_glob(ext: &str) -> String {
    let mut glob = String::from("*.");
    for c in ext.chars() {
        let (lower, upper) = (c.to_ascii_lowercase(), c.to_ascii_uppercase());
        if lower == upper {
            glob.push(c);
        } else {
            glob.extend(['[', lower, upper, ']']);
        }
    }
    glob
}

// `file_types` as the platform dialog's (label, patterns) pairs: case-blind globs for the
// portal, `*.ext` for Windows, which matches without case, and each one's all-files pattern.
fn platform_filters(kind: PickKind) -> Vec<(String, Vec<String>)> {
    let windows = cfg!(windows);
    file_types(kind)
        .into_iter()
        .map(|t| {
            let patterns = match (t.extensions, windows) {
                ([], true) => vec!["*.*".to_owned()],
                ([], false) => vec!["*".to_owned()],
                (exts, true) => exts.iter().map(|e| format!("*.{e}")).collect(),
                (exts, false) => exts.iter().map(|e| case_blind_glob(e)).collect(),
            };
            (t.label.to_string(), patterns)
        })
        .collect()
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use gpui_platform_linux::set_next_open_filters;
#[cfg(windows)]
use gpui_platform_windows::set_next_open_filters;

// Other platforms open GPUI's dialog unfiltered.
#[cfg(not(any(target_os = "linux", target_os = "freebsd", windows)))]
fn set_next_open_filters(_: Vec<(String, Vec<String>)>) {}

/// Hands out queued paths in order, then `None`, and records every kind it was asked for.
pub struct ScriptedPicker {
    picks: Mutex<VecDeque<PathBuf>>,
    asked: Mutex<Vec<PickKind>>,
    suggested: Mutex<Vec<String>>,
    revealed: Mutex<Vec<PathBuf>>,
    /// When set, every answer waits for `Release::release`, like a dialog left open.
    gate: Option<async_channel::Receiver<()>>,
}

/// Lets a held `ScriptedPicker` answer every pick asked so far or later.
pub struct Release(async_channel::Sender<()>);

impl Release {
    pub fn release(&self) {
        self.0.close();
    }
}

impl ScriptedPicker {
    pub fn new(picks: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            picks: Mutex::new(picks.into_iter().collect()),
            asked: Mutex::new(Vec::new()),
            suggested: Mutex::new(Vec::new()),
            revealed: Mutex::new(Vec::new()),
            gate: None,
        }
    }

    /// Like `new`, with each answer held back until the returned `Release` lets them go.
    pub fn held(picks: impl IntoIterator<Item = PathBuf>) -> (Self, Release) {
        let (tx, rx) = async_channel::bounded(1);
        let picker = Self {
            gate: Some(rx),
            ..Self::new(picks)
        };
        (picker, Release(tx))
    }

    // The next queued answer, now or once the gate is released.
    fn answer(&self, cx: &App) -> Task<Option<PathBuf>> {
        let answer = lock(&self.picks).pop_front();
        match self.gate.clone() {
            None => Task::ready(answer),
            Some(gate) => cx.background_executor().spawn(async move {
                let _ = gate.recv().await;
                answer
            }),
        }
    }

    /// A picker on which every pick is cancelled.
    pub fn empty() -> Self {
        Self::new([])
    }

    /// Every kind requested so far, in order.
    pub fn asked(&self) -> Vec<PickKind> {
        lock(&self.asked).clone()
    }

    /// Every suggested name `save_to` was given, in order.
    pub fn suggested(&self) -> Vec<String> {
        lock(&self.suggested).clone()
    }

    /// Every path `reveal` was asked to show, in order.
    pub fn revealed(&self) -> Vec<PathBuf> {
        lock(&self.revealed).clone()
    }
}

impl PathPicker for ScriptedPicker {
    fn pick(&self, kind: PickKind, cx: &App) -> Task<Option<PathBuf>> {
        lock(&self.asked).push(kind);
        self.answer(cx)
    }

    fn save_to(&self, kind: PickKind, suggested_name: &str, cx: &App) -> Task<Option<PathBuf>> {
        lock(&self.asked).push(kind);
        lock(&self.suggested).push(suggested_name.to_owned());
        self.answer(cx)
    }

    fn reveal(&self, path: &Path, _: &App) {
        lock(&self.revealed).push(path.to_owned());
    }
}

/// `name` as a file name ending `.{ext}`: characters other than letters, digits, space, `-`,
/// `_`, `(` and `)` become `_`, outer spaces and trailing dots go, an empty result reads
/// "crosshair", and a name Windows reserves for a device (CON, NUL, COM1...) gains a `_`.
pub fn file_name_for(name: &str, ext: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '(' | ')') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = match safe.trim().trim_end_matches(['.', ' ']) {
        "" => "crosshair",
        stem => stem,
    };
    let reserved = if is_windows_device(stem) { "_" } else { "" };
    format!("{stem}{reserved}.{ext}")
}

// Windows refuses these stems in any case, whatever extension follows them.
fn is_windows_device(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    match upper.as_bytes() {
        [a, b, c] => matches!(&[*a, *b, *c], b"CON" | b"PRN" | b"AUX" | b"NUL"),
        [a, b, c, d] => matches!(&[*a, *b, *c], b"COM" | b"LPT") && (b'1'..=b'9').contains(d),
        _ => false,
    }
}

/// `path` unchanged when its extension is `ext` in any case, else with `.{ext}` appended.
pub fn with_extension(path: PathBuf, ext: &str) -> PathBuf {
    let has = path
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if has {
        return path;
    }
    // Append rather than `set_extension`, which would replace a `.txt` the player typed.
    let mut raw = path.into_os_string();
    raw.push(format!(".{ext}"));
    PathBuf::from(raw)
}

// A poisoned lock only means a test thread panicked mid-push; the data is still usable.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
