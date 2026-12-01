//! The model cache's byte ledger: mesh and texture bytes per loaded model, one cap over both and
//! a second over textures alone, least recently used out first, never a model drawn this frame.

/// The texture pool added to the weapon cache's cap, and the cap on texture bytes alone.
pub const MODEL_TEXTURE_POOL: u64 = 24 << 20;

/// The texture side a model loads at: first person 1024 (BC) or 512, third person 512 or 256.
pub fn texture_side(first_person: bool, compressed: bool) -> u32 {
    match (first_person, compressed) {
        (true, true) => 1024,
        (true, false) | (false, true) => 512,
        (false, false) => 256,
    }
}

/// A texture set did not fit, even with every undrawn model evicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Full;

struct Entry {
    key: String,
    mesh: u64,
    /// Loaded texture sets as (side, bytes).
    textures: Vec<(u32, u64)>,
    /// Sides refused for room or a failed load; cleared only when the model leaves the ledger.
    refused: Vec<u32>,
    /// Use counter value at the last insert or touch; lower is older.
    used: u64,
    /// The frame this model was last drawn in.
    drawn: Option<u64>,
}

impl Entry {
    fn bytes(&self) -> u64 {
        self.mesh + self.texture_bytes()
    }

    fn texture_bytes(&self) -> u64 {
        self.textures.iter().map(|&(_, bytes)| bytes).sum()
    }
}

/// Mesh and texture bytes per key, least recently used out first, never a key touched since
/// the last `begin_frame`.
pub struct CacheLedger {
    cap: u64,
    texture_cap: u64,
    entries: Vec<Entry>,
    clock: u64,
    frame: u64,
}

impl CacheLedger {
    /// `cap` bounds mesh plus texture bytes; `texture_cap` bounds texture bytes.
    pub fn new(cap: u64, texture_cap: u64) -> Self {
        Self {
            cap,
            texture_cap,
            entries: Vec::new(),
            clock: 0,
            frame: 0,
        }
    }

    pub fn total(&self) -> u64 {
        self.entries.iter().map(Entry::bytes).sum()
    }

    pub fn texture_total(&self) -> u64 {
        self.entries.iter().map(Entry::texture_bytes).sum()
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// Marks `key` drawn this frame and most recent; nothing when absent.
    pub fn touch(&mut self, key: &str) {
        let used = self.tick();
        let frame = self.frame;
        if let Some(entry) = self.entry_mut(key) {
            entry.used = used;
            entry.drawn = Some(frame);
        }
    }

    /// Adds a model, evicting least recent undrawn models until `total` fits `cap`. It is added
    /// even if it still does not fit (a drawn model needs its mesh). Returns the evicted keys.
    pub fn insert_mesh(&mut self, key: &str, bytes: u64) -> Vec<String> {
        let used = self.tick();
        match self.entry_mut(key) {
            Some(entry) => {
                entry.mesh = bytes;
                entry.used = used;
            }
            None => self.entries.push(Entry {
                key: key.to_owned(),
                mesh: bytes,
                textures: Vec::new(),
                refused: Vec::new(),
                used,
                drawn: None,
            }),
        }
        // Evict oldest first while over the cap; a mesh that cannot fit stays anyway.
        let mut evicted = Vec::new();
        for victim in self.candidates(key) {
            if self.total() <= self.cap {
                break;
            }
            self.remove(&victim);
            evicted.push(victim);
        }
        evicted
    }

    /// Adds a texture set at `side` to `key`, evicting least recent undrawn other models until
    /// both caps fit. When evicting every undrawn model would not be enough, or `key` is absent,
    /// it evicts nothing, marks the set refused and returns `Err(Full)`.
    pub fn add_textures(&mut self, key: &str, side: u32, bytes: u64) -> Result<Vec<String>, Full> {
        let Some(entry) = self.entries.iter().find(|e| e.key == key) else {
            return Err(Full);
        };
        let old = entry
            .textures
            .iter()
            .find(|&&(s, _)| s == side)
            .map_or(0, |&(_, b)| b);
        // Plan the evictions before making any, so a refusal leaves the ledger untouched.
        let mut total = self.total() - old + bytes;
        let mut textures = self.texture_total() - old + bytes;
        let mut victims = Vec::new();
        for victim in self.candidates(key) {
            if total <= self.cap && textures <= self.texture_cap {
                break;
            }
            if let Some(gone) = self.entries.iter().find(|e| e.key == victim) {
                total -= gone.bytes();
                textures -= gone.texture_bytes();
            }
            victims.push(victim);
        }
        if total > self.cap || textures > self.texture_cap {
            self.refuse(key, side);
            return Err(Full);
        }
        for victim in &victims {
            self.remove(victim);
        }
        if let Some(entry) = self.entry_mut(key) {
            entry.textures.retain(|&(s, _)| s != side);
            entry.textures.push((side, bytes));
            entry.refused.retain(|&s| s != side);
        }
        Ok(victims)
    }

    /// Marks `key`'s set at `side` refused, as a failed load does; nothing when `key` is absent.
    pub fn refuse(&mut self, key: &str, side: u32) {
        if let Some(entry) = self.entry_mut(key)
            && !entry.refused.contains(&side)
        {
            entry.refused.push(side);
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|e| e.key == key)
    }

    pub fn has_textures(&self, key: &str, side: u32) -> bool {
        self.entries
            .iter()
            .any(|e| e.key == key && e.textures.iter().any(|&(s, _)| s == side))
    }

    pub fn refused(&self, key: &str, side: u32) -> bool {
        self.entries
            .iter()
            .any(|e| e.key == key && e.refused.contains(&side))
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn entry_mut(&mut self, key: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.key == key)
    }

    fn remove(&mut self, key: &str) {
        self.entries.retain(|e| e.key != key);
    }

    /// Models that may leave for `keep`: every other model not drawn this frame, oldest first.
    fn candidates(&self, keep: &str) -> Vec<String> {
        let mut out: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.key != keep && e.drawn != Some(self.frame))
            .collect();
        out.sort_by_key(|e| e.used);
        out.into_iter().map(|e| e.key.clone()).collect()
    }
}
