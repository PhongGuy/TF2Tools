//! Map and model materials: a search path over the map's pakfile, its own content folder and
//! the game's VPKs, and a VMT resolver that follows `patch` includes to a base texture and a
//! surface kind. Model materials are found through their `$cdmaterials` folders.

use std::collections::HashMap;
use std::io::{Cursor, Read as _};
use std::path::{Path, PathBuf};

use super::MAX_MAP_BYTES;
use super::lumps::{LUMP_PAKFILE, read_lump};
use crate::fonts::Platform;
use crate::fonts::keyvalues::{self, KvPair, KvValue};
use crate::panic_mark::catching;

/// How a material's surface is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Surface {
    /// Lit and fully opaque.
    Opaque,
    /// Lit, with texels below half alpha discarded.
    AlphaTest,
    /// Lit and blended by the texture's alpha.
    Translucent,
    /// A translucent tint of the water's fog colour, linear 0 to 1.
    Water {
        /// The water's fog colour.
        tint: [f32; 3],
    },
    /// Drawn without the lightmap.
    Unlit,
}

// How many `patch` includes one material may follow before it is refused.
const MAX_PATCH_DEPTH: usize = 4;
// Drawn when a water material names no fog colour: a dim blue-green.
const DEFAULT_WATER_TINT: [f32; 3] = [0.2, 0.3, 0.35];
// The game's VPKs in search order: tf2 ones inside `tf_dir`, hl2 ones in its sibling `hl2`.
const TF_VPKS: [&str; 2] = ["tf2_textures_dir.vpk", "tf2_misc_dir.vpk"];
const HL2_VPKS: [&str; 2] = ["hl2/hl2_textures_dir.vpk", "hl2/hl2_misc_dir.vpk"];

/// One material's resolved look: its base texture path ("materials/<x>.vtf"), if any, and
/// whether `$nocull` draws both faces.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Resolved {
    pub(crate) base_texture: Option<String>,
    pub(crate) surface: Surface,
    pub(crate) two_sided: bool,
}

/// The largest single file the search path reads.
pub(crate) const MAX_MATERIAL_FILE: u64 = 64 * 1024 * 1024;

/// Lowercase, `\` to `/`, trimmed, `.vmt`/`.vtf` stripped; None when empty, absolute, or holding `..`.
pub(crate) fn clean(path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/").to_ascii_lowercase();
    let path = path
        .strip_suffix(".vmt")
        .or_else(|| path.strip_suffix(".vtf"))
        .unwrap_or(&path);
    let climbs = path.split('/').any(|segment| segment == "..");
    if path.is_empty() || path.starts_with('/') || path.contains(':') || climbs {
        return None;
    }
    Some(path.to_owned())
}

// The map's zip and its entry indices by cleaned name.
type Pakfile = (zip::ZipArchive<Cursor<Vec<u8>>>, HashMap<String, usize>);

/// The search path: map pakfile, the map's own content folder when it is not `tf_dir`,
/// then tf2_textures, tf2_misc, hl2_textures, hl2_misc `_dir.vpk`s that open.
pub(crate) struct MaterialFs {
    pak: Option<Pakfile>,
    loose: Option<PathBuf>,
    vpks: Vec<(PathBuf, vpk::VPK)>,
}

impl MaterialFs {
    pub(crate) fn open(tf_dir: &Path, map: &Path, pakfile: Vec<u8>) -> MaterialFs {
        // Pakfile names are indexed the way lookups are spelled, so a `\` or capital in the
        // map's zip still matches.
        let pak = catching(|| zip::ZipArchive::new(Cursor::new(pakfile)))
            .ok()
            .and_then(Result::ok)
            .map(|archive| {
                let index = (0..archive.len())
                    .filter_map(|i| {
                        let name = archive.name_for_index(i)?.ok()?;
                        Some((name.replace('\\', "/").to_ascii_lowercase(), i))
                    })
                    .collect();
                (archive, index)
            });
        MaterialFs {
            pak,
            loose: content_folder(tf_dir, map),
            vpks: game_vpks(tf_dir),
        }
    }

    /// The game's four VPKs alone, each that opens; no pakfile and no loose files.
    pub(crate) fn game(tf_dir: &Path) -> MaterialFs {
        MaterialFs {
            pak: None,
            loose: None,
            vpks: game_vpks(tf_dir),
        }
    }

    /// Whether nothing opened, so every read misses.
    pub(crate) fn is_empty(&self) -> bool {
        self.pak.is_none() && self.loose.is_none() && self.vpks.is_empty()
    }

    /// A file by game path (already `clean`), at most `MAX_MATERIAL_FILE` bytes.
    pub(crate) fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        self.read_capped(path, MAX_MATERIAL_FILE)
    }

    /// A file by game path (already `clean`) from the first source holding it whose declared
    /// size is at most `cap` (and `MAX_MATERIAL_FILE`); a larger entry is refused before it is
    /// read.
    pub(crate) fn read_capped(&mut self, path: &str, cap: u64) -> Option<Vec<u8>> {
        let cap = cap.min(MAX_MATERIAL_FILE);
        self.read_pak(path, cap)
            .or_else(|| self.read_loose(path, cap))
            .or_else(|| self.read_vpk(path, cap))
    }

    fn read_pak(&mut self, path: &str, cap: u64) -> Option<Vec<u8>> {
        let (archive, index) = self.pak.as_mut()?;
        let at = *index.get(path)?;
        catching(|| {
            let entry = archive.by_index(at).ok()?;
            if entry.size() > cap {
                return None;
            }
            let mut bytes = Vec::new();
            entry.take(cap + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 <= cap).then_some(bytes)
        })
        .ok()
        .flatten()
    }

    fn read_loose(&self, path: &str, cap: u64) -> Option<Vec<u8>> {
        let root = self.loose.as_deref()?;
        let file = keyvalues::resolve_ci(root, root, path)?;
        crate::fonts::read_regular_capped(&file, cap).ok().flatten()
    }

    fn read_vpk(&self, path: &str, cap: u64) -> Option<Vec<u8>> {
        self.vpks.iter().find_map(|(vpk_path, pak)| {
            let entry = pak.tree.get(path)?;
            let declared =
                u64::from(entry.dir_entry.preload_length) + u64::from(entry.dir_entry.file_length);
            if declared > cap {
                return None;
            }
            catching(|| crate::pak::read_entry(vpk_path, path, entry).ok())
                .ok()
                .flatten()
        })
    }
}

/// The search path of `map` built from its BSP bytes: its pakfile lump, its content folder and
/// the game VPKs under `tf_dir`. An unreadable pakfile lump is an empty pakfile.
pub(crate) fn map_fs(tf_dir: &Path, map: &Path, bsp: &[u8]) -> MaterialFs {
    let pakfile = read_lump(bsp, LUMP_PAKFILE, MAX_MAP_BYTES as usize).unwrap_or_default();
    MaterialFs::open(tf_dir, map, pakfile)
}

// The tf2 VPKs inside `tf_dir`, then the hl2 ones in its sibling `hl2`, each that opens.
fn game_vpks(tf_dir: &Path) -> Vec<(PathBuf, vpk::VPK)> {
    let game = tf_dir.parent().unwrap_or(tf_dir);
    TF_VPKS
        .iter()
        .map(|rel| tf_dir.join(rel))
        .chain(HL2_VPKS.iter().map(|rel| game.join(rel)))
        .filter_map(|path| crate::pak::open_vpk(&path).ok().map(|pak| (path, pak)))
        .collect()
}

/// The folder holding the map's `maps/`, when that is not `tf_dir` itself, canonicalised so
/// loose reads can be confined to it.
fn content_folder(tf_dir: &Path, map: &Path) -> Option<PathBuf> {
    let maps = map.parent()?;
    let named_maps = maps
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("maps"));
    if !named_maps {
        return None;
    }
    let folder = maps.parent()?.canonicalize().ok()?;
    let tf = tf_dir
        .canonicalize()
        .unwrap_or_else(|_| tf_dir.to_path_buf());
    (folder != tf).then_some(folder)
}

/// A VMT reduced to its shader name and its top-level text keys, keys lowercased.
struct Vmt {
    shader: String,
    keys: Vec<(String, String)>,
}

impl Vmt {
    fn get(&self, key: &str) -> Option<&str> {
        self.keys
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn set(&mut self, key: &str, value: &str) {
        self.keys.retain(|(k, _)| k != key);
        self.keys.push((key.to_owned(), value.to_owned()));
    }

    fn flag(&self, key: &str) -> bool {
        self.get(key)
            .and_then(|v| v.trim().parse::<f32>().ok())
            .is_some_and(|v| v != 0.0)
    }
}

/// `materials/<name>.vmt` resolved through `patch` includes (depth 4, cycles refused).
/// None when the VMT is missing or unreadable.
pub(crate) fn resolve(fs: &mut MaterialFs, name: &str) -> Option<Resolved> {
    let path = format!("materials/{}", clean(name)?);
    let vmt = load_vmt(fs, &path, &mut Vec::new())?;
    let base_texture = vmt
        .get("$basetexture")
        .and_then(clean)
        .map(|texture| format!("materials/{}.vtf", without_extension(&texture)));
    let surface = if vmt.shader == "water" {
        Surface::Water {
            tint: vmt
                .get("$fogcolor")
                .and_then(parse_colour)
                .unwrap_or(DEFAULT_WATER_TINT),
        }
    } else if vmt.flag("$translucent") || vmt.flag("$additive") {
        Surface::Translucent
    } else if vmt.flag("$alphatest") {
        Surface::AlphaTest
    } else if vmt.shader == "unlitgeneric" {
        Surface::Unlit
    } else {
        Surface::Opaque
    };
    Some(Resolved {
        base_texture,
        surface,
        two_sided: vmt.flag("$nocull"),
    })
}

/// `path` with any file ending on its last segment dropped, so an artist's `skin.psd` names
/// the shipped `skin.vtf`; a dot inside a folder name stays.
fn without_extension(path: &str) -> &str {
    let file = path.rfind('/').map_or(0, |slash| slash + 1);
    match path[file..].rfind('.') {
        Some(dot) if dot > 0 => &path[..file + dot],
        _ => path,
    }
}

/// A model's material `name` looked up as `materials/<cd><name>.vmt` in each cd dir in order,
/// the first that resolves winning; no dirs reads as one empty dir. The joined name is
/// cleaned, so one that climbs out of its dir with `..` is refused.
pub(crate) fn resolve_model(
    fs: &mut MaterialFs,
    cd_dirs: &[String],
    name: &str,
) -> Option<Resolved> {
    let bare = [String::new()];
    let dirs = if cd_dirs.is_empty() {
        &bare[..]
    } else {
        cd_dirs
    };
    dirs.iter().find_map(|cd| {
        // Models often root their dirs at `materials/` with a leading slash.
        let cd = cd.trim_start_matches(['\\', '/']);
        resolve(fs, &format!("{cd}{name}"))
    })
}

/// Reads the VMT at `path` (no extension), following a `patch` to its include and laying the
/// patch's `insert` and `replace` keys over it. `chain` holds the paths already on the way here.
fn load_vmt(fs: &mut MaterialFs, path: &str, chain: &mut Vec<String>) -> Option<Vmt> {
    if chain.len() > MAX_PATCH_DEPTH || chain.iter().any(|seen| seen == path) {
        return None;
    }
    chain.push(path.to_owned());
    let bytes = fs.read(&format!("{path}.vmt"))?;
    let text = String::from_utf8_lossy(&bytes);
    let file = catching(|| keyvalues::parse(&text, Platform::Windows)).ok()?;
    let first = file.pairs.first()?;
    let body = keyvalues::block(first)?;
    if !first.key.eq_ignore_ascii_case("patch") {
        return Some(Vmt {
            shader: first.key.to_ascii_lowercase(),
            keys: text_keys(body).collect(),
        });
    }
    let include = clean(keyvalues::text(body, "include")?)?;
    let mut vmt = load_vmt(fs, &include, chain)?;
    for section in ["insert", "replace"] {
        if let Some(block) = keyvalues::block_named(body, section) {
            for (key, value) in text_keys(block) {
                vmt.set(&key, &value);
            }
        }
    }
    Some(vmt)
}

fn text_keys(pairs: &[KvPair]) -> impl Iterator<Item = (String, String)> + '_ {
    pairs.iter().filter_map(|pair| match &pair.value {
        KvValue::Text(value) => Some((pair.key.to_ascii_lowercase(), value.clone())),
        KvValue::Block(_) => None,
    })
}

/// `"[r g b]"` or `"{r g b}"` as 0 to 1 floats; a colour with any channel above 1 is 0 to 255.
fn parse_colour(value: &str) -> Option<[f32; 3]> {
    let inner = value.trim();
    let inner = inner
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .or_else(|| inner.strip_prefix('{').and_then(|v| v.strip_suffix('}')))?;
    let channels: Vec<f32> = inner
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let [r, g, b] = channels[..] else {
        return None;
    };
    if ![r, g, b].iter().all(|c| c.is_finite()) {
        return None;
    }
    let scale = if [r, g, b].iter().any(|c| *c > 1.0) {
        255.0
    } else {
        1.0
    };
    Some([r, g, b].map(|c| (c / scale).clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
        out.into_inner()
    }

    fn fs_with(pak: &[(&str, &[u8])], loose: &[(&str, &[u8])]) -> (tempfile::TempDir, MaterialFs) {
        let tmp = tempfile::tempdir().unwrap();
        let tf = tmp.path().join("tf");
        let custom = tf.join("custom/mymap");
        std::fs::create_dir_all(custom.join("maps")).unwrap();
        for (path, data) in loose {
            let file = custom.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, data).unwrap();
        }
        let fs = MaterialFs::open(&tf, &custom.join("maps/m.bsp"), zip_of(pak));
        (tmp, fs)
    }

    #[test]
    fn clean_paths_are_lowercase_and_never_climb() {
        assert_eq!(clean("Dev\\Grey.VMT").as_deref(), Some("dev/grey"));
        assert_eq!(clean(" metal/wall.vtf ").as_deref(), Some("metal/wall"));
        assert_eq!(clean("../../cfg/autoexec"), None);
        assert_eq!(clean("/etc/passwd"), None);
        assert_eq!(clean("C:/x"), None);
        assert_eq!(clean(""), None);
    }

    #[test]
    fn a_capped_read_refuses_a_larger_file() {
        let big = vec![7u8; 100];
        let (_tmp, mut fs) = fs_with(
            &[("models/a.mdl", big.as_slice())],
            &[("models/b.mdl", big.as_slice())],
        );
        assert_eq!(fs.read_capped("models/a.mdl", 99), None, "pakfile");
        assert_eq!(
            fs.read_capped("models/a.mdl", 100).map(|b| b.len()),
            Some(100)
        );
        assert_eq!(fs.read_capped("models/b.mdl", 99), None, "content folder");
        assert_eq!(
            fs.read_capped("models/b.mdl", 100).map(|b| b.len()),
            Some(100)
        );
        assert_eq!(fs.read("models/a.mdl").map(|b| b.len()), Some(100));
    }

    #[test]
    fn the_pakfile_wins_over_the_maps_own_folder() {
        let (_tmp, mut fs) = fs_with(
            &[("materials/dev/grey.vmt", b"pak")],
            &[
                ("materials/dev/grey.vmt", b"loose"),
                ("materials/dev/blue.vmt", b"blue"),
            ],
        );
        assert_eq!(
            fs.read("materials/dev/grey.vmt").as_deref(),
            Some(&b"pak"[..])
        );
        assert_eq!(
            fs.read("materials/dev/blue.vmt").as_deref(),
            Some(&b"blue"[..])
        );
        assert_eq!(fs.read("materials/dev/none.vmt"), None);
    }

    #[test]
    fn pakfile_names_match_ignoring_case_and_backslashes() {
        let (_tmp, mut fs) = fs_with(&[("Materials\\Dev\\Grey.vmt", b"pak")], &[]);
        assert_eq!(
            fs.read("materials/dev/grey.vmt").as_deref(),
            Some(&b"pak"[..])
        );
    }

    #[test]
    fn a_material_resolves_its_base_texture_and_surface() {
        let (_tmp, mut fs) = fs_with(
            &[
                (
                    "materials/a.vmt",
                    b"LightmappedGeneric { \"$basetexture\" \"Dev\\Grey\" }",
                ),
                (
                    "materials/b.vmt",
                    b"\"UnlitGeneric\" { \"$basetexture\" \"x\" \"$translucent\" \"1\" }",
                ),
                (
                    "materials/c.vmt",
                    b"LightmappedGeneric { $basetexture x $alphatest 1 }",
                ),
                ("materials/d.vmt", b"UnlitGeneric { $basetexture x }"),
                ("materials/e.vmt", b"Water { $fogcolor \"{51 102 255}\" }"),
                (
                    "materials/f.vmt",
                    b"LightmappedGeneric { $basetexture \"../../x\" }",
                ),
            ],
            &[],
        );
        let mut r = |n: &str| resolve(&mut fs, n);
        assert_eq!(
            r("a"),
            Some(Resolved {
                base_texture: Some("materials/dev/grey.vtf".into()),
                surface: Surface::Opaque,
                two_sided: false,
            })
        );
        assert_eq!(r("b").unwrap().surface, Surface::Translucent);
        assert_eq!(r("c").unwrap().surface, Surface::AlphaTest);
        assert_eq!(r("d").unwrap().surface, Surface::Unlit);
        let Some(Resolved {
            base_texture: None,
            surface: Surface::Water { tint },
            ..
        }) = r("e")
        else {
            panic!("water");
        };
        assert!((tint[0] - 0.2).abs() < 1e-3 && (tint[2] - 1.0).abs() < 1e-3);
        assert_eq!(r("f").unwrap().base_texture, None);
        assert_eq!(r("missing"), None);
    }

    #[test]
    fn a_patch_takes_its_include_and_overrides_it() {
        let (_tmp, mut fs) = fs_with(
            &[
                (
                    "materials/maps/m/a_1_2_3.vmt",
                    b"patch { include \"materials/base/a.vmt\" insert { $envmap \"maps/m/c\" } replace { $basetexture other } }",
                ),
                (
                    "materials/base/a.vmt",
                    b"LightmappedGeneric { $basetexture first $translucent 1 }",
                ),
            ],
            &[],
        );
        let got = resolve(&mut fs, "maps/m/a_1_2_3").unwrap();
        assert_eq!(got.base_texture.as_deref(), Some("materials/other.vtf"));
        assert_eq!(got.surface, Surface::Translucent);
    }

    #[test]
    fn patch_cycles_and_climbing_includes_resolve_to_nothing() {
        let (_tmp, mut fs) = fs_with(
            &[
                ("materials/a.vmt", b"patch { include \"materials/b.vmt\" }"),
                ("materials/b.vmt", b"patch { include \"materials/a.vmt\" }"),
                ("materials/c.vmt", b"patch { include \"../../a.vmt\" }"),
            ],
            &[],
        );
        assert_eq!(resolve(&mut fs, "a"), None);
        assert_eq!(resolve(&mut fs, "c"), None);
    }

    #[test]
    fn a_model_material_is_searched_in_each_cd_dir_in_order() {
        let (_tmp, mut fs) = fs_with(
            &[
                (
                    "materials/models/b/skin.vmt",
                    b"VertexLitGeneric { $basetexture b }",
                ),
                (
                    "materials/models/a/skin.vmt",
                    b"VertexLitGeneric { $basetexture a $nocull 1 }",
                ),
                (
                    "materials/bare.vmt",
                    b"VertexLitGeneric { $basetexture bare $nocull 0 }",
                ),
                (
                    "materials/effects/fx.vmt",
                    b"VertexLitGeneric { $basetexture fx }",
                ),
            ],
            &[],
        );
        let dirs = |d: &[&str]| d.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let a = resolve_model(&mut fs, &dirs(&["Models\\A\\", "models/b/"]), "Skin").unwrap();
        assert_eq!(
            (a.base_texture.as_deref(), a.two_sided),
            (Some("materials/a.vtf"), true)
        );
        let b = resolve_model(&mut fs, &dirs(&["models/none/", "models/b/"]), "skin").unwrap();
        assert_eq!(
            (b.base_texture.as_deref(), b.two_sided),
            (Some("materials/b.vtf"), false)
        );
        let bare = resolve_model(&mut fs, &dirs(&["models/none/", ""]), "bare").unwrap();
        assert_eq!(
            (bare.base_texture.as_deref(), bare.two_sided),
            (Some("materials/bare.vtf"), false)
        );
        assert_eq!(
            resolve_model(&mut fs, &[], "bare"),
            resolve_model(&mut fs, &dirs(&[""]), "bare"),
            "no cd dir reads as [\"\"]"
        );
        assert!(
            resolve_model(&mut fs, &[], "bare").is_some(),
            "so the bare name is tried"
        );
        assert_eq!(
            resolve_model(&mut fs, &dirs(&["models/a/"]), "..\\..\\effects\\fx"),
            None,
            "a name may not climb out of its cd dir"
        );
        let rooted = resolve_model(&mut fs, &dirs(&["\\models\\b\\"]), "skin").unwrap();
        assert_eq!(
            rooted.base_texture.as_deref(),
            Some("materials/b.vtf"),
            "a cd dir may start with a slash"
        );
        assert_eq!(
            resolve_model(&mut fs, &dirs(&["\\models\\a\\"]), "..\\..\\effects\\fx"),
            None,
            "a slash-led cd dir still may not be climbed out of"
        );
    }

    #[test]
    fn a_base_texture_named_with_a_file_ending_drops_it() {
        let (_tmp, mut fs) = fs_with(
            &[
                (
                    "materials/p.vmt",
                    b"VertexLitGeneric { $basetexture \"a/b.psd\" }",
                ),
                (
                    "materials/q.vmt",
                    b"VertexLitGeneric { $basetexture \"v1.2/skin\" }",
                ),
            ],
            &[],
        );
        let p = resolve(&mut fs, "p").unwrap();
        assert_eq!(p.base_texture.as_deref(), Some("materials/a/b.vtf"));
        let q = resolve(&mut fs, "q").unwrap();
        assert_eq!(
            q.base_texture.as_deref(),
            Some("materials/v1.2/skin.vtf"),
            "a dot in a folder name stays"
        );
    }

    #[test]
    fn the_game_search_path_reads_no_loose_files() {
        let tmp = tempfile::tempdir().unwrap();
        let tf = tmp.path().join("tf");
        for dir in ["custom/mod/materials", "materials"] {
            let file = tf.join(dir).join("x.vmt");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"VertexLitGeneric { $basetexture x }").unwrap();
        }
        let mut fs = MaterialFs::game(&tf);
        assert!(fs.is_empty());
        assert_eq!(fs.read("materials/x.vmt"), None);
    }
}
