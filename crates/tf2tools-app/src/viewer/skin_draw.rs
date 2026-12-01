//! The players' RED and BLU skins: one batch of textures and looks read from a TF2 folder,
//! indexed by class and team.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tf2tools_core::{
    ClassRig, GameMaterials, MapTexture, ModelTextures, StudioMaterials, StudioPak, Surface, Team,
    TextureLimits, TfClass, load_model_textures,
};

/// Batch entries: nine classes, each in RED then BLU.
pub const SKIN_ENTRIES: usize = 18;
/// The player skins' texture budget.
pub const PLAYER_SKIN_BUDGET: u64 = 40 << 20;
/// The longest side a player skin texture keeps.
pub const PLAYER_SKIN_SIDE: u32 = 1024;

/// How one material slot draws: its texture's index in `ModelSkins::textures`, if any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinLook {
    pub texture: Option<u32>,
    pub surface: Surface,
    pub two_sided: bool,
}

/// Textures and, per batch entry, one look per material slot.
#[derive(Debug, Clone, Default)]
pub struct ModelSkins {
    pub textures: Vec<MapTexture>,
    pub looks: Vec<Vec<SkinLook>>,
}

impl ModelSkins {
    /// The summed bytes of every texture.
    pub fn bytes(&self) -> u64 {
        self.textures.iter().map(MapTexture::bytes).sum()
    }

    /// Core's batch result, moved into the app's own fields.
    pub fn from_core(textures: ModelTextures) -> ModelSkins {
        let (textures, looks) = textures.into_parts();
        let looks = looks
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|look| SkinLook {
                        texture: look.texture(),
                        surface: look.surface(),
                        two_sided: look.two_sided(),
                    })
                    .collect()
            })
            .collect();
        ModelSkins { textures, looks }
    }
}

/// Loads the 18 player skins from a `tf` folder; blocking; the error is the log line.
pub type SkinLoader =
    Arc<dyn Fn(&Path, TextureLimits, &AtomicBool) -> Result<ModelSkins, String> + Send + Sync>;

/// Entry `2 * (index in TfClass::ALL) + (0 RED, 1 BLU)`; None for a class outside `ALL`.
pub fn skin_entry(class: TfClass, team: Team) -> Option<usize> {
    let index = TfClass::ALL.iter().position(|c| *c == class)?;
    Some(2 * index + usize::from(team != Team::Red))
}

/// The game's materials and each class's material table, in `TfClass::ALL` order, `None` for
/// a class whose rig failed.
pub struct SkinSources {
    pub materials: GameMaterials,
    pub sets: Vec<Option<StudioMaterials>>,
}

/// Opens the folder's model pak and material VPKs, then reads each class's material table by
/// loading its rig and dropping it. Fails on a missing install or when `cancel` is set.
pub fn skin_sources(tf_dir: &Path, cancel: &AtomicBool) -> Result<SkinSources, String> {
    let pak = StudioPak::open(tf_dir).map_err(|e| e.to_string())?;
    let materials = GameMaterials::open(tf_dir).map_err(|e| e.to_string())?;
    let mut sets = Vec::with_capacity(TfClass::ALL.len());
    for class in TfClass::ALL {
        if cancel.load(Ordering::Relaxed) {
            return Err("the player skins were cancelled".to_owned());
        }
        match ClassRig::load_from(&pak, class) {
            Ok(rig) => sets.push(Some(rig.materials().clone())),
            Err(error) => {
                tracing::warn!(?class, %error, "the demo viewer draws this class without its skin");
                sets.push(None);
            }
        }
    }
    Ok(SkinSources { materials, sets })
}

/// Loads every loaded class's RED and BLU skin in one batch fitted to `limits`; a failed class
/// keeps two empty look lists, so `looks.len() == SKIN_ENTRIES`.
pub fn skin_batch(
    sources: &mut SkinSources,
    limits: TextureLimits,
    cancel: &AtomicBool,
) -> Result<ModelSkins, String> {
    let batch: Vec<(&StudioMaterials, u8)> = sources
        .sets
        .iter()
        .flatten()
        .flat_map(|set| [(set, 0), (set, 1)])
        .collect();
    let loaded = load_model_textures(&mut sources.materials, &batch, limits, cancel)
        .map_err(|e| e.to_string())?;
    let ModelSkins { textures, looks } = ModelSkins::from_core(loaded);

    // Spread the loaded classes' rows back over all nine, leaving failed classes empty.
    let mut rows = looks.into_iter();
    let mut spread = Vec::with_capacity(SKIN_ENTRIES);
    for set in &sources.sets {
        for _ in 0..2 {
            spread.push(match set {
                Some(_) => rows.next().unwrap_or_default(),
                None => Vec::new(),
            });
        }
    }
    spread.resize_with(SKIN_ENTRIES, Vec::new);
    Ok(ModelSkins {
        textures,
        looks: spread,
    })
}

/// `skin_sources` then `skin_batch`.
pub fn core_skins() -> SkinLoader {
    Arc::new(|tf_dir, limits, cancel| {
        let mut sources = skin_sources(tf_dir, cancel)?;
        skin_batch(&mut sources, limits, cancel)
    })
}
