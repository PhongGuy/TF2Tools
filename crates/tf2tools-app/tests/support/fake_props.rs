//! A fake prop source: scripted scenes and skins, recording what it was asked.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use tf2tools_app::viewer::prop_draw::{PropLoader, PropSource};
use tf2tools_app::viewer::prop_pack::{PropGroup, PropMesh, PropPlace, PropScene};
use tf2tools_app::viewer::skin_draw::ModelSkins;
use tf2tools_core::{MapMesh, TextureLimits};

/// A 48 x 48 plate around the model origin, normal up, material 0. `facing_up` winds it
/// clockwise seen from above, as Source winds a front face; otherwise it faces down.
pub fn plate(facing_up: bool) -> PropMesh {
    let indices = if facing_up {
        vec![0, 2, 1, 0, 3, 2]
    } else {
        vec![0, 1, 2, 0, 2, 3]
    };
    PropMesh {
        path: "models/plate.mdl".into(),
        positions: vec![
            [-24., -24., 0.],
            [24., -24., 0.],
            [24., 24., 0.],
            [-24., 24., 0.],
        ],
        normals: vec![[0., 0., 1.]; 4],
        uvs: vec![[0., 1.], [1., 1.], [1., 0.], [0., 0.]],
        indices,
        groups: vec![PropGroup {
            first: 0,
            count: 6,
            material: 0,
        }],
    }
}

/// One unturned prop of `model`, skin 0, outside the sky.
pub fn prop_at(model: u32, origin: [f32; 3], light: Option<u32>) -> PropPlace {
    PropPlace {
        model,
        origin,
        angles: [0.; 3],
        skin: 0,
        light,
        in_sky: false,
    }
}

/// One up-facing plate at `origin` lit by the ambient `ambient`.
pub fn one_plate(origin: [f32; 3], ambient: [f32; 3]) -> PropScene {
    PropScene {
        models: vec![plate(true)],
        instances: vec![prop_at(0, origin, None)],
        ambient,
        ..PropScene::default()
    }
}

/// One texture ask: the batch with its limits' side, budget and compression.
pub type TextureAsk = (Vec<(u32, u8)>, u32, u64, bool);

/// How often `props` ran, each texture batch asked for, and every look list `dynamic` was
/// asked for.
#[derive(Debug, Default)]
pub struct PropAsks {
    pub props: usize,
    pub textures: Vec<TextureAsk>,
    pub dynamic: Vec<Vec<(String, u8)>>,
}

type Scene = Arc<dyn Fn(&AtomicBool) -> Result<PropScene, String> + Send + Sync>;
type Skins = Arc<dyn Fn(&[(u32, u8)], TextureLimits) -> Result<ModelSkins, String> + Send + Sync>;
type Dynamic = Arc<dyn Fn(&[(String, u8)], &AtomicBool) -> Result<PropScene, String> + Send + Sync>;

struct FakeSource {
    scene: Scene,
    skins: Skins,
    dynamic: Option<Dynamic>,
    asks: Arc<Mutex<PropAsks>>,
}

impl PropSource for FakeSource {
    fn props(&mut self, _: &MapMesh, cancel: &AtomicBool) -> Result<PropScene, String> {
        self.asks.lock().unwrap().props += 1;
        (self.scene)(cancel)
    }

    fn dynamic(
        &mut self,
        _: &MapMesh,
        looks: &[(String, u8)],
        cancel: &AtomicBool,
    ) -> Result<PropScene, String> {
        self.asks.lock().unwrap().dynamic.push(looks.to_vec());
        match &self.dynamic {
            Some(dynamic) => dynamic(looks, cancel),
            None => Err("no dynamic props".into()),
        }
    }

    fn textures(
        &mut self,
        batch: &[(u32, u8)],
        limits: TextureLimits,
        _: &AtomicBool,
    ) -> Result<ModelSkins, String> {
        let ask = (
            batch.to_vec(),
            limits.max_side(),
            limits.budget_bytes(),
            limits.compressed(),
        );
        self.asks.lock().unwrap().textures.push(ask);
        (self.skins)(batch, limits)
    }
}

/// A loader whose every source answers `scene` and `skins`, and has no dynamic props.
pub fn prop_loader(
    scene: impl Fn(&AtomicBool) -> Result<PropScene, String> + Send + Sync + 'static,
    skins: impl Fn(&[(u32, u8)], TextureLimits) -> Result<ModelSkins, String> + Send + Sync + 'static,
) -> (PropLoader, Arc<Mutex<PropAsks>>) {
    fake_loader(Arc::new(scene), Arc::new(skins), None)
}

/// A loader whose map holds one plate far off screen (so the static stages run in full) and
/// whose dynamic props answer `dynamic`.
pub fn dynamic_prop_loader(
    dynamic: impl Fn(&[(String, u8)], &AtomicBool) -> Result<PropScene, String> + Send + Sync + 'static,
    skins: impl Fn(&[(u32, u8)], TextureLimits) -> Result<ModelSkins, String> + Send + Sync + 'static,
) -> (PropLoader, Arc<Mutex<PropAsks>>) {
    let scene: Scene = Arc::new(|_: &AtomicBool| Ok(one_plate([-900., 32., 50.], [1.; 3])));
    fake_loader(scene, Arc::new(skins), Some(Arc::new(dynamic)))
}

// Every source the loader opens shares the scripted answers and one record of what was asked.
fn fake_loader(
    scene: Scene,
    skins: Skins,
    dynamic: Option<Dynamic>,
) -> (PropLoader, Arc<Mutex<PropAsks>>) {
    let asks = Arc::new(Mutex::new(PropAsks::default()));
    let recorded = Arc::clone(&asks);
    let loader: PropLoader = Arc::new(move |_: &Path, _: &Path| {
        let source = FakeSource {
            scene: Arc::clone(&scene),
            skins: Arc::clone(&skins),
            dynamic: dynamic.clone(),
            asks: Arc::clone(&recorded),
        };
        Box::new(source) as Box<dyn PropSource>
    });
    (loader, asks)
}

pub fn no_skins(_: &[(u32, u8)], _: TextureLimits) -> Result<ModelSkins, String> {
    Err("no prop textures".into())
}
