//! The wgpu renderer: its own device on a worker thread, drawing offscreen into a BGRA target
//! and reading each frame back into a `RenderImage`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gpui_kit::RenderImage;
use tf2tools_core::{
    AnimInput, MapMesh, MapProps, MapTextures, MoverPose, SkyBox, StudioMaterials, Team,
    TextureLimits, TfClass, WeaponModels,
};
use wgpu::util::DeviceExt as _;

use super::gpu_texture;
use super::held::{GpuHeld, Held, ModelCaps, Weapons};
use super::map_draw::{
    MapLayouts, MapPipelines, MapScene, TextureLoader, TextureLoads, core_textures,
};
use super::math::{
    LookBatches, dynamic_batches, eye_of, mover_vertices, padded_row_bytes, player_box_vertices,
    projectile_vertices, sky_view_proj, unpad_rows,
};
use super::model_cache::texture_side;
use super::prop_draw::{
    DynamicLoads, DynamicResult, GpuProps, PropLoader, PropPipelines, PropSet, core_props,
};
use super::prop_pack::PropPack;
use super::rig::{self, ModelLoader, Rig, RigLoader, core_models, rigs_only};
use super::skin_draw::{
    self, GpuSkins, ModelSkins, PLAYER_SKIN_BUDGET, PLAYER_SKIN_SIDE, SkinLoader, SkinLoads,
    SkinPipelines, core_skins,
};
use super::sky_draw::{SkyCube, SkyLoader, SkyLoads, core_sky};
use super::viewmodel::{GpuArms, ViewRig, ViewmodelPass};
use super::{
    DrawRequest, FrameStats, PlayerBox, PlayerDraw, ProjectileShot, PropDraw, RenderEvent,
    RendererError, RendererFactory, SceneRenderer, skin,
};

pub(crate) const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// `[position; 3, normal or colour; 3]` as f32, for mover and box vertices alike.
const VERTEX_STRIDE: u64 = 24;
/// The view-projection, then the light direction as a vec4.
pub(crate) const UNIFORM_BYTES: u64 = 80;
const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.08,
    g: 0.09,
    b: 0.11,
    a: 1.0,
};

// Doors, lifts and trains: untextured and unlit, in the flat grey the whole map once drew.
const MOVER_SHADER: &str = r"
struct Uniforms { view_proj: mat4x4<f32>, light: vec4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;

struct Out { @builtin(position) pos: vec4<f32>, @location(0) normal: vec3<f32> };

@vertex
fn vs(@location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>) -> Out {
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(pos, 1.0);
    out.normal = normal;
    return out;
}

// Two-sided: a face lit from behind shades like its front.
@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let shade = 0.35 + 0.65 * abs(dot(normalize(in.normal), u.light.xyz));
    return vec4<f32>(vec3<f32>(0.55 * shade), 1.0);
}
";

// Flat-shaded boxes: the face normal comes from screen-space derivatives of the world
// position, and the sRGB vertex colour is linearised for the sRGB target.
const BOX_SHADER: &str = r"
struct Uniforms { view_proj: mat4x4<f32>, light: vec4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn vs(@location(0) pos: vec3<f32>, @location(1) color: vec3<f32>) -> Out {
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(pos, 1.0);
    out.world = pos;
    out.color = color;
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let normal = normalize(cross(dpdx(in.world), dpdy(in.world)));
    let shade = 0.35 + 0.65 * abs(dot(normal, u.light.xyz));
    return vec4<f32>(pow(in.color, vec3<f32>(2.2)) * shade, 1.0);
}
";

// Every worker spawned and not yet joined, so app quit can stop them and wait for their device
// teardown, and a new worker can wait for older ones that are closing.
static WORKERS: Mutex<Vec<Worker>> = Mutex::new(Vec::new());
static NEXT_WORKER: AtomicU64 = AtomicU64::new(0);
/// How long a new worker waits for closing ones before it creates its device anyway.
const TEARDOWN_WAIT: Duration = Duration::from_secs(2);

struct Worker {
    id: u64,
    handle: JoinHandle<()>,
    commands: mpsc::Sender<Command>,
    closing: Arc<AtomicBool>,
}

pub(crate) enum Command {
    LoadScene(Arc<MapMesh>),
    LoadModels(PathBuf),
    LoadWeapons(PathBuf, Arc<WeaponModels>),
    LoadTextures {
        tf_dir: PathBuf,
        map: PathBuf,
    },
    RigDone {
        generation: u64,
        class: TfClass,
        rig: Result<Arc<dyn Rig>, String>,
    },
    WeaponDone {
        generation: u64,
        path: String,
        held: Result<Arc<dyn Held>, String>,
    },
    TexturesDone {
        generation: u64,
        result: Result<MapTextures, String>,
    },
    ArmsDone {
        generation: u64,
        class: TfClass,
        arms: Result<Arc<dyn ViewRig>, String>,
    },
    SkinsDone {
        generation: u64,
        result: Result<ModelSkins, String>,
    },
    ModelTexturesDone {
        generation: u64,
        path: String,
        side: u32,
        result: Result<ModelSkins, String>,
    },
    PropsDone {
        generation: u64,
        result: Result<PropPack, String>,
    },
    PropTexturesDone {
        generation: u64,
        result: Result<ModelSkins, String>,
    },
    LoadDynamicProps {
        models: Arc<[String]>,
        looks: Arc<[(u32, u8)]>,
    },
    DynamicPropsDone {
        generation: u64,
        result: DynamicResult,
    },
    SkyDone {
        generation: u64,
        result: Result<SkyBox, String>,
    },
    Draw(DrawRequest),
    Stop,
}

enum RigSlot {
    Unasked,
    Loading,
    Ready(GpuRig),
    Failed,
}

// A class's first-person arms, asked for by the first draw that shows that class's view.
enum ArmsSlot {
    Unasked,
    Loading,
    Ready(GpuArms),
    Failed,
}

// A loaded rig with its skinned mesh uploaded once.
struct GpuRig {
    rig: Arc<dyn Rig>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
}

impl GpuRig {
    fn upload(device: &wgpu::Device, rig: Arc<dyn Rig>) -> Self {
        let (vertices, indices) = upload_mesh(device, rig.mesh());
        Self {
            rig,
            vertices,
            indices,
        }
    }
}

/// A skinned mesh's vertex and index buffers.
pub(crate) fn upload_mesh(
    device: &wgpu::Device,
    mesh: &skin::SkinMesh,
) -> (wgpu::Buffer, wgpu::Buffer) {
    let index_bytes: Vec<u8> = mesh
        .indices()
        .iter()
        .flat_map(|i| i.to_ne_bytes())
        .collect();
    let buffer = |label, contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage,
        })
    };
    let vertices = buffer(
        "viewer model vertices",
        mesh.vertex_bytes(),
        wgpu::BufferUsages::VERTEX,
    );
    let indices = buffer(
        "viewer model indices",
        &index_bytes,
        wgpu::BufferUsages::INDEX,
    );
    (vertices, indices)
}

// A class's arms in the cache ledger; never a weapon path, which always starts `models/`.
fn arms_key(class: TfClass) -> Option<&'static str> {
    Some(match class {
        TfClass::Scout => "arms/Scout",
        TfClass::Soldier => "arms/Soldier",
        TfClass::Pyro => "arms/Pyro",
        TfClass::Demoman => "arms/Demoman",
        TfClass::Heavy => "arms/Heavy",
        TfClass::Engineer => "arms/Engineer",
        TfClass::Medic => "arms/Medic",
        TfClass::Sniper => "arms/Sniper",
        TfClass::Spy => "arms/Spy",
        _ => return None,
    })
}

fn class_index(class: TfClass) -> Option<usize> {
    TfClass::ALL.iter().position(|c| *c == class)
}

// What the render worker asks the loader thread for, served in order.
enum Want {
    Rig(TfClass),
    Weapon(String),
    Arms(TfClass),
    /// Both team skins of a model, entry 0 RED and 1 BLU, at the side `limits` caps.
    Textures {
        path: String,
        side: u32,
        materials: Arc<StudioMaterials>,
        skins: [u8; 2],
        limits: TextureLimits,
    },
}

// Where models come from, what each class has and the folder's weapons. `epoch` moves whenever a
// class or weapon settles, a table arrives or the folder changes, and keys the players' split, so
// neither boxes nor palettes outlive a model change. The arms slots leave `epoch` alone, since
// the viewmodel is no part of the players' split.
struct Models {
    loader: ModelLoader,
    loopback: mpsc::Sender<Command>,
    requests: Option<mpsc::Sender<Want>>,
    caps: ModelCaps,
    // Set when the folder changes, so the old folder's texture load stops early.
    cancel: Arc<AtomicBool>,
    generation: u64,
    folder: Option<PathBuf>,
    slots: [RigSlot; 9],
    weapons: Weapons,
    arms: [ArmsSlot; 9],
    epoch: u64,
}

impl Models {
    fn new(loader: ModelLoader, loopback: mpsc::Sender<Command>, caps: ModelCaps) -> Self {
        Self {
            loader,
            loopback,
            requests: None,
            caps,
            cancel: Arc::new(AtomicBool::new(false)),
            generation: 0,
            folder: None,
            slots: std::array::from_fn(|_| RigSlot::Unasked),
            weapons: Weapons::new(caps),
            arms: std::array::from_fn(|_| ArmsSlot::Unasked),
            epoch: 0,
        }
    }

    // A new folder forgets every rig, weapon and set of arms. Dropping the old request sender
    // ends the old thread after its current load, and that load's result carries the old
    // generation, so `done` drops it.
    // The thread opens the folder's one source first; if that fails, every request gets its error.
    fn load(&mut self, tf_dir: PathBuf) {
        self.generation += 1;
        self.epoch += 1;
        self.slots = std::array::from_fn(|_| RigSlot::Unasked);
        self.weapons = Weapons::new(self.caps);
        self.arms = std::array::from_fn(|_| ArmsSlot::Unasked);
        self.folder = Some(tf_dir.clone());
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel);
        let (requests, wanted) = mpsc::channel::<Want>();
        let (loader, loopback) = (Arc::clone(&self.loader), self.loopback.clone());
        let generation = self.generation;
        let spawned = std::thread::Builder::new()
            .name("viewer-rigs".into())
            .spawn(move || {
                let mut source = crate::crash::catching(|| loader(&tf_dir))
                    .unwrap_or_else(|payload| Err(crate::crash::panic_text(payload.as_ref())));
                if let Err(error) = &source {
                    tracing::warn!(%error, "the demo viewer could not open this folder's models; every class stays a box");
                }
                for want in wanted {
                    let done = match want {
                        Want::Rig(class) => Command::RigDone {
                            generation,
                            class,
                            rig: serve_want(&mut source, |source| source.rig(class)),
                        },
                        Want::Weapon(path) => Command::WeaponDone {
                            generation,
                            held: serve_want(&mut source, |source| source.weapon(&path)),
                            path,
                        },
                        Want::Arms(class) => Command::ArmsDone {
                            generation,
                            class,
                            arms: serve_want(&mut source, |source| source.arms(class)),
                        },
                        Want::Textures {
                            path,
                            side,
                            materials,
                            skins,
                            limits,
                        } => Command::ModelTexturesDone {
                            generation,
                            result: serve_want(&mut source, |source| {
                                source.textures(&path, &materials, skins, limits, &cancel)
                            }),
                            path,
                            side,
                        },
                    };
                    if loopback.send(done).is_err() {
                        return;
                    }
                }
            });
        self.requests = match spawned {
            Ok(_) => Some(requests),
            Err(error) => {
                tracing::warn!(%error, "the demo viewer could not start its rig loader; every class stays a box");
                None
            }
        };
    }

    // The class's slot index when its rig is ready; an unasked class is asked for once. Without
    // a folder nothing is.
    fn ready(&mut self, class: TfClass) -> Option<usize> {
        let index = class_index(class)?;
        let slot = &mut self.slots[index];
        match slot {
            RigSlot::Ready(_) => Some(index),
            RigSlot::Unasked => {
                if self
                    .requests
                    .as_ref()
                    .is_some_and(|r| r.send(Want::Rig(class)).is_ok())
                {
                    *slot = RigSlot::Loading;
                }
                None
            }
            RigSlot::Loading | RigSlot::Failed => None,
        }
    }

    // Asks for a class's arms the first time a draw shows its view; without a folder nothing is.
    fn want_arms(&mut self, class: TfClass) {
        let Some(slot) = class_index(class).map(|i| &mut self.arms[i]) else {
            return;
        };
        if matches!(slot, ArmsSlot::Unasked)
            && (self.requests.as_ref()).is_some_and(|r| r.send(Want::Arms(class)).is_ok())
        {
            *slot = ArmsSlot::Loading;
        }
    }

    // Keeps the current folder's arms result, uploaded; an older folder's is dropped unsent.
    fn arms_done(
        &mut self,
        generation: u64,
        class: TfClass,
        arms: Result<Arc<dyn ViewRig>, String>,
        device: &wgpu::Device,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        let Some(i) = class_index(class).filter(|_| generation == self.generation) else {
            return;
        };
        let loaded = match arms {
            Ok(arms) => {
                self.arms[i] = ArmsSlot::Ready(GpuArms::upload(device, arms));
                true
            }
            Err(error) => {
                tracing::warn!(?class, %error, "the demo viewer shows no first-person arms for this class");
                self.arms[i] = ArmsSlot::Failed;
                false
            }
        };
        let _ = events.try_send(RenderEvent::ArmsLoaded { class, loaded });
    }

    // A table read for another folder than the last one named is stale and dropped.
    fn set_weapons(&mut self, tf_dir: &Path, table: Arc<WeaponModels>) {
        if self.folder.as_deref() == Some(tf_dir) {
            self.weapons.set_table(table);
            self.epoch += 1;
        }
    }

    // Asks for the weapon a ready body holds when it is new to this folder.
    fn want_weapon(&mut self, input: &AnimInput) {
        let path = self.weapons.wanted(input);
        self.ask_weapon(path);
    }

    // Sends a path `Weapons` says is wanted, and marks it loading once sent.
    fn ask_weapon(&mut self, path: Option<String>) {
        let Some(path) = path else {
            return;
        };
        let Some(requests) = &self.requests else {
            return;
        };
        if requests.send(Want::Weapon(path.clone())).is_ok() {
            self.weapons.asked(path);
        }
    }

    // Asks once for `path`'s set at `side` when the weapon cache wants it.
    fn want_textures(&mut self, path: &str, skins: [u8; 2], side: u32, limits: TextureLimits) {
        let Some(materials) = self.weapons.wants_textures(path, side) else {
            return;
        };
        self.ask_textures(path, materials, skins, (side, limits));
    }

    // Keeps the shown viewmodel in the ledger, so neither its arms nor its weapon can leave
    // while drawn, and asks once for each one's set at the first-person side. The arms are keyed
    // `arms/<class>`, never a weapon path, and take skins 0 RED and 1 BLU.
    fn touch_viewmodel(
        &mut self,
        (index, class): (usize, TfClass),
        weapon: Option<(&str, u32)>,
        (side, limits): (u32, TextureLimits),
    ) {
        if let (Some(key), ArmsSlot::Ready(arms)) = (arms_key(class), &self.arms[index]) {
            self.weapons.touch_arms(key);
            let wanted = (self.weapons).wants_arms_textures(key, side, arms.materials.as_ref());
            if let Some(materials) = wanted {
                self.ask_textures(key, materials, [0, 1], (side, limits));
            }
        }
        if let Some((path, defindex)) = weapon {
            self.weapons.touch(path);
            let skins = self.weapons.skins(defindex, class);
            self.want_textures(path, skins, side, limits);
        }
    }

    // Sends one texture request and notes it pending once sent.
    fn ask_textures(
        &mut self,
        key: &str,
        materials: Arc<StudioMaterials>,
        skins: [u8; 2],
        (side, limits): (u32, TextureLimits),
    ) {
        let Some(requests) = &self.requests else {
            return;
        };
        let want = Want::Textures {
            path: key.to_owned(),
            side,
            materials,
            skins,
            limits,
        };
        if requests.send(want).is_ok() {
            self.weapons.asked_textures(key, side);
        }
    }

    fn weapon_done(
        &mut self,
        generation: u64,
        path: String,
        held: Result<Arc<dyn Held>, String>,
        device: &wgpu::Device,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        if generation != self.generation {
            return;
        }
        let held = held.map(|held| GpuHeld::upload(device, held));
        let loaded = self.weapons.done(&path, held);
        self.epoch += 1;
        let _ = events.try_send(RenderEvent::WeaponLoaded { path, loaded });
    }

    fn done(
        &mut self,
        generation: u64,
        class: TfClass,
        rig: Result<Arc<dyn Rig>, String>,
        device: &wgpu::Device,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        let Some(i) = class_index(class).filter(|_| generation == self.generation) else {
            return;
        };
        let loaded = match rig {
            Ok(rig) => {
                self.slots[i] = RigSlot::Ready(GpuRig::upload(device, rig));
                true
            }
            Err(error) => {
                tracing::warn!(?class, %error, "the demo viewer draws this class as boxes");
                self.slots[i] = RigSlot::Failed;
                false
            }
        };
        self.epoch += 1;
        let _ = events.try_send(RenderEvent::RigLoaded { class, loaded });
    }
}

// Serves one request from the folder's source, or with the error that source failed to open; a
// panicking load is that request's error.
fn serve_want<T>(
    source: &mut Result<Box<dyn rig::ModelSource>, String>,
    load: impl FnOnce(&mut dyn rig::ModelSource) -> Result<T, String>,
) -> Result<T, String> {
    match source {
        Ok(source) => crate::crash::catching(|| load(source.as_mut()))
            .unwrap_or_else(|payload| Err(crate::crash::panic_text(payload.as_ref()))),
        Err(error) => Err(error.clone()),
    }
}

/// The real renderer. Dropping it stops the worker without waiting for it.
pub struct Renderer {
    commands: mpsc::Sender<Command>,
    events: async_channel::Receiver<RenderEvent>,
    closing: Arc<AtomicBool>,
}

impl Renderer {
    /// Starts the worker with the real rigs and weapons; its first event is `Ready` or `Failed`.
    pub fn spawn() -> Self {
        Self::spawn_with_all(
            core_models(),
            core_textures(),
            core_skins(),
            core_props(),
            core_sky(),
        )
    }

    /// Starts the worker, reading class rigs through `rigs` once `load_models` names a folder.
    pub fn spawn_with(rigs: RigLoader) -> Self {
        Self::spawn_with_loaders(rigs, core_textures())
    }

    /// Starts the worker with `rigs` for class models and `textures` for map textures.
    pub fn spawn_with_loaders(rigs: RigLoader, textures: TextureLoader) -> Self {
        Self::spawn_with_models(rigs_only(rigs), textures)
    }

    /// Starts the worker reading each folder's models through one source `models` opens, and
    /// map textures through `textures`.
    pub fn spawn_with_models(models: ModelLoader, textures: TextureLoader) -> Self {
        Self::spawn_with_all(models, textures, core_skins(), core_props(), core_sky())
    }

    /// Starts the worker reading each folder's models through one source `models` opens, with
    /// the model cache held to `caps`, and the real map textures and player skins.
    pub fn spawn_with_caps(models: ModelLoader, caps: ModelCaps) -> Self {
        Self::spawn_with_capped(
            models,
            core_textures(),
            core_skins(),
            core_props(),
            core_sky(),
            caps,
        )
    }

    /// Starts the worker with `rigs` for class models, the real map textures, and player skins
    /// read through `skins` whenever `load_models` names a folder.
    pub fn spawn_with_skins(rigs: RigLoader, skins: SkinLoader) -> Self {
        Self::spawn_with_all(
            rigs_only(rigs),
            core_textures(),
            skins,
            core_props(),
            core_sky(),
        )
    }

    /// Starts the worker with the real class models and player skins, map textures through
    /// `textures` and the map's props through `props`.
    pub fn spawn_with_props(textures: TextureLoader, props: PropLoader) -> Self {
        Self::spawn_with_capped(
            core_models(),
            textures,
            core_skins(),
            props,
            core_sky(),
            ModelCaps::default(),
        )
    }

    /// Starts the worker with the real class models and player skins, map textures through
    /// `textures`, the map's props through `props` and its sky through `sky`.
    pub fn spawn_with_sky(textures: TextureLoader, props: PropLoader, sky: SkyLoader) -> Self {
        Self::spawn_with_all(core_models(), textures, core_skins(), props, sky)
    }

    fn spawn_with_all(
        models: ModelLoader,
        textures: TextureLoader,
        skins: SkinLoader,
        props: PropLoader,
        sky: SkyLoader,
    ) -> Self {
        Self::spawn_with_capped(models, textures, skins, props, sky, ModelCaps::default())
    }

    fn spawn_with_capped(
        models: ModelLoader,
        textures: TextureLoader,
        skins: SkinLoader,
        props: PropLoader,
        sky: SkyLoader,
        caps: ModelCaps,
    ) -> Self {
        let (commands, inbox) = mpsc::channel();
        // The worker holds its own sender for rig, texture and skin results, so `Stop` stays
        // the way it ends.
        let models = Models::new(models, commands.clone(), caps);
        let dynamic = DynamicLoads::new(Arc::clone(&props), commands.clone());
        let textures = TextureLoads::new(textures, props, commands.clone());
        let skins = SkinLoads::new(skins, commands.clone());
        let sky = SkyLoads::new(sky, commands.clone());
        let (sender, events) = async_channel::unbounded();
        let worker_sender = sender.clone();
        let id = NEXT_WORKER.fetch_add(1, Ordering::Relaxed);
        let closing = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&closing);
        let spawned = std::thread::Builder::new()
            .name("viewer-render".into())
            .spawn(move || {
                wait_for_closing_workers(id);
                // A viewer closed before or during the wait never needs its device.
                if stopped.load(Ordering::Relaxed) {
                    return;
                }
                // A panic (wgpu reports validation errors that way) ends the worker as a failure.
                if let Err(payload) = crate::crash::catching(|| {
                    run(
                        &inbox,
                        &worker_sender,
                        models,
                        (textures, dynamic),
                        skins,
                        sky,
                    )
                }) {
                    let error = RendererError::Device(crate::crash::panic_text(payload.as_ref()));
                    let _ = worker_sender.try_send(RenderEvent::Failed(error));
                }
                // The sender drops last, after `run` destroyed the device: closed means torn down.
                drop(worker_sender);
            });
        match spawned {
            Ok(handle) => {
                // Finished workers have nothing left to join, so page visits don't pile them up.
                let mut workers = WORKERS.lock().unwrap_or_else(PoisonError::into_inner);
                workers.retain(|worker| !worker.handle.is_finished());
                workers.push(Worker {
                    id,
                    handle,
                    commands: commands.clone(),
                    closing: Arc::clone(&closing),
                });
            }
            Err(e) => {
                let error = RendererError::Device(e.to_string());
                let _ = sender.try_send(RenderEvent::Failed(error));
            }
        }
        Self {
            commands,
            events,
            closing,
        }
    }
}

// The registry holds a sender clone, so dropping ours alone would not end the worker.
impl Drop for Renderer {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Relaxed);
        let _ = self.commands.send(Command::Stop);
    }
}

// Some drivers deadlock when one device is created while another is destroyed, so a new worker
// waits until every older worker that is closing has finished, for at most `TEARDOWN_WAIT`.
fn wait_for_closing_workers(id: u64) {
    let deadline = Instant::now() + TEARDOWN_WAIT;
    loop {
        let waiting = WORKERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|w| w.id < id && w.closing.load(Ordering::Relaxed) && !w.handle.is_finished());
        if !waiting {
            return;
        }
        if Instant::now() >= deadline {
            tracing::warn!(
                "an older demo viewer is still tearing down; opening the new one anyway"
            );
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl SceneRenderer for Renderer {
    fn load_scene(&self, mesh: Arc<MapMesh>) {
        let _ = self.commands.send(Command::LoadScene(mesh));
    }

    fn load_models(&self, tf_dir: PathBuf) {
        let _ = self.commands.send(Command::LoadModels(tf_dir));
    }

    fn load_weapons(&self, tf_dir: PathBuf, table: Arc<WeaponModels>) {
        let _ = self.commands.send(Command::LoadWeapons(tf_dir, table));
    }

    fn load_textures(&self, tf_dir: PathBuf, map: PathBuf) {
        let _ = self.commands.send(Command::LoadTextures { tf_dir, map });
    }

    fn load_dynamic_props(&self, models: Arc<[String]>, looks: Arc<[(u32, u8)]>) {
        let _ = self
            .commands
            .send(Command::LoadDynamicProps { models, looks });
    }

    fn draw(&self, request: DrawRequest) {
        let _ = self.commands.send(Command::Draw(request));
    }

    fn events(&self) -> async_channel::Receiver<RenderEvent> {
        self.events.clone()
    }
}

/// Stops every render worker and joins them, waiting up to `timeout`; true when none is left.
/// For app quit, so no worker is still destroying its device while the process exits.
pub fn join_render_workers(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    for worker in WORKERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
    {
        worker.closing.store(true, Ordering::Relaxed);
        let _ = worker.commands.send(Command::Stop);
    }
    loop {
        let finished: Vec<_> = {
            let mut workers = WORKERS.lock().unwrap_or_else(PoisonError::into_inner);
            let (done, running) = workers.drain(..).partition(|w| w.handle.is_finished());
            *workers = running;
            done
        };
        for worker in finished {
            let _ = worker.handle.join();
        }
        let left = WORKERS.lock().unwrap_or_else(PoisonError::into_inner).len();
        if left == 0 {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The factory `Services` holds in the real app.
pub fn wgpu_renderers() -> RendererFactory {
    Arc::new(|| Box::new(Renderer::spawn()) as Box<dyn SceneRenderer>)
}

// The worker loop. It sleeps on the inbox only with no frame in flight; otherwise it takes
// what has arrived, collapses draws to the newest, and finishes the in-flight frame after the
// next one is submitted, so rendering N+1 overlaps reading back N.
fn run(
    inbox: &mpsc::Receiver<Command>,
    events: &async_channel::Sender<RenderEvent>,
    mut models: Models,
    (textures, dynamic): (TextureLoads, DynamicLoads),
    skins: SkinLoads,
    sky: SkyLoads,
) {
    let mut gpu = match Gpu::new(textures, dynamic, skins, sky) {
        Ok(gpu) => gpu,
        Err(error) => {
            let _ = events.try_send(RenderEvent::Failed(error));
            return;
        }
    };
    let _ = events.try_send(RenderEvent::Ready);
    serve(&mut gpu, &mut models, inbox, events);
    gpu.shutdown(models);
}

// Handles commands until a Stop, the inbox disconnects, the UI drops its receiver, or the GPU
// fails.
fn serve(
    gpu: &mut Gpu,
    models: &mut Models,
    inbox: &mpsc::Receiver<Command>,
    events: &async_channel::Sender<RenderEvent>,
) {
    let mut pending: Option<Pending> = None;
    loop {
        let first = if pending.is_some() {
            match inbox.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match inbox.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            }
        };
        let result = match first {
            None => pending
                .take()
                .map_or(Ok(()), |frame| gpu.finish(frame, events))
                .map(|()| false),
            Some(first) => step(gpu, models, first, inbox, &mut pending, events),
        };
        match result {
            Ok(true) | Err(None) => return,
            Ok(false) => {}
            Err(Some(error)) => {
                let _ = events.try_send(RenderEvent::Failed(error));
                return;
            }
        }
    }
}

// One batch of commands: scenes, folders and rig results apply in order, only the newest draw
// renders. Ok(true) means a Stop or a disconnected inbox; Err(None) means the UI dropped its
// events receiver.
fn step(
    gpu: &mut Gpu,
    models: &mut Models,
    first: Command,
    inbox: &mpsc::Receiver<Command>,
    pending: &mut Option<Pending>,
    events: &async_channel::Sender<RenderEvent>,
) -> Result<bool, Option<RendererError>> {
    let mut draw = None;
    let mut next = Some(first);
    let mut disconnected = false;
    while let Some(command) = next {
        match command {
            Command::LoadScene(mesh) => gpu.load_scene(&mesh),
            Command::LoadModels(tf_dir) => {
                gpu.load_skins(tf_dir.clone());
                models.load(tf_dir);
            }
            Command::LoadWeapons(tf_dir, table) => models.set_weapons(&tf_dir, table),
            Command::LoadTextures { tf_dir, map } => gpu.load_textures(tf_dir, map),
            Command::TexturesDone { generation, result } => {
                gpu.textures_done(generation, result, events);
            }
            Command::RigDone {
                generation,
                class,
                rig,
            } => models.done(generation, class, rig, &gpu.device, events),
            Command::WeaponDone {
                generation,
                path,
                held,
            } => models.weapon_done(generation, path, held, &gpu.device, events),
            Command::ArmsDone {
                generation,
                class,
                arms,
            } => models.arms_done(generation, class, arms, &gpu.device, events),
            Command::SkinsDone { generation, result } => {
                gpu.skins_done(generation, result, events);
            }
            Command::ModelTexturesDone {
                generation,
                path,
                side,
                result,
            } => gpu.model_textures_done(models, generation, (&path, side), result, events),
            Command::PropsDone { generation, result } => {
                gpu.props_done(generation, result, events);
            }
            Command::PropTexturesDone { generation, result } => {
                gpu.prop_textures_done(generation, &result, events);
            }
            Command::LoadDynamicProps { models, looks } => gpu.load_dynamic_props(models, looks),
            Command::DynamicPropsDone { generation, result } => {
                gpu.dynamic_props_done(generation, result, events);
            }
            Command::SkyDone { generation, result } => gpu.sky_done(generation, result, events),
            Command::Draw(request) => draw = Some(request),
            Command::Stop => return Ok(true),
        }
        next = match inbox.try_recv() {
            Ok(command) => Some(command),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                disconnected = true;
                None
            }
        };
    }
    if disconnected {
        return Ok(true);
    }
    if let Some(request) = draw {
        let frame = gpu.render(request, models, pending, events)?;
        if let Some(previous) = pending.replace(frame) {
            gpu.finish(previous, events)?;
        }
    }
    Ok(false)
}

// A submitted frame whose readback slot is mapping.
struct Pending {
    slot: usize,
    seq: u64,
    width: u32,
    height: u32,
    submission: wgpu::SubmissionIndex,
    mapped: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    render: std::time::Duration,
    pose: std::time::Duration,
    model_cache_bytes: u64,
    model_texture_bytes: u64,
    prop_draws: u32,
    prop_rewrites: u32,
    dynamic_loads: u32,
}

struct Targets {
    width: u32,
    height: u32,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    readback: [wgpu::Buffer; 2],
}

// The boxes and shots one player-buffer write was made from.
type WrittenScene = (Arc<[PlayerBox]>, Arc<[ProjectileShot]>);

// One draw's players split into boxes and posed models, kept while the same players `Arc`
// comes back under the same models epoch, so an unchanged frame neither re-poses nor re-uploads.
#[derive(Default)]
struct Posed {
    from: Option<(Arc<[PlayerDraw]>, u64)>,
    boxes: Arc<[PlayerBox]>,
    // Each modelled player's rig slot and input, in palette block order.
    modelled: Vec<(usize, AnimInput)>,
    // Each held weapon's path, palette block, holder's team and the (RED, BLU) skins its item
    // names; a path evicted since is skipped when drawing.
    weapons: Vec<(String, usize, Team, [u8; 2])>,
    palette: Vec<u8>,
}

// The one palette uniform buffer, grown like the player buffer; its bind group names it, so the
// group is rebuilt only when the buffer is.
#[derive(Default)]
struct Palettes {
    buffer: Option<wgpu::Buffer>,
    group: Option<wgpu::BindGroup>,
    capacity: u64,
}

// The one player vertex buffer, reused across draws: its byte capacity, how many vertices
// the last write holds, and which boxes and shots those were.
#[derive(Default)]
struct Players {
    buffer: Option<wgpu::Buffer>,
    capacity: u64,
    count: u32,
    written: Option<WrittenScene>,
}

// The moving parts of the loaded map, posed into one vertex buffer in the map's format. It is
// rewritten only when a draw brings a different poses `Arc` or the map changes.
#[derive(Default)]
struct Movers {
    scene: Option<Arc<MapMesh>>,
    buffer: Option<wgpu::Buffer>,
    capacity: u64,
    count: u32,
    written: Option<Arc<[MoverPose]>>,
    // The posed vertices as bytes, kept so a moving door costs no byte allocation per frame.
    bytes: Vec<u8>,
}

struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    mover_pipeline: wgpu::RenderPipeline,
    box_pipeline: wgpu::RenderPipeline,
    skin_pipelines: SkinPipelines,
    map_layouts: MapLayouts,
    map_pipelines: MapPipelines,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    // The sky pass's own copy of the frame uniforms.
    sky_uniforms: wgpu::Buffer,
    sky_group: wgpu::BindGroup,
    palette_layout: wgpu::BindGroupLayout,
    // The device's uniform offset alignment, which sets the palette stride.
    alignment: u32,
    map: Option<MapScene>,
    textures: TextureLoads,
    // The current scene's props once uploaded; `None` until then and when none draw.
    props: Option<GpuProps>,
    dynamic: DynamicLoads,
    // The demo's own props once uploaded, each tracks model's slot in them, and their looks.
    dynamic_props: Option<GpuProps>,
    dynamic_slots: Vec<Option<u32>>,
    dynamic_looks: LookBatches,
    // The props list last written into the demo's props, so a paused frame rewrites nothing.
    dynamic_written: Option<Arc<[PropDraw]>>,
    prop_pipelines: PropPipelines,
    // Whether the device took BC texture compression, which sets the texture load's limits.
    bc: bool,
    skins: SkinLoads,
    sky: SkyLoads,
    // The current scene's 2D sky, ready once its faces load.
    sky_cube: SkyCube,
    skin_layout: wgpu::BindGroupLayout,
    skin_sampler: wgpu::Sampler,
    // The white texel behind `flat_group`, which every untextured model range draws with.
    flat_texel: wgpu::Texture,
    flat_group: wgpu::BindGroup,
    player_skins: Option<GpuSkins>,
    players: Players,
    movers: Movers,
    posed: Posed,
    palettes: Palettes,
    viewmodel: ViewmodelPass,
    targets: Option<Targets>,
    next_slot: usize,
}

impl Gpu {
    fn new(
        textures: TextureLoads,
        dynamic: DynamicLoads,
        skins: SkinLoads,
        sky: SkyLoads,
    ) -> Result<Self, RendererError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        // High performance ranks discrete GPUs first and CPU renderers such as lavapipe last.
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&options))
            .map_err(|_| RendererError::NoAdapter)?;
        // Map textures stay BC-compressed on the GPU when the adapter can sample them so;
        // otherwise core decodes them to RGBA8 under tighter limits.
        let bc = (adapter.features()).contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let descriptor = wgpu::DeviceDescriptor {
            required_features: if bc {
                wgpu::Features::TEXTURE_COMPRESSION_BC
            } else {
                wgpu::Features::empty()
            },
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&descriptor))
            .map_err(|e| RendererError::Device(e.to_string()))?;
        tracing::info!(bc, "the demo viewer's device is up");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer movers"),
            source: wgpu::ShaderSource::Wgsl(MOVER_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewer"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("viewer uniforms"),
            size: UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_group = |label, buffer: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            })
        };
        let bind_group = frame_group("viewer", &uniforms);
        let sky_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("viewer sky uniforms"),
            size: UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sky_group = frame_group("viewer sky", &sky_uniforms);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let box_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer boxes"),
            source: wgpu::ShaderSource::Wgsl(BOX_SHADER.into()),
        });
        // Both pipelines read the same `[vec3; 2]` vertices, uniforms and targets; only the
        // shader and the culling differ.
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let build = |label, shader: &wgpu::ShaderModule, primitive| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_STRIDE,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                primitive,
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // No culling: vbsp's triangle winding is not consistent, and both sides draw.
        let mover_pipeline = build(
            "viewer movers",
            &shader,
            wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
        );
        // Boxes wind counter-clockwise from outside, so a camera inside one sees out of it.
        let box_pipeline = build(
            "viewer boxes",
            &box_shader,
            wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
        );
        let palette_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewer palettes"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(skin::PALETTE_BLOCK as u64),
                },
                count: None,
            }],
        });
        let skin_layout = gpu_texture::material_layout(&device);
        let skin_sampler = gpu_texture::base_sampler(&device);
        let (flat_texel, flat_group) =
            skin_draw::flat_group(&device, &queue, &skin_layout, &skin_sampler);
        let skin_pipelines = SkinPipelines::new(&device, &layout, &palette_layout, &skin_layout);
        let prop_pipelines = PropPipelines::new(&device, &layout, &skin_layout);
        let alignment = device.limits().min_uniform_buffer_offset_alignment;
        let viewmodel = ViewmodelPass::new(&device, &layout, &palette_layout, alignment);
        let sky_cube = SkyCube::new(&device, &layout);
        let map_layouts = MapLayouts::new(&device);
        let map_pipelines = MapPipelines::new(&device, &layout, &map_layouts);
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            mover_pipeline,
            box_pipeline,
            skin_pipelines,
            map_layouts,
            map_pipelines,
            uniforms,
            bind_group,
            sky_uniforms,
            sky_group,
            palette_layout,
            alignment,
            map: None,
            textures,
            props: None,
            dynamic,
            dynamic_props: None,
            dynamic_slots: Vec::new(),
            dynamic_looks: LookBatches::default(),
            dynamic_written: None,
            prop_pipelines,
            bc,
            skins,
            sky,
            sky_cube,
            skin_layout,
            skin_sampler,
            flat_texel,
            flat_group,
            player_skins: None,
            players: Players::default(),
            movers: Movers::default(),
            posed: Posed::default(),
            palettes: Palettes::default(),
            viewmodel,
            targets: None,
            next_slot: 0,
        })
    }

    // Destroys the GPU objects resources-first, device and instance last, so nothing outlives
    // what created it; the models hold the rigs' buffers, so they go first.
    fn shutdown(self, models: Models) {
        let Self {
            instance,
            adapter,
            device,
            queue,
            mover_pipeline,
            box_pipeline,
            skin_pipelines,
            map_layouts,
            map_pipelines,
            uniforms,
            bind_group,
            sky_uniforms,
            sky_group,
            palette_layout,
            alignment: _,
            map,
            mut textures,
            props,
            mut dynamic,
            dynamic_props,
            dynamic_slots: _,
            dynamic_looks: _,
            dynamic_written: _,
            prop_pipelines,
            bc: _,
            mut skins,
            mut sky,
            sky_cube,
            skin_layout,
            skin_sampler,
            flat_texel,
            flat_group,
            player_skins,
            players,
            movers,
            posed,
            palettes,
            viewmodel,
            targets,
            next_slot: _,
        } = self;
        textures.forget();
        dynamic.forget();
        skins.forget();
        sky.forget();
        drop(models);
        drop(sky_cube);
        drop(player_skins);
        drop(flat_group);
        drop(flat_texel);
        drop(skin_sampler);
        drop(skin_layout);
        drop(targets);
        drop(posed);
        drop(palettes);
        drop(viewmodel);
        drop(players);
        drop(movers);
        drop(props);
        drop(dynamic_props);
        drop(prop_pipelines);
        drop(map);
        drop(bind_group);
        drop(sky_group);
        drop(palette_layout);
        drop(uniforms);
        drop(sky_uniforms);
        drop(map_pipelines);
        drop(map_layouts);
        drop(skin_pipelines);
        drop(box_pipeline);
        drop(mover_pipeline);
        drop(queue);
        drop(device);
        drop(adapter);
        drop(instance);
    }

    // Uploads the mesh with flat-coloured materials; an empty mesh leaves nothing to draw. Its
    // moving parts are posed on the next draw.
    fn load_scene(&mut self, mesh: &Arc<MapMesh>) {
        self.textures.forget();
        self.sky.forget();
        self.sky_cube.clear();
        self.props = None;
        self.dynamic.clear();
        self.drop_dynamic_props();
        self.movers.scene = Some(Arc::clone(mesh));
        self.movers.written = None;
        self.map = MapScene::new(&self.device, &self.queue, &self.map_layouts, mesh);
    }

    // Starts loading the current scene's textures; with no map to draw there is nothing to do.
    // A new load drops the props and the sky the last one uploaded, and forgets its sky load,
    // so a failed reload leaves neither behind.
    fn load_textures(&mut self, tf_dir: PathBuf, map: PathBuf) {
        self.props = None;
        self.sky.forget();
        self.sky_cube.clear();
        // The demo's looks stay held, so its props reload from the new map files.
        self.dynamic.forget_files();
        self.drop_dynamic_props();
        let Some(mesh) = self.movers.scene.clone().filter(|_| self.map.is_some()) else {
            return;
        };
        let limits = TextureLimits::new(self.bc);
        // Props hold their own texture budget, never the model pool weapons share.
        let prop_limits = MapProps::texture_limits(self.bc);
        // The sky loads on its own thread so a slow one never holds up the props.
        if let Some(name) = mesh.sky_name() {
            let (tf_dir, map) = (tf_dir.clone(), map.clone());
            self.sky.start(tf_dir, map, name.to_owned(), limits);
        }
        self.dynamic.set_files(
            (tf_dir.clone(), map.clone()),
            Arc::clone(&mesh),
            prop_limits,
        );
        self.textures
            .start((tf_dir, map), mesh, limits, prop_limits);
    }

    // Holds the demo's looks for this scene. Draws never map onto an older load's models, so
    // its props go first and the demo's props are missing until the new load uploads.
    fn load_dynamic_props(&mut self, models: Arc<[String]>, looks: Arc<[(u32, u8)]>) {
        self.drop_dynamic_props();
        self.dynamic.set_looks(models, looks);
    }

    fn drop_dynamic_props(&mut self) {
        self.dynamic_props = None;
        self.dynamic_slots.clear();
        self.dynamic_looks = LookBatches::default();
        self.dynamic_written = None;
    }

    // Writes the tick's props into the demo's props, batched by the pack's own looks; returns 1
    // when it wrote. The list last written, or no demo props uploaded, writes nothing.
    fn set_dynamic_props(&mut self, draws: &Arc<[PropDraw]>) -> u32 {
        let Some(props) = self.dynamic_props.as_mut() else {
            return 0;
        };
        if (self.dynamic_written.as_ref()).is_some_and(|last| Arc::ptr_eq(last, draws)) {
            return 0;
        }
        let (batches, bytes, origins) =
            dynamic_batches(draws, &self.dynamic_slots, &self.dynamic_looks);
        props.set_instances(&self.device, &self.queue, batches, &bytes, origins);
        self.dynamic_written = Some(Arc::clone(draws));
        1
    }

    // Uploads the newest dynamic load's props and textures; a stale answer is dropped unseen,
    // and a failure leaves the demo's props undrawn with one warning.
    fn dynamic_props_done(
        &mut self,
        generation: u64,
        result: DynamicResult,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        if !self.dynamic.is_current(generation) {
            return;
        }
        let loaded = match result {
            Ok((pack, slots, skins)) => {
                tracing::info!(
                    models = pack.models.iter().flatten().count(),
                    invalid = pack.models.iter().filter(|m| m.is_none()).count(),
                    batches = pack.batches.len(),
                    bytes = pack.gpu_bytes(),
                    "the demo viewer loaded the demo's props"
                );
                self.dynamic_props = GpuProps::upload(&self.device, &self.prop_pipelines, pack);
                match (skins, self.dynamic_props.as_mut()) {
                    (Ok(skins), Some(props)) => {
                        let (layout, sampler) = (&self.skin_layout, &self.skin_sampler);
                        props.apply_skins(&self.device, &self.queue, layout, sampler, &skins);
                    }
                    (Ok(_), None) => {}
                    (Err(error), _) => {
                        tracing::warn!(%error, "the demo viewer draws the demo's props flat");
                    }
                }
                self.dynamic_slots = slots;
                let looks = (self.dynamic_props.iter()).flat_map(|p| &p.batches);
                self.dynamic_looks = LookBatches::new(looks.map(|b| (b.model, b.skin)).collect());
                // The load's instances all stand at the origin, so the next draw always rewrites.
                self.dynamic_written = None;
                self.dynamic_props.is_some()
            }
            Err(error) => {
                tracing::warn!(%error, "the demo viewer draws no props of the demo's own");
                false
            }
        };
        let _ = events.try_send(RenderEvent::DynamicPropsLoaded { loaded });
    }

    // Keeps the newest load's sky for the sky pass; a stale result is dropped unseen, and a
    // failure, or a sky with no map left to draw around, keeps the clear colour with one warning.
    fn sky_done(
        &mut self,
        generation: u64,
        result: Result<SkyBox, String>,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        if !self.sky.is_current(generation) {
            return;
        }
        let loaded = match result {
            Ok(sky) if self.map.is_some() => {
                self.sky_cube.apply(&self.device, &self.queue, &sky);
                true
            }
            Ok(_) => {
                tracing::warn!("the demo viewer dropped a sky with no map to draw around");
                false
            }
            Err(error) => {
                tracing::warn!(%error, "the demo viewer draws the map without its sky");
                false
            }
        };
        let _ = events.try_send(RenderEvent::SkyLoaded { loaded });
    }

    // Uploads the newest load's props; a stale result is dropped unseen, and a failure leaves
    // the map without props with one warning.
    fn props_done(
        &mut self,
        generation: u64,
        result: Result<PropPack, String>,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        if !self.textures.is_current(generation) {
            return;
        }
        let loaded = match result {
            Ok(pack) => {
                tracing::info!(
                    models = pack.models.iter().flatten().count(),
                    invalid = pack.models.iter().filter(|m| m.is_none()).count(),
                    batches = pack.batches.len(),
                    instances = pack.origins.len(),
                    sky = pack.sky,
                    skipped = pack.skipped,
                    lights = pack.lights.len(),
                    draws = pack.draws(),
                    bytes = pack.gpu_bytes(),
                    "the demo viewer loaded the map's props"
                );
                self.props = GpuProps::upload(&self.device, &self.prop_pipelines, pack);
                true
            }
            Err(error) => {
                tracing::warn!(%error, "the demo viewer draws the map without props");
                false
            }
        };
        let _ = events.try_send(RenderEvent::PropsLoaded { loaded });
    }

    // Textures the newest load's props; they count as loaded only on props that drew, and a
    // failure keeps the flat props with one warning.
    fn prop_textures_done(
        &mut self,
        generation: u64,
        result: &Result<ModelSkins, String>,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        if !self.textures.is_current(generation) {
            return;
        }
        let loaded = match (result, self.props.as_mut()) {
            (Ok(skins), Some(props)) => {
                let (layout, sampler) = (&self.skin_layout, &self.skin_sampler);
                props.apply_skins(&self.device, &self.queue, layout, sampler, skins);
                true
            }
            (Ok(_), None) => false,
            (Err(error), _) => {
                tracing::warn!(%error, "the demo viewer draws the props without textures");
                false
            }
        };
        let _ = events.try_send(RenderEvent::PropTexturesLoaded { loaded });
    }

    // Uploads the newest load's textures; a stale result is dropped unseen, and a failure keeps
    // the flat colours with one warning.
    fn textures_done(
        &mut self,
        generation: u64,
        result: Result<MapTextures, String>,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        if !self.textures.is_current(generation) {
            return;
        }
        let loaded = match (result, self.map.as_mut()) {
            (Ok(textures), Some(map)) => {
                // A partial load still draws; the count shows how much of the map went missing.
                tracing::info!(
                    misses = textures.misses(),
                    textures = textures.textures().len(),
                    "the demo viewer loaded the map's textures"
                );
                map.apply(&self.device, &self.queue, &self.map_layouts, &textures);
                true
            }
            (Ok(_), None) => false,
            (Err(error), _) => {
                tracing::warn!(%error, "the demo viewer draws the map without textures");
                false
            }
        };
        let _ = events.try_send(RenderEvent::TexturesLoaded { loaded });
    }

    // Uploads the current folder's weapon set when the cache makes room for it; an older
    // folder's result is dropped unseen.
    fn model_textures_done(
        &self,
        models: &mut Models,
        generation: u64,
        (path, side): (&str, u32),
        result: Result<ModelSkins, String>,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        if generation != models.generation {
            return;
        }
        let upload = |skins: &ModelSkins| {
            let (device, queue) = (&self.device, &self.queue);
            GpuSkins::upload(device, queue, &self.skin_layout, &self.skin_sampler, skins)
        };
        if models.weapons.textures_done(path, side, result, upload) {
            let _ = events.try_send(RenderEvent::TexturesLoaded { loaded: true });
        }
    }

    // A new folder drops the uploaded skins and starts reading its own, cancelling any older
    // read; the batch is fitted to the player skin budget and side.
    fn load_skins(&mut self, tf_dir: PathBuf) {
        self.player_skins = None;
        let limits = TextureLimits::new(self.bc)
            .with_budget(PLAYER_SKIN_BUDGET)
            .with_max_side(PLAYER_SKIN_SIDE);
        self.skins.start(tf_dir, limits);
    }

    // Uploads the newest folder's skins; a stale result is dropped without an event, and a
    // failure keeps the flat team colours with one warning.
    fn skins_done(
        &mut self,
        generation: u64,
        result: Result<ModelSkins, String>,
        events: &async_channel::Sender<RenderEvent>,
    ) {
        if !self.skins.is_current(generation) {
            return;
        }
        let loaded = match result {
            Ok(skins) => {
                let uploaded = GpuSkins::upload(
                    &self.device,
                    &self.queue,
                    &self.skin_layout,
                    &self.skin_sampler,
                    &skins,
                );
                tracing::info!(
                    textures = skins.textures.len(),
                    bytes = uploaded.bytes,
                    "the demo viewer loaded the player skins"
                );
                self.player_skins = Some(uploaded);
                true
            }
            Err(error) => {
                tracing::warn!(%error, "the demo viewer draws the players without their skins");
                false
            }
        };
        let _ = events.try_send(RenderEvent::TexturesLoaded { loaded });
    }

    // Writes 36 `[position, colour]` vertices a box, then 24 a shot, into the one player
    // buffer, growing it to the next power of two only when too small. The same boxes and
    // shots as last time write nothing.
    fn set_players(&mut self, boxes: &Arc<[PlayerBox]>, shots: &Arc<[ProjectileShot]>) {
        if self
            .players
            .written
            .as_ref()
            .is_some_and(|(last, last_shots)| {
                Arc::ptr_eq(last, boxes) && Arc::ptr_eq(last_shots, shots)
            })
        {
            return;
        }
        let vertices = boxes.len() * 36 + shots.len() * 24;
        let mut bytes = Vec::with_capacity(vertices * VERTEX_STRIDE as usize);
        let box_vertices = boxes.iter().flat_map(player_box_vertices);
        for vertex in box_vertices.chain(shots.iter().flat_map(projectile_vertices)) {
            for value in vertex.position.iter().chain(&vertex.color) {
                bytes.extend_from_slice(&value.to_ne_bytes());
            }
        }
        let needed = bytes.len() as u64;
        if needed > self.players.capacity {
            let capacity = needed.next_power_of_two();
            self.players.buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewer players"),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.players.capacity = capacity;
        }
        if let Some(buffer) = self.players.buffer.as_ref().filter(|_| needed > 0) {
            self.queue.write_buffer(buffer, 0, &bytes);
        }
        // Counted from the bytes written, so a draw never reads past them.
        self.players.count = u32::try_from(needed / VERTEX_STRIDE).unwrap_or(0);
        self.players.written = Some((Arc::clone(boxes), Arc::clone(shots)));
    }

    // Poses the map's moving parts into their buffer, growing it to the next power of two only
    // when too small. The same poses on the same map as last time write nothing.
    fn set_movers(&mut self, poses: &Arc<[MoverPose]>) {
        if (self.movers.written.as_ref()).is_some_and(|last| Arc::ptr_eq(last, poses)) {
            return;
        }
        let vertices = (self.movers.scene.as_deref())
            .map_or_else(Vec::new, |mesh| mover_vertices(mesh, poses));
        let bytes = &mut self.movers.bytes;
        bytes.clear();
        bytes.extend(vertices.iter().flatten().flat_map(|v| v.to_ne_bytes()));
        let needed = bytes.len() as u64;
        if needed > self.movers.capacity {
            let capacity = needed.next_power_of_two();
            self.movers.buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewer movers"),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.movers.capacity = capacity;
        }
        if let Some(buffer) = self.movers.buffer.as_ref().filter(|_| needed > 0) {
            self.queue.write_buffer(buffer, 0, &self.movers.bytes);
        }
        self.movers.count = u32::try_from(needed / VERTEX_STRIDE).unwrap_or(0);
        self.movers.written = Some(Arc::clone(poses));
    }

    // Splits the players into boxes and models whose rig is ready, asking for missing rigs, and
    // poses the models into the palette; returns the posing time, zero when nothing changed.
    fn pose_players(&mut self, players: &Arc<[PlayerDraw]>, models: &mut Models) -> Duration {
        let epoch = models.epoch;
        if self
            .posed
            .from
            .as_ref()
            .is_some_and(|(last, at)| Arc::ptr_eq(last, players) && *at == epoch)
        {
            return Duration::ZERO;
        }
        self.posed.modelled.clear();
        models.weapons.next_pose();
        let mut boxes = Vec::with_capacity(players.len());
        for draw in players.iter() {
            let model = draw
                .anim
                .and_then(|input| models.ready(input.class()).map(|slot| (slot, input)));
            match model {
                Some(model) => {
                    models.want_weapon(&model.1);
                    self.posed.modelled.push(model);
                }
                None => boxes.push(draw.body),
            }
        }
        self.posed.boxes = Arc::from(boxes);
        self.posed.from = Some((Arc::clone(players), epoch));
        let started = Instant::now();
        let stride = usize::try_from(skin::palette_stride(self.alignment)).unwrap_or(usize::MAX);
        // Each ready body with the cached weapon it holds, merged onto its class's skeleton.
        let mut ready = Vec::with_capacity(self.posed.modelled.len());
        for (slot, input) in &self.posed.modelled {
            let RigSlot::Ready(model) = &models.slots[*slot] else {
                continue;
            };
            let rig = model.rig.as_ref();
            let held = models.weapons.held(input).and_then(|(path, gpu)| {
                Some((path.to_owned(), gpu.merge_for(input.class(), rig)?))
            });
            ready.push((rig, *input, held));
        }
        let posing: Vec<rig::Posing<'_>> = ready
            .iter()
            .map(|(rig, input, held)| rig::Posing {
                rig: *rig,
                input: *input,
                held: held.as_ref().map(|(_, merge)| merge.as_ref()),
            })
            .collect();
        let mut palette = std::mem::take(&mut self.posed.palette);
        palette.clear();
        let blocks = rig::pose_palettes(&posing, stride, &mut palette);
        self.posed.weapons = ready
            .into_iter()
            .zip(blocks)
            .filter_map(|((_, input, held), block)| {
                let skins = models.weapons.skins(input.weapon()?, input.class());
                Some((held?.0, block?, input.team(), skins))
            })
            .collect();
        self.upload_palette(&palette);
        self.posed.palette = palette;
        started.elapsed()
    }

    // Grows the palette to the next power of two of its bytes and rebuilds its bind group, which
    // names the buffer; the same buffer keeps its group. Then writes this frame's blocks.
    fn upload_palette(&mut self, bytes: &[u8]) {
        let needed = bytes.len() as u64;
        if needed > self.palettes.capacity {
            let stride = skin::palette_stride(self.alignment);
            let capacity = needed.max(stride).next_power_of_two();
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewer palettes"),
                size: capacity,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.palettes.group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("viewer palettes"),
                layout: &self.palette_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(skin::PALETTE_BLOCK as u64),
                    }),
                }],
            }));
            self.palettes.buffer = Some(buffer);
            self.palettes.capacity = capacity;
        }
        if let Some(buffer) = self.palettes.buffer.as_ref().filter(|_| needed > 0) {
            self.queue.write_buffer(buffer, 0, bytes);
        }
    }

    // Rebuilds the targets for a new size, finishing the in-flight frame first since it reads
    // from the old ones. Sizes clamp to what the device can hold.
    fn ensure_targets(
        &mut self,
        width: u32,
        height: u32,
        pending: &mut Option<Pending>,
        events: &async_channel::Sender<RenderEvent>,
    ) -> Result<(), Option<RendererError>> {
        let max = self.device.limits().max_texture_dimension_2d;
        let (width, height) = (width.clamp(1, max), height.clamp(1, max));
        if self
            .targets
            .as_ref()
            .is_some_and(|t| (t.width, t.height) == (width, height))
        {
            return Ok(());
        }
        if let Some(frame) = pending.take() {
            self.finish(frame, events)?;
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = |label, format, usage| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = texture(
            "viewer colour",
            COLOR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let depth = texture(
            "viewer depth",
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let readback = [0, 1].map(|_| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewer readback"),
                size: u64::from(padded_row_bytes(width)) * u64::from(height),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        self.targets = Some(Targets {
            width,
            height,
            color_view: color.create_view(&Default::default()),
            depth_view: depth.create_view(&Default::default()),
            color,
            readback,
        });
        Ok(())
    }

    // The one place that decides whether this frame shows first-person arms: a view that is not
    // hidden, its class's arms ready, and a pose that says yes. Arms are asked for hidden or not,
    // so a scoped Sniper's are ready when he unscopes. The weapon follows the players' rules
    // (asked once, touched while cached, a failure never retried) and missing it leaves the arms
    // drawn alone. The aspect is the request's own. Returns the arms slot to draw.
    fn pose_viewmodel(&mut self, request: &DrawRequest, models: &mut Models) -> Option<usize> {
        let view = request.viewmodel?;
        let class = view.class();
        models.want_arms(class);
        if view.hidden() {
            return None;
        }
        let index = class_index(class)?;
        if !matches!(models.arms[index], ArmsSlot::Ready(_)) {
            return None;
        }
        if let Some(defindex) = view.weapon() {
            let path = models.weapons.wanted_by(defindex, class);
            models.ask_weapon(path);
        }
        let ArmsSlot::Ready(arms) = &models.arms[index] else {
            return None;
        };
        let held = view.weapon().and_then(|d| models.weapons.held_by(d, class));
        let merge = held.and_then(|(path, gpu)| {
            let skeleton = arms.arms.skeleton();
            (self.viewmodel).merge_for(models.generation, class, path, gpu, skeleton)
        });
        let size = (request.width, request.height);
        let rigs = (arms.arms.as_ref(), merge.as_deref());
        (self.viewmodel)
            .prepare(&self.queue, rigs, &view, size)
            .then_some(index)
    }

    // Encodes and submits one frame, copies it into the free readback slot and starts mapping.
    fn render(
        &mut self,
        request: DrawRequest,
        models: &mut Models,
        pending: &mut Option<Pending>,
        events: &async_channel::Sender<RenderEvent>,
    ) -> Result<Pending, Option<RendererError>> {
        self.ensure_targets(request.width, request.height, pending, events)?;
        let mut pose = self.pose_players(&request.players, models);
        // Every weapon drawn this frame stays cached through it, and asks once for its set.
        let side = texture_side(false, self.bc);
        let limits = TextureLimits::new(self.bc)
            .with_max_side(side)
            .with_budget(models.caps.textures);
        models.weapons.begin_frame();
        for (path, _, _, skins) in &self.posed.weapons {
            models.weapons.touch(path);
            models.want_textures(path, *skins, side, limits);
        }
        // Only a draw with a view adds posing time, so an unchanged world frame still reports none.
        let posing = Instant::now();
        let arms = self.pose_viewmodel(&request, models);
        if request.viewmodel.is_some() {
            pose += posing.elapsed();
        }
        // A shown viewmodel stays cached through this frame and asks for its first-person sets.
        let first_person = texture_side(true, self.bc);
        let first_limits = TextureLimits::new(self.bc)
            .with_max_side(first_person)
            .with_budget(models.caps.textures);
        let view = request.viewmodel.as_ref();
        if let Some((index, view)) = arms.zip(view) {
            let weapon = (self.viewmodel.weapon_path()).zip(view.weapon());
            let at = (first_person, first_limits);
            models.touch_viewmodel((index, view.class()), weapon, at);
        }
        let boxes = Arc::clone(&self.posed.boxes);
        self.set_players(&boxes, &request.projectiles);
        self.set_movers(&request.movers);
        let prop_rewrites = self.set_dynamic_props(&request.props);
        let Some(targets) = self.targets.as_ref() else {
            return Err(Some(RendererError::Device("no render target".into())));
        };
        let started = Instant::now();
        let light = {
            let [x, y, z] = [0.3f32, 0.5, 0.8];
            let len = (x * x + y * y + z * z).sqrt();
            [x / len, y / len, z / len, 0.0]
        };
        self.queue
            .write_buffer(&self.uniforms, 0, &uniform_bytes(request.view_proj, light));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut prop_draws = 0;
        // The sky draws first: the 2D cube whenever its faces are in, then the 3D skybox's faces
        // and props from its sky camera, so the world covers both; the world pass then keeps
        // its colour and starts depth afresh. In-sky props with no camera draw nowhere.
        let camera = (self.movers.scene.as_ref()).and_then(|mesh| mesh.sky_camera());
        let sky_faces = self.map.as_ref().is_some_and(MapScene::has_sky);
        let sky_props = (self.props.as_ref()).is_some_and(|props| props.has(PropSet::Sky));
        let skybox = camera.filter(|_| self.map.is_some() && (sky_faces || sky_props));
        let cube = self.sky_cube.ready();
        if cube || skybox.is_some() {
            if cube {
                self.sky_cube.prepare(&self.queue, request.view_proj);
            }
            if let Some(camera) = skybox {
                let sky_proj = sky_view_proj(request.view_proj, camera.origin(), camera.scale());
                (self.queue).write_buffer(&self.sky_uniforms, 0, &uniform_bytes(sky_proj, light));
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewer sky"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(CLEAR),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if cube {
                self.sky_cube.draw(&mut pass);
            }
            if let (Some(camera), Some(map)) = (skybox, &mut self.map) {
                let (origin, scale) = (camera.origin(), camera.scale());
                let eye = eye_of(request.view_proj);
                let sky_eye = [0, 1, 2].map(|i| origin[i] + eye[i] / scale);
                let (pipelines, frame, flat) =
                    (&self.prop_pipelines, &self.sky_group, &self.flat_group);
                map.draw_sky_opaque(&mut pass, &self.map_pipelines, frame);
                if let Some(props) = &self.props {
                    prop_draws += props.draw(&mut pass, pipelines, frame, flat, PropSet::Sky);
                }
                map.draw_sky_blended(&mut pass, &self.map_pipelines, frame, sky_eye);
                if let Some(props) = &mut self.props {
                    prop_draws += props.draw_blended(
                        &mut pass,
                        pipelines,
                        frame,
                        flat,
                        PropSet::Sky,
                        sky_eye,
                    );
                }
            }
        }
        let world_colour = match cube || skybox.is_some() {
            true => wgpu::LoadOp::Load,
            false => wgpu::LoadOp::Clear(CLEAR),
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewer"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: world_colour,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(map) = &self.map {
                map.draw_opaque(&mut pass, &self.map_pipelines, &self.bind_group);
            }
            // Props stand in the world's depth, so walls hide them and they hide what follows.
            if let Some(props) = &self.props {
                let pipelines = &self.prop_pipelines;
                let (frame, flat) = (&self.bind_group, &self.flat_group);
                prop_draws += props.draw(&mut pass, pipelines, frame, flat, PropSet::World);
            }
            // The demo's props stand in the world only, never in the 3D sky.
            if let Some(props) = &self.dynamic_props {
                let pipelines = &self.prop_pipelines;
                let (frame, flat) = (&self.bind_group, &self.flat_group);
                prop_draws += props.draw(&mut pass, pipelines, frame, flat, PropSet::World);
            }
            // Doors and lifts draw untextured, from their own posed buffer.
            if let Some(vertices) = (self.movers.buffer.as_ref()).filter(|_| self.movers.count > 0)
            {
                let bytes = u64::from(self.movers.count) * VERTEX_STRIDE;
                pass.set_pipeline(&self.mover_pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, vertices.slice(..bytes));
                pass.draw(0..self.movers.count, 0..1);
            }
            // The boxes share the map's depth, so walls hide the players behind them.
            if let Some(vertices) = self
                .players
                .buffer
                .as_ref()
                .filter(|_| self.players.count > 0)
            {
                let bytes = u64::from(self.players.count) * VERTEX_STRIDE;
                pass.set_pipeline(&self.box_pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, vertices.slice(..bytes));
                pass.draw(0..self.players.count, 0..1);
            }
            // After the boxes: one bind per model at its palette block, then per range its
            // material from the player's class and team skin, or the flat group. Opaque ranges
            // first; translucent ones after every opaque model, so they blend over them.
            // Held weapons follow the bodies in each pass, each at its own grey block with its
            // holder's entry (0 RED, 1 BLU) of its path's set, flat until that set arrives.
            if let Some(group) = &self.palettes.group {
                pass.set_bind_group(0, &self.bind_group, &[]);
                let flat = (&self.flat_group, &self.skin_pipelines);
                let side = texture_side(false, self.bc);
                for translucent_pass in [false, true] {
                    for (i, (slot, input)) in self.posed.modelled.iter().enumerate() {
                        let RigSlot::Ready(model) = &models.slots[*slot] else {
                            continue;
                        };
                        let looks = (self.player_skins.as_ref())
                            .zip(skin_draw::skin_entry(input.class(), input.team()))
                            .and_then(|(skins, entry)| skins.looks.get(entry))
                            .map(Vec::as_slice);
                        let palette = (group, skin::palette_offset(i, self.alignment));
                        let buffers = (&model.vertices, &model.indices);
                        let mesh = model.rig.mesh();
                        draw_ranges(
                            &mut pass,
                            mesh,
                            buffers,
                            palette,
                            looks,
                            flat,
                            translucent_pass,
                        );
                    }
                    for (path, block, team, _) in &self.posed.weapons {
                        let Some(weapon) = models.weapons.peek(path) else {
                            continue;
                        };
                        let looks = (models.weapons.looks(path, side))
                            .and_then(|rows| rows.get(usize::from(*team != Team::Red)))
                            .map(Vec::as_slice);
                        let palette = (group, skin::palette_offset(*block, self.alignment));
                        let buffers = (&weapon.vertices, &weapon.indices);
                        let mesh = weapon.mesh();
                        draw_ranges(
                            &mut pass,
                            mesh,
                            buffers,
                            palette,
                            looks,
                            flat,
                            translucent_pass,
                        );
                    }
                }
            }
            // Glass and water last, so the players behind them still show through.
            if let Some(map) = &mut self.map {
                let eye = eye_of(request.view_proj);
                map.draw_blended(&mut pass, &self.map_pipelines, &self.bind_group, eye);
            }
            // Translucent props last of all, so they blend over the map's glass too.
            if let Some(props) = &mut self.props {
                let (pipelines, frame) = (&self.prop_pipelines, &self.bind_group);
                let eye = eye_of(request.view_proj);
                let flat = &self.flat_group;
                prop_draws +=
                    props.draw_blended(&mut pass, pipelines, frame, flat, PropSet::World, eye);
            }
            // The demo's translucent props sort among themselves, after the map's own props.
            if let Some(props) = &mut self.dynamic_props {
                let (pipelines, frame) = (&self.prop_pipelines, &self.bind_group);
                let eye = eye_of(request.view_proj);
                let flat = &self.flat_group;
                prop_draws +=
                    props.draw_blended(&mut pass, pipelines, frame, flat, PropSet::World, eye);
            }
        }
        // Over everything the world drew, translucent surfaces included; the arms and weapon
        // take their team's row (0 RED, 1 BLU) of their first-person sets, flat until those arrive.
        let view = request.viewmodel.as_ref();
        if let Some((ArmsSlot::Ready(arms), view)) = arms.map(|i| &models.arms[i]).zip(view) {
            let views = (&targets.color_view, &targets.depth_view);
            let row = usize::from(view.team() != Team::Red);
            let looks = |key: &str| {
                (models.weapons.looks(key, first_person))
                    .and_then(|rows| rows.get(row))
                    .map(Vec::as_slice)
            };
            let arms_looks = arms_key(view.class()).and_then(&looks);
            let path = self.viewmodel.weapon_path();
            let weapon = path.and_then(|p| models.weapons.peek(p));
            let weapon_looks = path.and_then(&looks);
            let flat = (&self.flat_group, &self.skin_pipelines);
            (self.viewmodel).encode(
                &mut encoder,
                views,
                flat,
                (arms, arms_looks),
                (weapon, weapon_looks),
            );
        }
        let slot = self.next_slot;
        self.next_slot = 1 - slot;
        let buffer = &targets.readback[slot];
        encoder.copy_texture_to_buffer(
            targets.color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row_bytes(targets.width)),
                    rows_per_image: Some(targets.height),
                },
            },
            wgpu::Extent3d {
                width: targets.width,
                height: targets.height,
                depth_or_array_layers: 1,
            },
        );
        let submission = self.queue.submit([encoder.finish()]);
        let render = started.elapsed();
        let (done, mapped) = mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = done.send(result);
            });
        Ok(Pending {
            slot,
            seq: request.seq,
            width: targets.width,
            height: targets.height,
            submission,
            mapped,
            render,
            pose,
            model_cache_bytes: models.weapons.cache_bytes(),
            model_texture_bytes: models.weapons.texture_bytes(),
            prop_draws,
            prop_rewrites,
            dynamic_loads: self.dynamic.started(),
        })
    }

    // Waits for `frame`'s submission, copies its rows out and sends it as a `Frame`.
    fn finish(
        &self,
        frame: Pending,
        events: &async_channel::Sender<RenderEvent>,
    ) -> Result<(), Option<RendererError>> {
        let device = |e: String| Some(RendererError::Device(e));
        let Some(targets) = self.targets.as_ref() else {
            return Err(device("no render target".into()));
        };
        let started = Instant::now();
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(frame.submission),
                timeout: None,
            })
            .map_err(|e| device(e.to_string()))?;
        frame
            .mapped
            .recv()
            .map_err(|e| device(e.to_string()))?
            .map_err(|e| device(e.to_string()))?;
        let buffer = &targets.readback[frame.slot];
        let rows = {
            let view = buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|e| device(e.to_string()))?;
            unpad_rows(&view, frame.width, frame.height)
        };
        buffer.unmap();
        let readback = started.elapsed();
        let started = Instant::now();
        let pixels = image::RgbaImage::from_raw(frame.width, frame.height, rows)
            .ok_or_else(|| device("short readback".into()))?;
        let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
        let stats = FrameStats {
            render: frame.render,
            readback,
            image: started.elapsed(),
            pose: frame.pose,
            skin_bytes: self.player_skins.as_ref().map_or(0, |skins| skins.bytes),
            model_cache_bytes: frame.model_cache_bytes,
            model_texture_bytes: frame.model_texture_bytes,
            prop_bytes: (self.props.iter().chain(&self.dynamic_props))
                .map(|props| props.bytes)
                .sum(),
            prop_texture_bytes: (self.props.iter().chain(&self.dynamic_props))
                .filter_map(|props| props.skins.as_ref())
                .map(|skins| skins.bytes)
                .sum(),
            prop_draws: frame.prop_draws,
            prop_rewrites: frame.prop_rewrites,
            dynamic_loads: frame.dynamic_loads,
        };
        if super::stats::enabled() {
            tracing::info!(
                target: super::stats::TARGET,
                seq = frame.seq,
                render_us = stats.render.as_micros(),
                readback_us = stats.readback.as_micros(),
                image_us = stats.image.as_micros(),
                pose_us = stats.pose.as_micros(),
                "frame"
            );
        }
        events
            .try_send(RenderEvent::Frame {
                image,
                seq: frame.seq,
                stats,
            })
            .map_err(|_| None)
    }
}

// Draws `mesh`'s ranges of one translucency through `looks`, flat where a look is missing,
// binding the model at its palette block before its first range.
pub(crate) fn draw_ranges(
    pass: &mut wgpu::RenderPass<'_>,
    mesh: &skin::SkinMesh,
    (vertices, indices): (&wgpu::Buffer, &wgpu::Buffer),
    (palette, offset): (&wgpu::BindGroup, u32),
    looks: Option<&[skin_draw::LookGroup]>,
    (flat, pipelines): (&wgpu::BindGroup, &SkinPipelines),
    translucent_pass: bool,
) {
    let mut bound = false;
    for (range, material) in mesh.ranges().iter().zip(mesh.range_materials()) {
        let (pipeline, look, translucent) = skin_draw::look_draw(looks, *material, flat, pipelines);
        if translucent != translucent_pass {
            continue;
        }
        if !bound {
            pass.set_bind_group(1, palette, &[offset]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
            bound = true;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(2, look, &[]);
        pass.draw_indexed(range.clone(), 0, 0..1);
    }
}

/// One frame uniform: column-major `view_proj` then `light`, in native byte order.
pub(crate) fn uniform_bytes(
    view_proj: [[f32; 4]; 4],
    light: [f32; 4],
) -> [u8; UNIFORM_BYTES as usize] {
    let mut bytes = [0u8; UNIFORM_BYTES as usize];
    let values = view_proj.iter().flatten().chain(&light);
    for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        chunk.copy_from_slice(&value.to_ne_bytes());
    }
    bytes
}
