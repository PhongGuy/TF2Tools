//! The seam between the render worker and a class's model: its skinned mesh and its posing,
//! with the real rigs read from a TF2 folder and players posed into palette blocks.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tf2tools_core::{
    AnimInput, ArmsRig, BoneMatrix, BoneMerge, ClassRig, GameMaterials, RigLoadError, RigMesh,
    Skeleton, StudioMaterials, StudioPak, Team, TextureLimits, TfClass, WeaponModel,
    load_model_textures,
};

use super::held::{Held, Merge};
use super::math::{BLU, RED, WEAPON_GREY};
use super::skin::{self, MAX_BONES, SkinGroup, SkinMesh, SkinParts};
use super::skin_draw::ModelSkins;
use super::viewmodel::{CoreArms, ViewRig};

/// A class's skinned mesh and its posing, as the render worker uses it.
pub trait Rig: Send + Sync {
    fn mesh(&self) -> &SkinMesh;
    /// Bones `pose` writes; at most skin::MAX_BONES.
    fn bones(&self) -> usize;
    fn pose(&self, input: &AnimInput, out: &mut [BoneMatrix]);
    fn heap_bytes(&self) -> usize;
    /// The skeleton a held weapon merges onto, when the rig has one.
    fn skeleton(&self) -> Option<&Skeleton> {
        None
    }
}

/// Loads one class's rig from a `tf` folder; blocking; the error is the log line.
pub type RigLoader = Arc<dyn Fn(&Path, TfClass) -> Result<Arc<dyn Rig>, String> + Send + Sync>;

/// What the loader thread reads from one `tf` folder, opened on that thread and kept for the
/// folder's session.
pub trait ModelSource {
    fn rig(&mut self, class: TfClass) -> Result<Arc<dyn Rig>, String>;
    fn weapon(&mut self, path: &str) -> Result<Arc<dyn Held>, String>;
    /// One class's first-person arms from this folder.
    fn arms(&mut self, _class: TfClass) -> Result<Arc<dyn ViewRig>, String> {
        Err("this source has no first-person arms".to_owned())
    }
    /// Both team skins of one model at `limits`, entry 0 RED and 1 BLU; the default fails.
    fn textures(
        &mut self,
        _path: &str,
        _materials: &StudioMaterials,
        _skins: [u8; 2],
        _limits: TextureLimits,
        _cancel: &AtomicBool,
    ) -> Result<ModelSkins, String> {
        Err("this source has no model textures".to_owned())
    }
}

/// Opens a folder's source; blocking; the error is the log line.
pub type ModelLoader = Arc<dyn Fn(&Path) -> Result<Box<dyn ModelSource>, String> + Send + Sync>;

// A folder read through a per-class rig loader alone, with no weapons.
struct RigsOnly {
    rigs: RigLoader,
    tf_dir: PathBuf,
}

impl ModelSource for RigsOnly {
    fn rig(&mut self, class: TfClass) -> Result<Arc<dyn Rig>, String> {
        (self.rigs)(&self.tf_dir, class)
    }
    fn weapon(&mut self, _: &str) -> Result<Arc<dyn Held>, String> {
        Err("this folder's source loads no weapons".to_owned())
    }
}

/// A source per folder that loads rigs through `rigs` and fails every weapon.
pub fn rigs_only(rigs: RigLoader) -> ModelLoader {
    Arc::new(move |tf_dir| {
        let source = RigsOnly {
            rigs: Arc::clone(&rigs),
            tf_dir: tf_dir.to_owned(),
        };
        Ok(Box::new(source) as Box<dyn ModelSource>)
    })
}

// A core class rig with its mesh repacked once for the GPU.
struct CoreRig {
    rig: ClassRig,
    mesh: SkinMesh,
    bones: usize,
}

impl Rig for CoreRig {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn bones(&self) -> usize {
        self.bones
    }
    fn pose(&self, input: &AnimInput, out: &mut [BoneMatrix]) {
        self.rig.pose(input, out);
    }
    fn heap_bytes(&self) -> usize {
        self.rig.heap_bytes() + self.mesh.heap_bytes()
    }
    fn skeleton(&self) -> Option<&Skeleton> {
        Some(self.rig.skeleton())
    }
}

/// `ClassRig::load`, its `RigMesh` as a `SkinMesh` (eyeballs out), and `ClassRig::pose`.
pub fn core_rigs() -> RigLoader {
    Arc::new(|tf_dir, class| {
        let rig = ClassRig::load(tf_dir, class).map_err(|e| e.to_string())?;
        core_rig(rig)
    })
}

fn core_rig(rig: ClassRig) -> Result<Arc<dyn Rig>, String> {
    let bones = rig.skeleton().bones().len();
    let mesh = pack(rig.mesh(), bones)?;
    Ok(Arc::new(CoreRig { rig, mesh, bones }) as Arc<dyn Rig>)
}

// Repacks a core mesh for the GPU; more than MAX_BONES bones is an error.
pub(crate) fn pack(mesh: &RigMesh, bones: usize) -> Result<SkinMesh, String> {
    let groups: Vec<SkinGroup> = mesh
        .groups()
        .iter()
        .map(|g| SkinGroup {
            first: g.first(),
            count: g.count(),
            eyeball: g.eyeball(),
            material: g.material(),
        })
        .collect();
    let parts = SkinParts {
        positions: mesh.positions(),
        normals: mesh.normals(),
        bone_indices: mesh.bone_indices(),
        bone_weights: mesh.bone_weights(),
        indices: mesh.indices(),
        groups: &groups,
        uvs: mesh.uvs(),
    };
    SkinMesh::new(&parts, bones).map_err(|e| e.to_string())
}

// Opens a folder's pak; a seam so a test can count the opens.
type OpenPak = Arc<dyn Fn(&Path) -> Result<StudioPak, RigLoadError> + Send + Sync>;

// Opens a folder's game materials; a seam so a test can count the opens.
type OpenMaterials = Arc<dyn Fn(&Path) -> Result<GameMaterials, String> + Send + Sync>;

// A folder's game materials, opened on the first texture request and kept for the session;
// a failed open is kept too, so every later request fails at once with the same error.
struct MaterialsOnce {
    tf_dir: PathBuf,
    open: OpenMaterials,
    opened: Option<Result<GameMaterials, String>>,
}

impl MaterialsOnce {
    fn new(tf_dir: &Path, open: OpenMaterials) -> Self {
        Self {
            tf_dir: tf_dir.to_owned(),
            open,
            opened: None,
        }
    }

    fn get(&mut self) -> Result<&mut GameMaterials, String> {
        let opened = (self.opened).get_or_insert_with(|| (self.open)(&self.tf_dir));
        opened.as_mut().map_err(|e| e.clone())
    }
}

/// Per folder: one `StudioPak::open`, then `ClassRig::load_from`, `WeaponModel::load` and
/// `ArmsRig::load` from it; the game materials open once, on the first texture request.
pub fn core_models() -> ModelLoader {
    core_models_with(Arc::new(StudioPak::open))
}

fn core_models_with(open: OpenPak) -> ModelLoader {
    let materials: OpenMaterials =
        Arc::new(|tf_dir| GameMaterials::open(tf_dir).map_err(|e| e.to_string()));
    Arc::new(move |tf_dir| {
        let pak = open(tf_dir).map_err(|e| e.to_string())?;
        let materials = MaterialsOnce::new(tf_dir, Arc::clone(&materials));
        Ok(Box::new(CoreSource { pak, materials }) as Box<dyn ModelSource>)
    })
}

// A folder's one pak and one set of game materials, read for every rig, weapon, set of arms
// and texture set of its session.
struct CoreSource {
    pak: StudioPak,
    materials: MaterialsOnce,
}

impl ModelSource for CoreSource {
    fn rig(&mut self, class: TfClass) -> Result<Arc<dyn Rig>, String> {
        core_rig(ClassRig::load_from(&self.pak, class).map_err(|e| e.to_string())?)
    }
    fn weapon(&mut self, path: &str) -> Result<Arc<dyn Held>, String> {
        let model = WeaponModel::load(&self.pak, path).map_err(|e| e.to_string())?;
        let mesh = pack(model.mesh(), model.skeleton().bones().len())?;
        Ok(Arc::new(CoreHeld { model, mesh }) as Arc<dyn Held>)
    }
    fn arms(&mut self, class: TfClass) -> Result<Arc<dyn ViewRig>, String> {
        let arms = ArmsRig::load(&self.pak, class).map_err(|e| e.to_string())?;
        Ok(Arc::new(CoreArms::new(arms)?) as Arc<dyn ViewRig>)
    }
    fn textures(
        &mut self,
        _path: &str,
        materials: &StudioMaterials,
        skins: [u8; 2],
        limits: TextureLimits,
        cancel: &AtomicBool,
    ) -> Result<ModelSkins, String> {
        let game = self.materials.get()?;
        let batch = [(materials, skins[0]), (materials, skins[1])];
        let loaded =
            load_model_textures(game, &batch, limits, cancel).map_err(|e| e.to_string())?;
        Ok(ModelSkins::from_core(loaded))
    }
}

// A core weapon model with its mesh repacked once for the GPU.
struct CoreHeld {
    model: WeaponModel,
    mesh: SkinMesh,
}

impl Held for CoreHeld {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn merge_onto(&self, parent: Option<&Skeleton>) -> Option<Arc<dyn Merge>> {
        let merge = BoneMerge::new(parent?, &self.model);
        let bones = self.model.skeleton().bones().len();
        Some(Arc::new(CoreMerge { merge, bones }) as Arc<dyn Merge>)
    }
    fn heap_bytes(&self) -> usize {
        self.model.heap_bytes() + self.mesh.heap_bytes()
    }
    fn gpu_bytes(&self) -> usize {
        self.model.gpu_bytes()
    }
    fn materials(&self) -> Option<&StudioMaterials> {
        Some(self.model.materials())
    }
}

// A weapon's bone merge onto one body skeleton.
struct CoreMerge {
    merge: BoneMerge,
    bones: usize,
}

impl Merge for CoreMerge {
    fn bones(&self) -> usize {
        self.bones
    }
    fn apply(&self, parent: &[BoneMatrix], out: &mut [BoneMatrix]) {
        self.merge.apply(parent, out);
    }
}

/// One modelled player to pose: its rig, input, and the merge of the weapon it holds.
pub struct Posing<'a> {
    pub rig: &'a dyn Rig,
    pub input: AnimInput,
    pub held: Option<&'a dyn Merge>,
}

/// Poses each player and appends one palette block per player at `stride`: its team colour
/// (math::RED or BLU) and model_to_world(feet, feet_yaw) composed with every bone. Then appends
/// one WEAPON_GREY block per held weapon in player order, its bones merged onto that player's
/// posed bones under the same world; returns each player's weapon block index.
pub fn pose_palettes(
    players: &[Posing<'_>],
    stride: usize,
    out: &mut Vec<u8>,
) -> Vec<Option<usize>> {
    let mut body: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; MAX_BONES];
    let mut merged: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; MAX_BONES];
    // Weapon blocks are written beside the bodies while each body's bones are still in scratch,
    // then appended once every body block is in, so they follow the bodies in player order.
    let mut weapons = Vec::new();
    let first_weapon = out.len() / stride.max(1) + players.len();
    let mut indices = Vec::with_capacity(players.len());
    for player in players {
        let input = &player.input;
        let bones = &mut body[..player.rig.bones().min(MAX_BONES)];
        player.rig.pose(input, bones);
        let colour = match input.team() {
            Team::Red => RED,
            Team::Blue | _ => BLU,
        };
        let world = skin::model_to_world(input.feet(), input.feet_yaw());
        let start = out.len();
        out.resize(start + stride, 0);
        skin::write_block(&mut out[start..], colour, &world, bones);

        let Some(merge) = player.held else {
            indices.push(None);
            continue;
        };
        let weapon = &mut merged[..merge.bones().min(MAX_BONES)];
        merge.apply(bones, weapon);
        indices.push(Some(first_weapon + weapons.len() / stride));
        let start = weapons.len();
        weapons.resize(start + stride, 0);
        skin::write_block(&mut weapons[start..], WEAPON_GREY, &world, weapon);
    }
    out.extend_from_slice(&weapons);
    indices
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn a_folder_opens_its_game_materials_once_and_keeps_the_failure() {
        let dir = tempfile::tempdir().unwrap();
        let opens = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&opens);
        let open: OpenMaterials = Arc::new(move |tf: &Path| {
            counted.fetch_add(1, Ordering::SeqCst);
            GameMaterials::open(tf).map_err(|e| e.to_string())
        });
        let mut materials = MaterialsOnce::new(dir.path(), open);
        let first = materials.get().map(|_| ()).unwrap_err();
        for _ in 0..3 {
            assert_eq!(materials.get().map(|_| ()).unwrap_err(), first);
        }
        assert_eq!(opens.load(Ordering::SeqCst), 1, "opened per request");
    }

    #[test]
    #[ignore = "needs TF2TOOLS_TF2_GAME"]
    fn a_folder_opens_its_pak_once_however_much_it_reads() {
        let game =
            std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME names the TF2 folder");
        let tf = tf2tools_core::Tf2Install::from_path(Path::new(&game))
            .expect("a TF2 install")
            .tf_dir();
        let opens = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&opens);
        let loader = core_models_with(Arc::new(move |tf: &Path| {
            counted.fetch_add(1, Ordering::SeqCst);
            StudioPak::open(tf)
        }));
        let (_, table) = tf2tools_core::ItemTables::read(&tf)
            .expect("items_game")
            .into_parts();
        let mut source = loader(&tf).expect("a model source");
        for class in [TfClass::Scout, TfClass::Soldier, TfClass::Heavy] {
            source.rig(class).expect("a rig");
        }
        source
            .weapon(table.model(13, TfClass::Scout).expect("the scattergun"))
            .expect("a weapon");
        source.arms(TfClass::Scout).expect("the arms");
        assert_eq!(opens.load(Ordering::SeqCst), 1);
        loader(&tf).expect("a second folder session");
        assert_eq!(
            opens.load(Ordering::SeqCst),
            2,
            "each folder session opens its own pak"
        );
    }

    #[test]
    #[ignore = "needs TF2TOOLS_TF2_GAME"]
    fn a_held_weapon_weighs_its_model_and_its_packed_mesh() {
        let game =
            std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME names the TF2 folder");
        let tf = tf2tools_core::Tf2Install::from_path(Path::new(&game))
            .expect("a TF2 install")
            .tf_dir();
        let (_, table) = tf2tools_core::ItemTables::read(&tf)
            .expect("items_game")
            .into_parts();
        let path = table.model(13, TfClass::Scout).expect("the scattergun");
        let model = WeaponModel::load(&StudioPak::open(&tf).expect("a pak"), path).expect("model");
        let held = core_models()(&tf)
            .expect("a model source")
            .weapon(path)
            .expect("a weapon");
        // The packed mesh stays on the CPU beside the core model, so the cache must weigh both.
        assert_eq!(
            held.heap_bytes(),
            model.heap_bytes() + held.mesh().heap_bytes()
        );
    }
}
