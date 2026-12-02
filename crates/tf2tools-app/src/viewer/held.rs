//! Held weapons: the seam to a loaded weapon model and its bone merge, the byte-capped cache of
//! loaded weapon models, the set of paths that failed, and the worker's weapon state with its
//! texture sets, all weighed by one model cache ledger.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use tf2tools_core::{
    AnimInput, BoneMatrix, Skeleton, StudioMaterials, Team, TfClass, WeaponModels,
};

use super::model_cache::{CacheLedger, MODEL_TEXTURE_POOL};
use super::rig::Rig;
use super::skin::SkinMesh;
use super::skin_draw::{GpuSkins, LookGroup, ModelSkins};

/// How many bytes of weapon models the cache keeps before it evicts.
pub const WEAPON_CACHE_BYTES: usize = 32 << 20;
/// How many failed weapon paths one session remembers.
pub const MAX_FAILED_WEAPONS: usize = 1024;

/// The model cache's caps: `cache` over mesh and texture bytes together, `textures` over
/// texture bytes alone. The app always uses the default; tests shrink it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelCaps {
    pub cache: u64,
    pub textures: u64,
}

impl Default for ModelCaps {
    fn default() -> Self {
        Self {
            cache: WEAPON_CACHE_BYTES as u64 + MODEL_TEXTURE_POOL,
            textures: MODEL_TEXTURE_POOL,
        }
    }
}

/// A weapon's bone map onto one parent skeleton.
pub trait Merge: Send + Sync {
    /// Bones `apply` writes; at most skin::MAX_BONES.
    fn bones(&self) -> usize;
    /// The weapon's model-space bones from the parent's posed model-space bones.
    fn apply(&self, parent: &[BoneMatrix], out: &mut [BoneMatrix]);
}

/// A loaded weapon model as the worker uses it.
pub trait Held: Send + Sync {
    fn mesh(&self) -> &SkinMesh;
    /// Its merge onto the skeleton `parent` (a body rig's, or a first-person arms rig's); None
    /// when `parent` is None and the model cannot merge without one.
    fn merge_onto(&self, parent: Option<&Skeleton>) -> Option<Arc<dyn Merge>>;
    /// CPU bytes held.
    fn heap_bytes(&self) -> usize;
    /// GPU upload bytes of its mesh.
    fn gpu_bytes(&self) -> usize;
    /// Its material table, when its textures can be loaded.
    fn materials(&self) -> Option<&StudioMaterials> {
        None
    }
}

/// One cached value with its weight, the frame it was last touched and its insertion order.
struct Entry<V> {
    value: V,
    bytes: usize,
    touched: u64,
    order: u64,
}

/// Values by path, evicted least recently touched first once over `cap` bytes.
pub struct ByteLru<V> {
    entries: HashMap<String, Entry<V>>,
    cap: usize,
    bytes: usize,
    next_order: u64,
}

impl<V> ByteLru<V> {
    /// An empty cache that holds at most `cap` bytes outside the current frame.
    pub fn new(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            cap,
            bytes: 0,
            next_order: 0,
        }
    }

    /// Inserts (replacing the same key), then evicts until within cap, never an entry touched
    /// at `frame`; returns the evicted keys, oldest first.
    pub fn insert(&mut self, key: String, value: V, bytes: usize, frame: u64) -> Vec<String> {
        self.remove(&key);
        let order = self.next_order;
        self.next_order += 1;
        self.bytes += bytes;
        self.entries.insert(
            key,
            Entry {
                value,
                bytes,
                touched: frame,
                order,
            },
        );

        // The table bounds the entry count, so a linear scan for the oldest is cheap. Entries
        // touched this frame are in use by the pose being drawn, so the cache may stay over cap.
        let mut evicted = Vec::new();
        while self.bytes > self.cap {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, entry)| entry.touched != frame)
                .min_by_key(|(_, entry)| (entry.touched, entry.order))
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else { break };
            self.remove(&oldest);
            evicted.push(oldest);
        }
        evicted
    }

    /// Looks up and touches at `frame`.
    pub fn get(&mut self, key: &str, frame: u64) -> Option<&V> {
        let entry = self.entries.get_mut(key)?;
        entry.touched = frame;
        Some(&entry.value)
    }

    /// Looks up without touching.
    pub fn peek(&self, key: &str) -> Option<&V> {
        self.entries.get(key).map(|entry| &entry.value)
    }

    /// Takes `key` out with its bytes; None when absent.
    pub fn remove(&mut self, key: &str) -> Option<V> {
        let entry = self.entries.remove(key)?;
        self.bytes -= entry.bytes;
        Some(entry.value)
    }

    /// The bytes the held entries weigh.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// How many entries are held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Paths that failed this session, at most `cap`.
pub struct FailedPaths {
    paths: HashSet<String>,
    cap: usize,
}

impl FailedPaths {
    /// An empty set that stores at most `cap` paths.
    pub fn new(cap: usize) -> Self {
        Self {
            paths: HashSet::new(),
            cap,
        }
    }

    /// Remembers `path`; false when the set is full and it was not stored.
    pub fn insert(&mut self, path: &str) -> bool {
        if self.paths.contains(path) {
            return true;
        }
        if self.is_full() {
            return false;
        }
        self.paths.insert(path.to_owned());
        true
    }

    /// Whether `path` failed before.
    pub fn contains(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    /// Whether no further path can be stored.
    pub fn is_full(&self) -> bool {
        self.paths.len() >= self.cap
    }
}

/// A loaded weapon model with its mesh uploaded once and its merge onto each class's body.
pub(crate) struct GpuHeld {
    held: Arc<dyn Held>,
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
    // Cloned once, so each texture request shares it with the loader thread.
    materials: Option<Arc<StudioMaterials>>,
    // Classes share weapon paths (shotguns) but not skeletons, so each class merges once, on
    // its first pose holding this model.
    merges: [OnceLock<Option<Arc<dyn Merge>>>; 9],
}

impl GpuHeld {
    pub(crate) fn upload(device: &wgpu::Device, held: Arc<dyn Held>) -> Self {
        let (vertices, indices) = super::renderer::upload_mesh(device, held.mesh());
        let materials = held.materials().cloned().map(Arc::new);
        Self {
            held,
            vertices,
            indices,
            materials,
            merges: std::array::from_fn(|_| OnceLock::new()),
        }
    }

    pub(crate) fn mesh(&self) -> &SkinMesh {
        self.held.mesh()
    }

    /// A fresh merge onto `parent`, for a skeleton that is no class's body (the arms).
    pub(crate) fn merge_onto(&self, parent: Option<&Skeleton>) -> Option<Arc<dyn Merge>> {
        self.held.merge_onto(parent)
    }

    /// This model's merge onto `class`'s body `rig`, built on the class's first call and kept;
    /// None when it cannot merge, and the weapon is then not drawn.
    pub(crate) fn merge_for(&self, class: TfClass, rig: &dyn Rig) -> Option<Arc<dyn Merge>> {
        let index = TfClass::ALL.iter().position(|c| *c == class)?;
        let merge = self.merges.get(index)?;
        merge
            .get_or_init(|| self.held.merge_onto(rig.skeleton()))
            .clone()
    }
}

/// One folder's weapons on the render worker: the table naming each weapon's model, the
/// uploaded models and their texture sets, the paths being loaded and the paths that failed.
/// The ledger decides every eviction, so the cache itself is unbounded.
pub(crate) struct Weapons {
    table: Option<Arc<WeaponModels>>,
    cache: ByteLru<GpuHeld>,
    ledger: CacheLedger,
    /// Uploaded texture sets per path, one per side.
    sets: HashMap<String, Vec<(u32, GpuSkins)>>,
    /// Texture sets asked for and not yet back.
    pending: HashMap<String, Vec<u32>>,
    /// Paths whose texture failure was logged, so each is logged once.
    sets_logged: FailedPaths,
    loading: HashSet<String>,
    failed: FailedPaths,
    /// Moves once per pose; the touch stamp for cache lookups. The ledger decides evictions.
    frame: u64,
    /// Whether the full failed set was logged, so it is logged once.
    full_logged: bool,
}

impl Default for Weapons {
    fn default() -> Self {
        Self::new(ModelCaps::default())
    }
}

impl Weapons {
    /// An empty folder's weapons whose models and textures fit `caps`.
    pub(crate) fn new(caps: ModelCaps) -> Self {
        Self {
            table: None,
            cache: ByteLru::new(usize::MAX),
            ledger: CacheLedger::new(caps.cache, caps.textures),
            sets: HashMap::new(),
            pending: HashMap::new(),
            sets_logged: FailedPaths::new(MAX_FAILED_WEAPONS),
            loading: HashSet::new(),
            failed: FailedPaths::new(MAX_FAILED_WEAPONS),
            frame: 0,
            full_logged: false,
        }
    }

    /// Arms players with `table`'s models from now on.
    pub(crate) fn set_table(&mut self, table: Arc<WeaponModels>) {
        self.table = Some(table);
    }

    /// Starts a new pose; touches from here on keep their weapons through its inserts.
    pub(crate) fn next_pose(&mut self) {
        self.frame += 1;
    }

    /// The model path of the weapon `input` holds, touched when cached. A path neither cached,
    /// loading nor failed is returned to be asked for, unless the failed set is full.
    pub(crate) fn wanted(&mut self, input: &AnimInput) -> Option<String> {
        self.wanted_by(input.weapon()?, input.class())
    }

    /// `wanted` for `class` holding the item `defindex`, as the first-person arms ask.
    pub(crate) fn wanted_by(&mut self, defindex: u32, class: TfClass) -> Option<String> {
        let table = self.table.as_ref()?;
        let path = table.model(defindex, class)?;
        if self.cache.get(path, self.frame).is_some()
            || self.loading.contains(path)
            || self.failed.contains(path)
        {
            return None;
        }
        if self.failed.is_full() {
            if !self.full_logged {
                self.full_logged = true;
                tracing::warn!("too many weapon models failed; the demo viewer asks for no more");
            }
            return None;
        }
        Some(path.to_owned())
    }

    /// The cached weapon `input` holds and its path, touched at this pose.
    pub(crate) fn held(&mut self, input: &AnimInput) -> Option<(&str, &GpuHeld)> {
        self.held_by(input.weapon()?, input.class())
    }

    /// `held` for `class` holding the item `defindex`, as the first-person arms ask.
    pub(crate) fn held_by(&mut self, defindex: u32, class: TfClass) -> Option<(&str, &GpuHeld)> {
        let table = self.table.as_ref()?;
        let path = table.model(defindex, class)?;
        let gpu = self.cache.get(path, self.frame)?;
        Some((path, gpu))
    }

    /// The cached weapon at `path`, untouched; None once it was evicted.
    pub(crate) fn peek(&self, path: &str) -> Option<&GpuHeld> {
        self.cache.peek(path)
    }

    /// Notes that `path` was asked for, so it is not asked again while it loads.
    pub(crate) fn asked(&mut self, path: String) {
        self.loading.insert(path);
    }

    /// Settles `path`: a loaded model is cached at its CPU and GPU bytes, evicting older ones;
    /// a failure is remembered and logged once. Returns whether it loaded.
    pub(crate) fn done(&mut self, path: &str, held: Result<GpuHeld, String>) -> bool {
        self.loading.remove(path);
        match held {
            Ok(gpu) => {
                let bytes = gpu.held.heap_bytes() + gpu.held.gpu_bytes();
                self.cache.insert(path.to_owned(), gpu, bytes, self.frame);
                let evicted = self.ledger.insert_mesh(path, bytes as u64);
                self.evict(&evicted);
                true
            }
            Err(error) => {
                if self.failed.insert(path) {
                    tracing::warn!(path, %error, "the demo viewer draws this weapon as nothing");
                }
                false
            }
        }
    }

    /// The RED and BLU skins `class` holding `defindex` names.
    pub(crate) fn skins(&self, defindex: u32, class: TfClass) -> [u8; 2] {
        let Some(table) = &self.table else {
            return [0, 1];
        };
        [Team::Red, Team::Blue].map(|team| table.skin(defindex, class, team))
    }

    /// Starts a frame for the ledger; models touched after it are not evicted until the next.
    pub(crate) fn begin_frame(&mut self) {
        self.ledger.begin_frame();
    }

    /// Marks `path` drawn this frame.
    pub(crate) fn touch(&mut self, path: &str) {
        self.ledger.touch(path);
    }

    /// The materials to ask `path`'s set at `side` with: a cached model with materials whose
    /// set is neither loaded, pending nor refused (for room or a failed load).
    pub(crate) fn wants_textures(&self, path: &str, side: u32) -> Option<Arc<StudioMaterials>> {
        let held = self.cache.peek(path)?;
        self.wants(path, side, held.materials.as_ref())
    }

    /// Puts a class's first-person arms in the ledger under `key` at mesh bytes 0 when absent
    /// (their mesh lives in the session's arms slots), and marks them drawn this frame.
    pub(crate) fn touch_arms(&mut self, key: &str) {
        if !self.ledger.contains(key) {
            let evicted = self.ledger.insert_mesh(key, 0);
            self.evict(&evicted);
        }
        self.ledger.touch(key);
    }

    /// `wants_textures` for arms under `key`, whose materials live beside them.
    pub(crate) fn wants_arms_textures(
        &self,
        key: &str,
        side: u32,
        materials: Option<&Arc<StudioMaterials>>,
    ) -> Option<Arc<StudioMaterials>> {
        if !self.ledger.contains(key) {
            return None;
        }
        self.wants(key, side, materials)
    }

    // Runs for every drawn model each frame, so it looks things up by `&str` and allocates
    // nothing until a set is wanted.
    fn wants(
        &self,
        key: &str,
        side: u32,
        materials: Option<&Arc<StudioMaterials>>,
    ) -> Option<Arc<StudioMaterials>> {
        if self.ledger.has_textures(key, side)
            || self.ledger.refused(key, side)
            || has_side(&self.pending, key, side)
        {
            return None;
        }
        materials.cloned()
    }

    /// Notes that `path`'s set at `side` was asked for.
    pub(crate) fn asked_textures(&mut self, path: &str, side: u32) {
        add_side(&mut self.pending, path, side);
    }

    /// Settles `path`'s set at `side`: a loaded set the ledger makes room for is uploaded by
    /// `upload`, evicting older models; a failure is refused in the ledger, so it is not asked
    /// again while its model stays cached, and logged once per path.
    /// Returns whether it was uploaded.
    pub(crate) fn textures_done(
        &mut self,
        path: &str,
        side: u32,
        result: Result<ModelSkins, String>,
        upload: impl FnOnce(&ModelSkins) -> GpuSkins,
    ) -> bool {
        remove_side(&mut self.pending, path, side);
        let skins = match result {
            Ok(skins) => skins,
            Err(error) => {
                self.ledger.refuse(path, side);
                if !self.sets_logged.contains(path) && self.sets_logged.insert(path) {
                    tracing::warn!(path, %error, "the demo viewer draws this weapon untextured");
                }
                return false;
            }
        };
        let Ok(evicted) = self.ledger.add_textures(path, side, skins.bytes()) else {
            return false;
        };
        self.evict(&evicted);
        let sets = self.sets.entry(path.to_owned()).or_default();
        sets.retain(|(s, _)| *s != side);
        sets.push((side, upload(&skins)));
        true
    }

    /// The looks of `path`'s set at `side`, one row per batch entry (0 RED, 1 BLU).
    pub(crate) fn looks(&self, path: &str, side: u32) -> Option<&[Vec<LookGroup>]> {
        let sets = self.sets.get(path)?;
        let (_, set) = sets.iter().find(|(s, _)| *s == side)?;
        Some(&set.looks)
    }

    /// Mesh and texture bytes the ledger counts.
    pub(crate) fn cache_bytes(&self) -> u64 {
        self.ledger.total()
    }

    /// Texture bytes the ledger counts.
    pub(crate) fn texture_bytes(&self) -> u64 {
        self.ledger.texture_total()
    }

    // Drops what the ledger evicted: each model's buffers and its texture sets, so drawing it
    // again loads it afresh. GPU objects drop here, on the device's worker.
    fn evict(&mut self, keys: &[String]) {
        for key in keys {
            self.cache.remove(key);
            self.sets.remove(key);
        }
    }
}

// Texture sides noted per weapon path, looked up by `&str` so a frame's checks allocate nothing.
fn has_side(sides: &HashMap<String, Vec<u32>>, path: &str, side: u32) -> bool {
    sides.get(path).is_some_and(|s| s.contains(&side))
}

fn add_side(sides: &mut HashMap<String, Vec<u32>>, path: &str, side: u32) {
    match sides.get_mut(path) {
        Some(s) if s.contains(&side) => {}
        Some(s) => s.push(side),
        None => {
            sides.insert(path.to_owned(), vec![side]);
        }
    }
}

fn remove_side(sides: &mut HashMap<String, Vec<u32>>, path: &str, side: u32) {
    if let Some(s) = sides.get_mut(path) {
        s.retain(|&x| x != side);
        if s.is_empty() {
            sides.remove(path);
        }
    }
}
