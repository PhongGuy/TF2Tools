//! Model textures: the looks of any batch of class, arms and weapon models in a chosen skin,
//! read from the game's VPKs through each model's `$cdmaterials` folders.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::map_textures::{
    MAX_RETAINED_SOURCE_BYTES, MapTexture, MaterialLook, Retained, TextureLimits, caps, read_map,
};
use super::materials::{MaterialFs, Resolved, Surface, map_fs, resolve_model};
use super::studio::StudioMaterials;
use crate::error::ModelTexturesError;
use crate::texture::{VtfInfo, vtf_info, vtf_mips};

/// The four game VPKs, opened once and held for the session.
#[non_exhaustive]
pub struct GameMaterials {
    fs: MaterialFs,
}

impl GameMaterials {
    /// Opens the tf2 and hl2 texture and misc VPKs of the install whose `tf` folder is
    /// `tf_dir`; fails with `NoInstall` when none of the four opens.
    pub fn open(tf_dir: &Path) -> Result<GameMaterials, ModelTexturesError> {
        let fs = MaterialFs::game(tf_dir);
        if fs.is_empty() {
            return Err(ModelTexturesError::NoInstall);
        }
        Ok(GameMaterials { fs })
    }

    /// The search path a map's props read: the pakfile of `map`, its own content folder, then
    /// the game VPKs under `tf_dir`. A map that cannot be read gives the VPKs alone; fails with
    /// `NoInstall` when nothing opens.
    pub fn open_map(tf_dir: &Path, map: &Path) -> Result<GameMaterials, ModelTexturesError> {
        let fs = match read_map(map) {
            Ok(bsp) => map_fs(tf_dir, map, &bsp),
            Err(_) => MaterialFs::open(tf_dir, map, Vec::new()),
        };
        if fs.is_empty() {
            return Err(ModelTexturesError::NoInstall);
        }
        Ok(GameMaterials { fs })
    }

    /// Wraps a search path already built, such as the one a map's props were read through.
    pub(crate) fn from_fs(fs: MaterialFs) -> GameMaterials {
        GameMaterials { fs }
    }
}

impl fmt::Debug for GameMaterials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GameMaterials").finish_non_exhaustive()
    }
}

/// A batch's loaded textures and one look per batch entry and slot.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ModelTextures {
    textures: Vec<MapTexture>,
    looks: Vec<Vec<MaterialLook>>,
    misses: usize,
}

impl ModelTextures {
    /// For the app's tests and fakes.
    pub fn new(textures: Vec<MapTexture>, looks: Vec<Vec<MaterialLook>>, misses: usize) -> Self {
        Self {
            textures,
            looks,
            misses,
        }
    }

    /// The loaded textures, which `MaterialLook::texture` indexes.
    pub fn textures(&self) -> &[MapTexture] {
        &self.textures
    }

    /// The looks per batch entry, then per slot (`MeshGroup::material`).
    pub fn looks(&self) -> &[Vec<MaterialLook>] {
        &self.looks
    }

    /// How many drawn slots have no texture because a material, texture or family entry is
    /// missing or refused.
    pub fn misses(&self) -> usize {
        self.misses
    }

    /// The summed bytes of every texture.
    pub fn texture_bytes(&self) -> u64 {
        self.textures.iter().map(MapTexture::bytes).sum()
    }

    /// The textures and looks, moved out.
    pub fn into_parts(self) -> (Vec<MapTexture>, Vec<Vec<MaterialLook>>) {
        (self.textures, self.looks)
    }
}

/// Loads the looks of each `(materials, skin)` in `batch` from `src`, reading only the slots
/// each model draws and fitting the textures to `limits`. Blocking. Each material resolves and
/// each texture path loads once however many entries share it; a missing piece degrades only
/// its slots. Fails with `Cancelled` when `cancel` is set between materials or textures.
pub fn load_model_textures(
    src: &mut GameMaterials,
    batch: &[(&StudioMaterials, u8)],
    limits: TextureLimits,
    cancel: &AtomicBool,
) -> Result<ModelTextures, ModelTexturesError> {
    let fs = &mut src.fs;
    let cancelled = || cancel.load(Ordering::Relaxed);

    // Materials are memoised per (cd dir list, name) and textures per path, so a material
    // shared by many entries resolves once and a VTF shared by many materials loads once.
    let mut cd_lists: HashMap<&[String], usize> = HashMap::new();
    let mut resolved: HashMap<(usize, &str), Option<Resolved>> = HashMap::new();
    let mut retained = Retained::new(MAX_RETAINED_SOURCE_BYTES);
    let mut sources: Vec<(String, Option<Vec<u8>>, VtfInfo)> = Vec::new();
    let mut by_path: HashMap<String, Option<usize>> = HashMap::new();
    // Per entry and slot: None for an unused slot, else the source index (None when missed)
    // and how the slot is drawn.
    let mut picks: Vec<Vec<Option<Pick>>> = Vec::with_capacity(batch.len());
    let mut misses = 0;
    for &(materials, skin) in batch {
        let next = cd_lists.len();
        let cd = *cd_lists.entry(materials.cd_dirs()).or_insert(next);
        let mut row = Vec::with_capacity(materials.slot_count());
        for slot in 0..materials.slot_count() {
            if !materials.used(slot) {
                row.push(None);
                continue;
            }
            let Some(name) = materials.material(skin, slot) else {
                misses += 1;
                row.push(Some(Pick::missed()));
                continue;
            };
            let found = match resolved.get(&(cd, name)) {
                Some(found) => found.clone(),
                None => {
                    if cancelled() {
                        return Err(ModelTexturesError::Cancelled);
                    }
                    let found = resolve_model(fs, materials.cd_dirs(), name);
                    resolved.insert((cd, name), found.clone());
                    found
                }
            };
            let Some(found) = found else {
                misses += 1;
                row.push(Some(Pick::missed()));
                continue;
            };
            let source = found.base_texture.map(|path| {
                *by_path.entry(path).or_insert_with_key(|path| {
                    let bytes = fs.read(path)?;
                    let info = vtf_info(&bytes).ok()?;
                    sources.push((path.clone(), retained.keep(bytes), info));
                    Some(sources.len() - 1)
                })
            });
            if source == Some(None) {
                misses += 1;
            }
            row.push(Some(Pick {
                source: source.flatten(),
                surface: found.surface,
                two_sided: found.two_sided,
            }));
        }
        picks.push(row);
    }

    // Extract each kept source under its cap; a failed extraction misses every look using it,
    // and a source past the retain cap is read again.
    let infos: Vec<VtfInfo> = sources.iter().map(|(_, _, info)| *info).collect();
    let mut textures = Vec::new();
    let mut slots: Vec<Result<Option<u32>, ()>> = Vec::with_capacity(sources.len());
    for ((path, bytes, _), cap) in sources.into_iter().zip(caps(&infos, limits)) {
        if cancelled() {
            return Err(ModelTexturesError::Cancelled);
        }
        let Some(cap) = cap else {
            slots.push(Ok(None));
            continue;
        };
        let mips = bytes
            .or_else(|| fs.read(&path))
            .and_then(|bytes| vtf_mips(&bytes, cap, limits.compressed()).ok());
        slots.push(match mips {
            Some(texture) => {
                textures.push(texture);
                Ok(Some(textures.len() as u32 - 1))
            }
            None => Err(()),
        });
    }

    let looks = picks
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|pick| {
                    let Some(pick) = pick else {
                        return MaterialLook::new(None, Surface::Opaque);
                    };
                    let texture = match pick.source.map(|s| slots[s]) {
                        Some(Err(())) => {
                            misses += 1;
                            None
                        }
                        Some(Ok(texture)) => texture,
                        None => None,
                    };
                    MaterialLook::new(texture, pick.surface).with_two_sided(pick.two_sided)
                })
                .collect()
        })
        .collect();
    Ok(ModelTextures::new(textures, looks, misses))
}

// One drawn slot before its texture is extracted.
struct Pick {
    source: Option<usize>,
    surface: Surface,
    two_sided: bool,
}

impl Pick {
    fn missed() -> Self {
        Pick {
            source: None,
            surface: Surface::Opaque,
            two_sided: false,
        }
    }
}
