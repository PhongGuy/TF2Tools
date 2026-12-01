//! Held weapons: the seam to a loaded weapon model and its bone merge, the byte-capped cache of
//! loaded weapon models and the set of paths that failed.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tf2tools_core::{BoneMatrix, Skeleton};

use super::skin::SkinMesh;

/// How many bytes of weapon models the cache keeps before it evicts.
pub const WEAPON_CACHE_BYTES: usize = 32 << 20;
/// How many failed weapon paths one session remembers.
pub const MAX_FAILED_WEAPONS: usize = 1024;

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
