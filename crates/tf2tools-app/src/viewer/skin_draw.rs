//! The players' RED and BLU skins: one batch of textures and looks read from a TF2 folder,
//! indexed by class and team.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use tf2tools_core::{
    ClassRig, GameMaterials, MapTexture, ModelTextures, StudioMaterials, StudioPak, Surface, Team,
    TextureLimits, TfClass, load_model_textures,
};

use super::gpu_texture;
use super::renderer::Command;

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

/// The player skin load in flight. Each `start` runs the loader on a `viewer-skins` thread that
/// loops its result back as `Command::SkinsDone` tagged with its generation, so a result that a
/// newer start overtook is recognised and dropped.
pub(crate) struct SkinLoads {
    loader: SkinLoader,
    loopback: mpsc::Sender<Command>,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

impl SkinLoads {
    pub(crate) fn new(loader: SkinLoader, loopback: mpsc::Sender<Command>) -> Self {
        Self {
            loader,
            loopback,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Makes the load in flight stale and tells its loader to stop early.
    pub(crate) fn forget(&mut self) {
        self.generation += 1;
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Starts loading `tf_dir`'s player skins under `limits`, forgetting any older load.
    pub(crate) fn start(&mut self, tf_dir: PathBuf, limits: TextureLimits) {
        self.forget();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        let generation = self.generation;
        let (loader, loopback) = (Arc::clone(&self.loader), self.loopback.clone());
        let spawned = std::thread::Builder::new()
            .name("viewer-skins".into())
            .spawn(move || {
                let result = crate::crash::catching(|| loader(&tf_dir, limits, &cancel))
                    .unwrap_or_else(|payload| Err(crate::crash::panic_text(payload.as_ref())));
                let _ = loopback.send(Command::SkinsDone { generation, result });
            });
        // Without a thread the load fails at once, so the viewer still hears that it is over.
        if let Err(error) = spawned {
            let result = Err(format!("no skin thread: {error}"));
            let _ = self
                .loopback
                .send(Command::SkinsDone { generation, result });
        }
    }

    /// Whether a result from `generation` belongs to the newest load.
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }
}

/// Material kinds as the skinned shader reads them; water and unlit draw opaque on a model.
const KIND_OPAQUE: u32 = 0;
const KIND_ALPHA_TEST: u32 = 1;
const KIND_TRANSLUCENT: u32 = 2;

/// One material slot on the GPU: its group when its texture is present and uploaded, else
/// `None`, which draws flat.
#[expect(dead_code, reason = "the textured model draw reads the looks")]
pub(crate) struct LookGroup {
    pub(crate) group: Option<wgpu::BindGroup>,
    pub(crate) kind: u32,
    pub(crate) two_sided: bool,
}

/// The player skins on the GPU: each texture uploaded once, then a group per (entry, slot).
pub(crate) struct GpuSkins {
    _textures: Vec<Option<wgpu::Texture>>,
    #[expect(dead_code, reason = "the textured model draw reads the looks")]
    pub(crate) looks: Vec<Vec<LookGroup>>,
    pub(crate) bytes: u64,
}

impl GpuSkins {
    /// Uploads `skins`; a texture the device refuses leaves its slots flat.
    pub(crate) fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        skins: &ModelSkins,
    ) -> Self {
        let textures: Vec<Option<wgpu::Texture>> = skins
            .textures
            .iter()
            .map(|texture| gpu_texture::upload(device, queue, texture, "viewer player skin"))
            .collect();
        let views: Vec<Option<wgpu::TextureView>> = textures
            .iter()
            .map(|t| t.as_ref().map(|t| t.create_view(&Default::default())))
            .collect();
        let looks = skins
            .looks
            .iter()
            .map(|row| {
                row.iter()
                    .map(|look| {
                        let kind = match look.surface {
                            Surface::AlphaTest => KIND_ALPHA_TEST,
                            Surface::Translucent => KIND_TRANSLUCENT,
                            Surface::Opaque | Surface::Water { .. } | Surface::Unlit => KIND_OPAQUE,
                            // A surface kind added later draws opaque until models learn it.
                            _ => KIND_OPAQUE,
                        };
                        let view = look
                            .texture
                            .and_then(|i| views.get(i as usize))
                            .and_then(Option::as_ref);
                        LookGroup {
                            group: view.map(|view| {
                                gpu_texture::material_group(device, layout, view, sampler, kind)
                            }),
                            kind,
                            two_sided: look.two_sided,
                        }
                    })
                    .collect()
            })
            .collect();
        Self {
            _textures: textures,
            looks,
            bytes: skins.bytes(),
        }
    }
}
