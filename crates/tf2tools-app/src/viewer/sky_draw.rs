//! The map's sky: the thread that loads its six faces.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use tf2tools_core::{SkyBox, TextureLimits, load_sky_box};

use super::renderer::Command;

/// Loads one map's sky; the real one is `load_sky_box`. Blocking; the error is the log line.
pub type SkyLoader = Arc<
    dyn Fn(&Path, &Path, &str, TextureLimits, &AtomicBool) -> Result<SkyBox, String> + Send + Sync,
>;

/// `load_sky_box` with its error as text.
pub fn core_sky() -> SkyLoader {
    Arc::new(|tf_dir, map, name, limits, cancel| {
        load_sky_box(tf_dir, map, name, limits, cancel).map_err(|e| e.to_string())
    })
}

/// One worker's sky loads. Each runs on its own `viewer-sky` thread and loops back one
/// `Command::SkyDone` tagged with the generation it started under, so a newer scene drops it.
pub(crate) struct SkyLoads {
    loader: SkyLoader,
    loopback: mpsc::Sender<Command>,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

impl SkyLoads {
    pub(crate) fn new(loader: SkyLoader, loopback: mpsc::Sender<Command>) -> Self {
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

    /// Starts loading the sky `name`, forgetting any older load.
    pub(crate) fn start(
        &mut self,
        tf_dir: PathBuf,
        map: PathBuf,
        name: String,
        limits: TextureLimits,
    ) {
        self.forget();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        let generation = self.generation;
        let loader = Arc::clone(&self.loader);
        let loopback = self.loopback.clone();
        let spawned = std::thread::Builder::new()
            .name("viewer-sky".into())
            .spawn(move || {
                let result =
                    crate::crash::catching(|| loader(&tf_dir, &map, &name, limits, &cancel))
                        .unwrap_or_else(|payload| Err(crate::crash::panic_text(payload.as_ref())));
                let _ = loopback.send(Command::SkyDone { generation, result });
            });
        // Without a thread the load fails at once, so the viewer still hears that it is over.
        if let Err(error) = spawned {
            let result = Err(format!("no sky thread: {error}"));
            let _ = self.loopback.send(Command::SkyDone { generation, result });
        }
    }

    /// Whether a result from `generation` belongs to the newest load.
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }
}
