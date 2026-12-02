//! The map's 2D sky: the six `skybox/<name><suffix>` faces read through the map's search path
//! and fitted to a sky budget the way map textures are.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::map_textures::{MapTexture, TextureLimits, caps, read_map};
use super::materials::{MaterialFs, map_fs, resolve};
use super::mesh::sky_name_of;
use crate::error::SkyBoxError;
use crate::texture::{vtf_info, vtf_mips};

/// Face suffixes in `SkyBox::faces` order.
pub const SKY_FACES: [&str; 6] = ["rt", "lf", "bk", "ft", "up", "dn"];

/// The most bytes the six faces take together.
pub const SKY_BUDGET_BYTES: u64 = 8 * 1024 * 1024;

/// The sky's six faces in [`SKY_FACES`] order; a face that could not be read is None.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SkyBox {
    faces: [Option<MapTexture>; 6],
}

impl SkyBox {
    /// For the app's fakes.
    pub fn new(faces: [Option<MapTexture>; 6]) -> Self {
        Self { faces }
    }

    /// The faces in [`SKY_FACES`] order.
    pub fn faces(&self) -> &[Option<MapTexture>; 6] {
        &self.faces
    }

    /// The bytes every present face's mip chain takes.
    pub fn texture_bytes(&self) -> u64 {
        self.faces.iter().flatten().map(MapTexture::bytes).sum()
    }
}

/// Reads `materials/skybox/<name><suffix>.vmt` for each face through the map's pakfile and the
/// install, fitting the faces to `limits` under at most [`SKY_BUDGET_BYTES`]. A bad name, a
/// missing VMT or texture, or a broken VTF leaves that face None; an unreadable map searches the
/// install only. Blocking; `Cancelled` when `cancel` is set between faces.
pub fn load_sky_box(
    tf_dir: &Path,
    map: &Path,
    name: &str,
    limits: TextureLimits,
    cancel: &AtomicBool,
) -> Result<SkyBox, SkyBoxError> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let mut faces: [Option<MapTexture>; 6] = Default::default();
    // Only a name the mesh would have reported itself is looked up, so it never climbs or nests.
    let name = sky_name_of(Some(name)).filter(|clean| clean.eq_ignore_ascii_case(name));
    let Some(name) = name else {
        return Ok(SkyBox::new(faces));
    };
    let mut fs = match read_map(map) {
        Ok(bsp) => map_fs(tf_dir, map, &bsp),
        Err(_) => MaterialFs::game(tf_dir),
    };

    // Pass one keeps each face's texture path and header only, so six large sources are never
    // held at once; pass two re-reads each face that fits the budget.
    let mut found = Vec::new();
    for (slot, suffix) in SKY_FACES.iter().enumerate() {
        if cancelled() {
            return Err(SkyBoxError::Cancelled);
        }
        let texture = resolve(&mut fs, &format!("skybox/{name}{suffix}"))
            .and_then(|resolved| resolved.base_texture);
        let Some(path) = texture else { continue };
        let Some(info) = fs.read(&path).and_then(|bytes| vtf_info(&bytes).ok()) else {
            continue;
        };
        found.push((slot, path, info));
    }

    let infos: Vec<_> = found.iter().map(|(_, _, info)| *info).collect();
    let budget = limits.with_budget(SKY_BUDGET_BYTES.min(limits.budget_bytes()));
    for ((slot, path, _), cap) in found.into_iter().zip(caps(&infos, budget)) {
        if cancelled() {
            return Err(SkyBoxError::Cancelled);
        }
        faces[slot] = cap.and_then(|cap| {
            let bytes = fs.read(&path)?;
            vtf_mips(&bytes, cap, limits.compressed()).ok()
        });
    }
    Ok(SkyBox::new(faces))
}
