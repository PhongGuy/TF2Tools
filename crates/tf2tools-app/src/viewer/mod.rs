//! The demo viewer's 3D view: camera math and a renderer worker that draws a map offscreen and
//! hands each frame back as a GPUI image.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use gpui_kit::RenderImage;
use tf2tools_core::{MapMesh, MoverPose, PlaybackEvent, Team, TfClass, ViewInput, WeaponModels};

pub mod gpu_texture;
pub mod held;
pub mod load;
pub mod map_draw;
pub mod math;
pub mod model_cache;
pub mod pointer;
pub mod prop_draw;
pub mod prop_pack;
pub mod renderer;
pub mod rig;
pub mod skin;
pub mod skin_draw;
pub mod sky_draw;
pub mod stats;
pub mod viewmodel;
pub mod viewport;

pub use renderer::{Renderer, join_render_workers, wgpu_renderers};

/// One frame to draw: its pixel size, the camera, a sequence number the frame echoes back,
/// the players and projectiles to draw in it, the poses of the map's moving parts, the demo's
/// props, and the first-person view.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawRequest {
    pub width: u32,
    pub height: u32,
    pub view_proj: [[f32; 4]; 4],
    pub seq: u64,
    pub players: Arc<[PlayerDraw]>,
    pub projectiles: Arc<[ProjectileShot]>,
    /// Moving parts not listed here draw at rest.
    pub movers: Arc<[MoverPose]>,
    /// The demo's props at the shown tick.
    pub props: Arc<[PropDraw]>,
    /// The eye's player's first-person view; set only in first person on a live target.
    pub viewmodel: Option<ViewInput>,
}

/// One dynamic prop to draw; `model` indexes `DemoTracks::prop_models()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PropDraw {
    pub model: u32,
    pub matrix: [[f32; 4]; 3],
    pub skin: u8,
}

/// Where one frame's time went on the worker.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameStats {
    /// Encoding the frame up to its submit.
    pub render: Duration,
    /// Waiting for the readback mapping, plus copying the rows out.
    pub readback: Duration,
    /// Building the `RenderImage`.
    pub image: Duration,
    /// Posing the modelled players and writing their palettes.
    pub pose: Duration,
    /// GPU bytes of the uploaded player skins.
    pub skin_bytes: u64,
    /// Mesh and texture bytes the model cache holds.
    pub model_cache_bytes: u64,
    /// Texture bytes the model cache holds.
    pub model_texture_bytes: u64,
    /// Mesh, light and instance bytes of the uploaded props.
    pub prop_bytes: u64,
    /// Texture bytes of the props' applied skins.
    pub prop_texture_bytes: u64,
    /// Instanced prop draw calls this frame.
    pub prop_draws: u32,
    /// 1 when this frame rewrote the demo's prop instances, else 0.
    pub prop_rewrites: u32,
    /// Loads of the demo's own props started since the renderer spawned.
    pub dynamic_loads: u32,
}

/// What a renderer reports back to the UI.
pub enum RenderEvent {
    /// The device is up; draws will produce frames.
    Ready,
    /// A finished frame, BGRA, for the request with `seq`.
    Frame {
        image: Arc<RenderImage>,
        seq: u64,
        stats: FrameStats,
    },
    /// The renderer stopped and will send nothing more.
    Failed(RendererError),
    /// A class's rig finished loading; `loaded` means it now draws as its model.
    RigLoaded { class: TfClass, loaded: bool },
    /// A weapon model finished loading; `loaded` means players holding it now draw it.
    WeaponLoaded { path: String, loaded: bool },
    /// The map's textures finished loading; `loaded` means the map now draws textured.
    TexturesLoaded { loaded: bool },
    /// A class's first-person arms finished loading; `loaded` means first person now shows them.
    ArmsLoaded { class: TfClass, loaded: bool },
    /// The map's props finished loading; `loaded` means they now draw.
    PropsLoaded { loaded: bool },
    /// The props' textures finished loading; `loaded` means the props now draw textured.
    PropTexturesLoaded { loaded: bool },
    /// The demo's own props answered; `loaded` is whether their models uploaded.
    DynamicPropsLoaded { loaded: bool },
    /// The map's sky finished loading; `loaded` means it now draws.
    SkyLoaded { loaded: bool },
}

/// Why a renderer stopped.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RendererError {
    #[error("no GPU adapter")]
    NoAdapter,
    #[error("GPU device failed: {0}")]
    Device(String),
}

/// One player drawn as a box: where its feet stand, which way it faces, and its team.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerBox {
    pub feet: [f32; 3],
    pub yaw_deg: f32,
    pub ducked: bool,
    pub team: Team,
}

/// One player to draw: its box, and its pose input once tracks drive the players, which draws
/// the class model instead when that class's rig is loaded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerDraw {
    pub body: PlayerBox,
    pub anim: Option<tf2tools_core::AnimInput>,
}

impl From<PlayerBox> for PlayerDraw {
    fn from(body: PlayerBox) -> Self {
        Self { body, anim: None }
    }
}

/// One projectile drawn as an octahedron: where it is, its unit heading, whether it lies long
/// along that heading, and the team that fired it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectileShot {
    pub position: [f32; 3],
    pub heading: Option<[f32; 3]>,
    pub long: bool,
    pub team: Team,
    /// Multiplies the base size, so a far shot still covers `MIN_SHOT_PX`; 1 up close.
    pub scale: f32,
}

/// A map renderer the viewport drives; the real one runs wgpu on its own thread.
pub trait SceneRenderer {
    /// Replaces the scene drawn by later draws.
    fn load_scene(&self, mesh: Arc<MapMesh>);
    /// Lets later draws pose players as class models read from `tf_dir`; until then all are boxes.
    fn load_models(&self, tf_dir: PathBuf);
    /// The weapon-model table read from `tf_dir`; dropped unless `tf_dir` is the folder the last
    /// `load_models` named.
    fn load_weapons(&self, tf_dir: PathBuf, table: Arc<WeaponModels>);
    /// Loads `map`'s textures and lightmap from `tf_dir` for the scene loaded last; until they
    /// arrive, and if they fail, the map draws flat.
    fn load_textures(&self, tf_dir: PathBuf, map: PathBuf);
    /// The demo's prop models (indexed as `PropDraw::model`) and the (model, skin) looks it shows.
    fn load_dynamic_props(&self, _models: Arc<[String]>, _looks: Arc<[(u32, u8)]>) {}
    /// Asks for a frame. Draws not yet started when a newer one arrives are dropped.
    fn draw(&self, request: DrawRequest);
    /// The renderer's events; closed once the renderer has stopped.
    fn events(&self) -> async_channel::Receiver<RenderEvent>;
}

/// Makes a renderer for a page; tests swap the wgpu one for a stub.
pub type RendererFactory = Arc<dyn Fn() -> Box<dyn SceneRenderer> + Send + Sync>;

/// Reads a demo's still picture and playback tracks, sending each event as it becomes known
/// until the cancel flag is set or the sink answers `Break`; tests swap in scripted events.
pub type PlaybackReader =
    Arc<dyn Fn(&Path, &AtomicBool, &mut dyn FnMut(PlaybackEvent) -> ControlFlow<()>) + Send + Sync>;

/// The reader `Services` holds in the real app: `tf2tools_core::read_demo_playback`.
pub fn core_playback() -> PlaybackReader {
    Arc::new(|dem, cancel, emit| tf2tools_core::read_demo_playback(dem, cancel, emit))
}
