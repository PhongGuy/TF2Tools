//! A one-bone box rig and real pose inputs for the viewer's model tests.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use tf2tools_app::viewer::held::{Held, Merge};
use tf2tools_app::viewer::rig::{ModelLoader, ModelSource, Rig, RigLoader};
use tf2tools_app::viewer::skin::{SkinGroup, SkinMesh, SkinParts};
use tf2tools_app::viewer::skin_draw::{ModelSkins, SKIN_ENTRIES, SkinLoader, SkinLook};
use tf2tools_app::viewer::viewmodel::ViewRig;
use tf2tools_core::{
    AnimInput, AnimSlot, AnimSlots, BoneMatrix, DemoTracks, MapTexture, Skeleton, SnapshotPlayer,
    StudioMaterials, Surface, Team, TexelFormat, TextureLimits, TfClass, ViewInput, WeaponModels,
};

/// A 48 x 48 x 82 box on its feet, every vertex on bone 0, which poses `offset` from the feet.
pub struct FakeRig {
    mesh: SkinMesh,
    offset: [f32; 3],
}

impl FakeRig {
    pub fn cube(offset: [f32; 3]) -> Self {
        Self {
            mesh: box_mesh(24., 82.),
            offset,
        }
    }

    /// A 48 x 48 plate 82 above the feet on bone 0, normal up, material 0. `facing_up` winds it
    /// clockwise seen from above, as Source winds a front face; otherwise it faces down.
    pub fn plate(offset: [f32; 3], facing_up: bool) -> Self {
        let positions = [
            [-24., -24., 82.],
            [24., -24., 82.],
            [24., 24., 82.],
            [-24., 24., 82.],
        ];
        let indices: [u16; 6] = if facing_up {
            [0, 2, 1, 0, 3, 2]
        } else {
            [0, 1, 2, 0, 2, 3]
        };
        let parts = SkinParts {
            positions: &positions,
            normals: &[[0., 0., 1.]; 4],
            uvs: &[[0., 1.], [1., 1.], [1., 0.], [0., 0.]],
            bone_indices: &[[0; 3]; 4],
            bone_weights: &[[1., 0., 0.]; 4],
            indices: &indices,
            groups: &[SkinGroup {
                first: 0,
                count: 6,
                eyeball: false,
                material: 0,
            }],
        };
        Self {
            mesh: SkinMesh::new(&parts, 1).expect("a valid plate"),
            offset,
        }
    }

    pub fn bone(offset: [f32; 3]) -> BoneMatrix {
        [
            [1., 0., 0., offset[0]],
            [0., 1., 0., offset[1]],
            [0., 0., 1., offset[2]],
        ]
    }
}

impl Rig for FakeRig {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn bones(&self) -> usize {
        1
    }
    fn pose(&self, _: &AnimInput, out: &mut [BoneMatrix]) {
        if let Some(first) = out.first_mut() {
            *first = Self::bone(self.offset);
        }
    }
    fn heap_bytes(&self) -> usize {
        self.mesh.heap_bytes()
    }
}

/// A loader handing out `FakeRig::cube(offset)`, or failing for `None`, and counting its calls.
pub fn fake_loader(offset: Option<[f32; 3]>) -> (RigLoader, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let loader: RigLoader = Arc::new(move |_: &Path, _: TfClass| {
        counted.fetch_add(1, Ordering::SeqCst);
        match offset {
            Some(offset) => Ok(Arc::new(FakeRig::cube(offset)) as Arc<dyn Rig>),
            None => Err("no rig in this folder".to_owned()),
        }
    });
    (loader, calls)
}

/// The real pose input of one player standing at `feet` facing +x, read from tracks.
pub fn pose_input(team: Team, class: TfClass, feet: [f32; 3]) -> AnimInput {
    let frames: Vec<(u32, Vec<(u32, SnapshotPlayer)>)> = (1000..=1010u32)
        .map(|t| {
            (
                t,
                vec![(
                    1,
                    SnapshotPlayer::new(team, class, feet, 0., 0., 65., false),
                )],
            )
        })
        .collect();
    let tracks = DemoTracks::from_entity_frames(1. / 66., &frames, &[(1, "Fake")]).expect("tracks");
    let id = tracks.players()[0].id();
    tracks
        .anim_input(id, 1005., &AnimSlots::default())
        .expect("a living player")
}

/// A box `2 * half` wide and `height` tall on its feet, every vertex on bone 0.
pub fn box_mesh(half: f32, height: f32) -> SkinMesh {
    let positions: Vec<[f32; 3]> = (0..8)
        .map(|i| {
            let x = if i & 1 == 0 { -half } else { half };
            let y = if i & 2 == 0 { -half } else { half };
            let z = if i & 4 == 0 { 0. } else { height };
            [x, y, z]
        })
        .collect();
    let normals: Vec<[f32; 3]> = positions
        .iter()
        .map(|p| {
            let v = [p[0], p[1], p[2] - height / 2.];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|c| c / len)
        })
        .collect();
    const FACES: [[u16; 4]; 6] = [
        [1, 3, 7, 5],
        [0, 4, 6, 2],
        [2, 6, 7, 3],
        [0, 1, 5, 4],
        [4, 5, 7, 6],
        [0, 2, 3, 1],
    ];
    let indices: Vec<u16> = FACES
        .iter()
        .flat_map(|q| [q[0], q[1], q[2], q[0], q[2], q[3]])
        .collect();
    let parts = SkinParts {
        positions: &positions,
        normals: &normals,
        bone_indices: &[[0; 3]; 8],
        bone_weights: &[[1., 0., 0.]; 8],
        indices: &indices,
        groups: &[SkinGroup {
            first: 0,
            count: 36,
            eyeball: false,
            material: 0,
        }],
        uvs: &[[0.5, 0.5]; 8],
    };
    SkinMesh::new(&parts, 1).expect("a valid box")
}

/// Puts its one bone `lift` above the parent's bone 0.
pub struct Lift(pub f32);

impl Merge for Lift {
    fn bones(&self) -> usize {
        1
    }
    fn apply(&self, parent: &[BoneMatrix], out: &mut [BoneMatrix]) {
        out[0] = tf2tools_app::viewer::skin::compose(&parent[0], &FakeRig::bone([0., 0., self.0]));
    }
}

/// A 16 x 16 x 6 plate on bone 0 that merges 85 units above its parent's bone 0, just over a
/// FakeRig cube's 82-unit top. It merges onto any parent, skeleton or not, counting each merge
/// in `merges`.
pub struct FakeHeld {
    mesh: SkinMesh,
    merges: Arc<AtomicUsize>,
    materials: Option<StudioMaterials>,
}

impl FakeHeld {
    pub fn plate(merges: Arc<AtomicUsize>) -> Self {
        Self {
            mesh: box_mesh(8., 6.),
            merges,
            materials: None,
        }
    }

    /// `plate` with `fake_materials`, so the worker asks for its textures.
    pub fn textured(merges: Arc<AtomicUsize>) -> Self {
        Self {
            materials: Some(fake_materials()),
            ..Self::plate(merges)
        }
    }
}

/// One material in two skin families, both naming it.
pub fn fake_materials() -> StudioMaterials {
    StudioMaterials::new(
        vec!["fake".to_owned()],
        vec![String::new()],
        vec![vec![0], vec![0]],
        vec![true],
    )
}

impl Held for FakeHeld {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn merge_onto(&self, _: Option<&Skeleton>) -> Option<Arc<dyn Merge>> {
        self.merges.fetch_add(1, Ordering::SeqCst);
        Some(Arc::new(Lift(85.)))
    }
    fn heap_bytes(&self) -> usize {
        self.mesh.heap_bytes()
    }
    fn gpu_bytes(&self) -> usize {
        self.mesh.gpu_bytes()
    }
    fn materials(&self) -> Option<&StudioMaterials> {
        self.materials.as_ref()
    }
}

/// Scout's Scattergun (13) and Force-A-Nature (45), shaped as items_game names them.
pub const ITEMS: &str = r#""items_game" { "items" {
    "13" { "name" "TF_WEAPON_SCATTERGUN" "item_class" "tf_weapon_scattergun"
           "model_player" "models/weapons/c_models/c_scattergun.mdl" }
    "45" { "name" "The Force-A-Nature" "item_class" "tf_weapon_scattergun"
           "model_player" "models/weapons/c_models/c_double_barrel.mdl" }
} }"#;
pub const SCATTERGUN: &str = "models/weapons/c_models/c_scattergun.mdl";

/// `ITEMS` as the weapon-model table a viewport would send.
pub fn items() -> Arc<WeaponModels> {
    Arc::new(WeaponModels::from_items_game(ITEMS))
}

/// What fake sources were asked, across every folder.
#[derive(Default)]
pub struct Asked {
    pub opens: AtomicUsize,
    pub rigs: AtomicUsize,
    pub weapons: Mutex<Vec<String>>,
    pub arms: AtomicUsize,
    /// Merges built by every weapon handed out.
    pub merges: Arc<AtomicUsize>,
    /// Each texture set asked for, as (path, side cap).
    pub textures: Mutex<Vec<(String, u32)>>,
}

/// Sources handing out `FakeRig::cube(rig)` (failing for None) and `FakeHeld::plate` for each
/// path in `weapons` (any other path fails). With `open_fails` every folder fails to open.
/// `arms` hands out `FakeArms::cube(offset, shown)` (None fails); with `arms_gate` each arms
/// load first waits for one value: `true` answers as `arms` says, `false` fails. With
/// `textures` each weapon is `FakeHeld::textured`, the arms carry `fake_materials`, and every
/// texture set is one solid texture of that colour; with `texture_gate` each texture load
/// first waits for one value; with `texture_fails` every texture load fails.
#[derive(Clone, Default)]
pub struct FakeModels {
    pub rig: Option<[f32; 3]>,
    pub weapons: Vec<&'static str>,
    pub open_fails: bool,
    pub arms: Option<([f32; 3], bool)>,
    pub arms_gate: Option<Arc<Mutex<mpsc::Receiver<bool>>>>,
    pub textures: Option<[u8; 4]>,
    pub texture_gate: Option<Arc<Mutex<mpsc::Receiver<()>>>>,
    pub texture_fails: bool,
}

struct FakeSource {
    models: FakeModels,
    asked: Arc<Asked>,
}

impl ModelSource for FakeSource {
    fn rig(&mut self, _: TfClass) -> Result<Arc<dyn Rig>, String> {
        self.asked.rigs.fetch_add(1, Ordering::SeqCst);
        match self.models.rig {
            Some(offset) => Ok(Arc::new(FakeRig::cube(offset)) as Arc<dyn Rig>),
            None => Err("no rig in this folder".to_owned()),
        }
    }
    fn weapon(&mut self, path: &str) -> Result<Arc<dyn Held>, String> {
        self.asked.weapons.lock().unwrap().push(path.to_owned());
        let merges = Arc::clone(&self.asked.merges);
        match (self.models.weapons.contains(&path), self.models.textures) {
            (true, Some(_)) => Ok(Arc::new(FakeHeld::textured(merges)) as Arc<dyn Held>),
            (true, None) => Ok(Arc::new(FakeHeld::plate(merges)) as Arc<dyn Held>),
            (false, _) => Err("no such model".to_owned()),
        }
    }
    fn textures(
        &mut self,
        path: &str,
        _: &StudioMaterials,
        _: [u8; 2],
        limits: TextureLimits,
        _: &AtomicBool,
    ) -> Result<ModelSkins, String> {
        // Recorded before the gate, so a test that sees the ask knows the load is waiting.
        (self.asked.textures.lock().unwrap()).push((path.to_owned(), limits.max_side()));
        if let Some(gate) = &self.models.texture_gate {
            let _ = gate.lock().unwrap().recv();
        }
        if self.models.texture_fails {
            return Err("the textures are broken".to_owned());
        }
        let rgba = self.models.textures.ok_or("no textures here")?;
        let both = vec![vec![look(Some(0), Surface::Opaque, true)]; 2];
        Ok(ModelSkins {
            textures: vec![solid_texture(rgba)],
            looks: both,
        })
    }
    fn arms(&mut self, _: TfClass) -> Result<Arc<dyn ViewRig>, String> {
        // The count goes up once the gate is held, so a test that sees it knows the load waits.
        let gate = self.models.arms_gate.as_ref().map(|g| g.lock().unwrap());
        self.asked.arms.fetch_add(1, Ordering::SeqCst);
        let answer = gate.is_none_or(|g| g.recv().unwrap_or(false));
        match self.models.arms {
            Some((offset, shown)) if answer => {
                let mut arms = FakeArms::cube(offset, shown);
                arms.materials = self.models.textures.map(|_| fake_materials());
                Ok(Arc::new(arms) as Arc<dyn ViewRig>)
            }
            _ => Err("no arms in this folder".to_owned()),
        }
    }
}

impl FakeModels {
    pub fn loader(self) -> (ModelLoader, Arc<Asked>) {
        let asked = Arc::new(Asked::default());
        let counted = Arc::clone(&asked);
        let loader: ModelLoader = Arc::new(move |_: &Path| {
            counted.opens.fetch_add(1, Ordering::SeqCst);
            if self.open_fails {
                return Err("no TF2 here".to_owned());
            }
            let source = FakeSource {
                models: self.clone(),
                asked: Arc::clone(&counted),
            };
            Ok(Box::new(source) as Box<dyn ModelSource>)
        });
        (loader, asked)
    }
}

/// FakeRig's box as first-person arms; `shown` is what `pose` answers. With `materials` the
/// worker asks for their textures.
pub struct FakeArms {
    rig: FakeRig,
    shown: bool,
    pub materials: Option<StudioMaterials>,
}

impl FakeArms {
    pub fn cube(offset: [f32; 3], shown: bool) -> Self {
        Self {
            rig: FakeRig::cube(offset),
            shown,
            materials: None,
        }
    }
}

impl ViewRig for FakeArms {
    fn mesh(&self) -> &SkinMesh {
        &self.rig.mesh
    }
    fn bones(&self) -> usize {
        1
    }
    fn pose(&self, _: &ViewInput, out: &mut [BoneMatrix]) -> bool {
        if let Some(first) = out.first_mut() {
            *first = FakeRig::bone(self.rig.offset);
        }
        self.shown
    }
    fn skeleton(&self) -> Option<&Skeleton> {
        None
    }
    fn heap_bytes(&self) -> usize {
        self.rig.mesh.heap_bytes()
    }
    fn materials(&self) -> Option<&StudioMaterials> {
        self.materials.as_ref()
    }
}

/// An idle first-person view with the primary out and no weapon.
pub fn view_input(team: Team, class: TfClass, hidden: bool) -> ViewInput {
    ViewInput::idle(class, team, AnimSlot::Primary, None, hidden)
}

/// An idle, shown first-person view holding `defindex` as its primary.
pub fn view_input_with(team: Team, class: TfClass, defindex: u32) -> ViewInput {
    ViewInput::idle(class, team, AnimSlot::Primary, Some(defindex), false)
}

/// A loader handing out `make()` for every class.
pub fn rig_loader(make: impl Fn() -> FakeRig + Send + Sync + 'static) -> RigLoader {
    Arc::new(move |_: &Path, _: TfClass| Ok(Arc::new(make()) as Arc<dyn Rig>))
}

/// A 4x4 RGBA8 texture of one colour with its 2x2 and 1x1 mips: 84 bytes.
pub fn solid_texture(rgba: [u8; 4]) -> MapTexture {
    let level = |side: usize| rgba.repeat(side * side);
    MapTexture::new(
        4,
        4,
        TexelFormat::Rgba8Srgb,
        vec![level(4), level(2), level(1)],
    )
}

pub fn look(texture: Option<u32>, surface: tf2tools_core::Surface, two_sided: bool) -> SkinLook {
    SkinLook {
        texture,
        surface,
        two_sided,
    }
}

/// All 18 skin entries with one material whose look is `look`.
pub fn every_skin(textures: Vec<MapTexture>, look: SkinLook) -> ModelSkins {
    ModelSkins {
        textures,
        looks: vec![vec![look]; SKIN_ENTRIES],
    }
}

/// A skin loader answering with `make(limits)`.
pub fn skin_loader(
    make: impl Fn(TextureLimits) -> Result<ModelSkins, String> + Send + Sync + 'static,
) -> SkinLoader {
    Arc::new(move |_: &Path, limits: TextureLimits, _: &AtomicBool| make(limits))
}
