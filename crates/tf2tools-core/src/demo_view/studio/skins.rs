//! A model's texture names, `$cdmaterials` folders and skin families.

use crate::demo_view::studio::MAX_TABLE;
use crate::demo_view::studio::bytes::Bytes;
use crate::demo_view::studio::mesh::RigMesh;
use crate::error::RigLoadError;

const TEXTURE_BYTES: usize = 64;
/// Most skin families one model may hold.
pub(crate) const MAX_FAMILIES: usize = 64;
/// Most skin references (material slots) one family may hold.
pub(crate) const MAX_SKIN_REFS: usize = 128;
/// Most `$cdmaterials` folders one model may name.
pub(crate) const MAX_CD_DIRS: usize = 32;

/// What a model's materials are called: its texture names, the folders they are looked up in,
/// and each skin family's slot-to-texture table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StudioMaterials {
    names: Vec<String>,
    cd_dirs: Vec<String>,
    /// Empty means one identity family over `names`.
    families: Vec<Vec<u16>>,
    used: Vec<bool>,
}

impl StudioMaterials {
    /// For tests and fakes. An empty `families` is one identity family over `names`; a family
    /// entry past `names` reads as no material; a slot past `used` is unused.
    pub fn new(
        names: Vec<String>,
        cd_dirs: Vec<String>,
        families: Vec<Vec<u16>>,
        used: Vec<bool>,
    ) -> Self {
        StudioMaterials {
            names,
            cd_dirs,
            families,
            used,
        }
    }

    /// The texture names as stored.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The `$cdmaterials` folders as stored, in search order.
    pub fn cd_dirs(&self) -> &[String] {
        &self.cd_dirs
    }

    /// How many skin families the model has, at least 1.
    pub fn family_count(&self) -> usize {
        self.families.len().max(1)
    }

    /// How many skin references (slots) a family holds, which `MeshGroup::material` indexes.
    pub fn slot_count(&self) -> usize {
        self.families.first().map_or(self.names.len(), Vec::len)
    }

    /// The texture name slot `slot` shows in skin `skin`; a skin past the last family takes
    /// the last.
    pub fn material(&self, skin: u8, slot: usize) -> Option<&str> {
        self.texture_index(skin, slot)
            .map(|t| self.names[t].as_str())
    }

    /// Whether the LOD 0 default-body mesh draws slot `slot`.
    pub fn used(&self, slot: usize) -> bool {
        self.used.get(slot).copied().unwrap_or(false)
    }

    /// The index into `names` slot `slot` shows in skin `skin`, under the same clamp as
    /// `material`.
    pub(crate) fn texture_index(&self, skin: u8, slot: usize) -> Option<usize> {
        let texture = match self.families.len() {
            0 => slot,
            n => usize::from(*self.families[usize::from(skin).min(n - 1)].get(slot)?),
        };
        (texture < self.names.len()).then_some(texture)
    }

    /// These materials with `used` set from the slots `mesh`'s groups draw.
    pub(crate) fn with_used(mut self, mesh: &RigMesh) -> Self {
        self.used = vec![false; self.slot_count()];
        for group in mesh.groups() {
            if let Some(used) = self.used.get_mut(group.material()) {
                *used = true;
            }
        }
        self
    }

    /// Heap bytes held: the names, folders, family rows and used flags.
    pub(crate) fn heap_bytes(&self) -> usize {
        let strings = |v: &Vec<String>| {
            v.capacity() * size_of::<String>() + v.iter().map(String::capacity).sum::<usize>()
        };
        strings(&self.names)
            + strings(&self.cd_dirs)
            + self.families.capacity() * size_of::<Vec<u16>>()
            + self
                .families
                .iter()
                .map(|f| f.capacity() * size_of::<u16>())
                .sum::<usize>()
            + self.used.capacity()
    }
}

/// Names, cd dirs and every family. Families over 64, references over 128 or cd dirs over 32
/// are TooLarge; a negative count, an entry naming no texture or a table past the end is
/// Malformed.
pub(crate) fn read_skins(b: &Bytes<'_>) -> Result<StudioMaterials, RigLoadError> {
    let textures = b.table(0, b.i32(208)?, b.i32(204)?, TEXTURE_BYTES, MAX_TABLE)?;
    let names: Vec<String> = (0..textures.count)
        .map(|i| {
            let at = textures.at(i);
            b.cstr(at, b.i32(at)?)
        })
        .collect::<Result<_, _>>()?;

    // Each cd dir entry is a file offset to its string, not one relative to the entry.
    let dirs = b.table(0, b.i32(216)?, b.i32(212)?, 4, MAX_CD_DIRS)?;
    let cd_dirs = (0..dirs.count)
        .map(|i| b.cstr(0, b.i32(dirs.at(i))?))
        .collect::<Result<_, _>>()?;

    // The families-by-refs i16 grid; caps come first so a huge grid is TooLarge, not an overrun.
    let families = b.i32(224)?;
    let refs = b.i32(220)?;
    if families < 0 || refs < 0 {
        return Err(b.malformed(format!("a skin grid of {families} by {refs}")));
    }
    let (families, refs) = (families as usize, refs as usize);
    if families > MAX_FAMILIES || refs > MAX_SKIN_REFS {
        return Err(b.too_large());
    }
    let rows = if families == 0 || refs == 0 {
        Vec::new()
    } else {
        let grid = b.table(
            0,
            b.i32(228)?,
            (families * refs) as i32,
            2,
            MAX_FAMILIES * MAX_SKIN_REFS,
        )?;
        (0..families)
            .map(|f| {
                (0..refs)
                    .map(|r| {
                        let s = b.i16(grid.at(f * refs + r))?;
                        u16::try_from(s)
                            .ok()
                            .filter(|&t| usize::from(t) < names.len())
                            .ok_or_else(|| {
                                b.malformed(format!("skin {f} entry {r} names texture {s}"))
                            })
                    })
                    .collect::<Result<Vec<u16>, _>>()
            })
            .collect::<Result<_, _>>()?
    };
    Ok(StudioMaterials::new(names, cd_dirs, rows, Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::studio::fixture::MdlSpec;
    use crate::demo_view::studio::mdl::MdlFile;

    fn parse(bytes: Vec<u8>) -> Result<MdlFile, RigLoadError> {
        MdlFile::parse("models/weapons/c_models/c_x.mdl", bytes)
    }

    fn skinned() -> MdlSpec {
        MdlSpec {
            textures: vec![
                "c_medigun",
                "c_medigun_blue",
                "..\\..\\effects\\invulnfx_red",
            ],
            skin0: vec![0, 2],
            more_skins: vec![vec![1, 2], vec![2, 2]],
            cd_dirs: vec!["Models\\Weapons\\C_Items\\", ""],
            ..MdlSpec::new()
        }
    }

    fn patched(mut bytes: Vec<u8>, at: usize, v: i32) -> Vec<u8> {
        bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
        bytes
    }

    #[test]
    fn every_family_and_cd_dir_is_read() {
        let m = parse(skinned().bytes()).unwrap().materials;
        assert_eq!(
            m.names(),
            [
                "c_medigun",
                "c_medigun_blue",
                "..\\..\\effects\\invulnfx_red"
            ]
        );
        assert_eq!(m.cd_dirs(), ["Models\\Weapons\\C_Items\\", ""]);
        assert_eq!((m.family_count(), m.slot_count()), (3, 2));
        assert_eq!(m.material(0, 0), Some("c_medigun"));
        assert_eq!(m.material(1, 0), Some("c_medigun_blue"));
        assert_eq!(m.material(0, 1), Some("..\\..\\effects\\invulnfx_red"));
        assert_eq!(
            m.material(200, 0),
            m.material(2, 0),
            "a skin past the last family takes the last"
        );
        assert_eq!(m.material(0, 2), None, "there is no slot 2");
    }

    #[test]
    fn a_model_without_families_shows_its_textures_in_order() {
        let m = parse(
            MdlSpec {
                textures: vec!["a", "b"],
                ..MdlSpec::new()
            }
            .bytes(),
        )
        .unwrap()
        .materials;
        assert_eq!((m.family_count(), m.slot_count()), (1, 2));
        assert_eq!((m.material(0, 1), m.material(1, 1)), (Some("b"), Some("b")));
    }

    #[test]
    fn a_family_entry_naming_no_texture_is_malformed() {
        let mut past = skinned();
        past.more_skins[1][0] = 3;
        assert!(matches!(
            parse(past.bytes()),
            Err(RigLoadError::Malformed { .. })
        ));
        let mut negative = skinned();
        negative.more_skins[0][1] = -1;
        assert!(matches!(
            parse(negative.bytes()),
            Err(RigLoadError::Malformed { .. })
        ));
    }

    #[test]
    fn families_references_and_cd_dirs_are_capped() {
        for (at, v) in [(224, 65), (220, 129), (212, 33)] {
            assert!(
                matches!(
                    parse(patched(skinned().bytes(), at, v)),
                    Err(RigLoadError::TooLarge { .. })
                ),
                "{at} = {v}"
            );
        }
        for (at, v) in [(224, -1), (212, -1)] {
            assert!(
                matches!(
                    parse(patched(skinned().bytes(), at, v)),
                    Err(RigLoadError::Malformed { .. })
                ),
                "{at} = {v}"
            );
        }
    }

    #[test]
    fn a_cd_dir_offset_outside_the_file_is_malformed() {
        let bytes = skinned().bytes();
        let dirs = i32::from_le_bytes(bytes[216..220].try_into().unwrap()) as usize;
        let len = bytes.len() as i32;
        assert!(matches!(
            parse(patched(bytes, dirs, len + 10)),
            Err(RigLoadError::Malformed { .. })
        ));
    }
}
