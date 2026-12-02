//! The demo viewer's UI-free pieces: the map mesh drawn behind a demo, the free-fly and
//! spectator cameras, the demo header, the players at one tick, their tracks over the whole
//! demo and the playback clock.

mod anim_slots;
mod areas;
mod camera;
mod chase;
mod clock;
mod free_fly;
mod header;
mod lightmap;
mod lumps;
mod map_textures;
mod materials;
mod mesh;
mod model_textures;
mod placement;
mod playback;
mod props;
#[cfg(test)]
mod props_real_install;
mod ray_grid;
mod sky;
mod snapshot;
mod studio;
#[cfg(test)]
pub(crate) mod test_support;
mod tracks;
mod vhv;
mod weapon_models;

pub use anim_slots::AnimSlots;
pub use camera::{CameraMode, CameraView, SpectatorCamera, TargetLife};
pub use clock::PlaybackClock;
pub use free_fly::{FlyInput, FreeFly};
pub use header::{DemoHeader, read_demo_header};
pub use map_textures::{
    Lightmap, MapTexture, MapTextures, MaterialLook, TexelFormat, TextureLimits, load_map_textures,
    load_map_textures_capped,
};
pub use materials::Surface;
pub use mesh::{
    LightTile, LightmapLayout, MAX_MAP_BYTES, MAX_MAP_TRIANGLES, MapMaterial, MapMesh,
    MaterialRange, MoverPart, load_map_file, load_map_file_capped, load_map_mesh,
};
pub use model_textures::{GameMaterials, ModelTextures, load_model_textures};
pub use placement::SkyCamera;
pub use playback::{PlaybackEvent, read_demo_playback, read_demo_tracks};
pub use props::{
    MAX_PROP_INSTANCES, MapProps, PropInstance, PropLight, PropModel, load_map_props,
    load_map_props_and_materials, load_prop_models,
};
pub use sky::{SKY_BUDGET_BYTES, SKY_FACES, SkyBox, load_sky_box};
pub use snapshot::{DemoSnapshot, MAX_SNAPSHOT_BYTES, SnapshotPlayer, read_demo_snapshot};
pub use studio::{
    AnimInput, AnimSlot, Animation, ArmsRig, AutoLayer, BoneMatrix, BoneMerge, BonePose, ClassRig,
    MeshGroup, MoveState, Movement, PoseParam, RigBone, RigMesh, Sequence, Skeleton,
    StudioMaterials, StudioPak, ViewAction, ViewEvent, ViewInput, WeaponModel,
};
pub use tracks::{
    DemoKill, DemoTestKill, DemoTestMover, DemoTestParty, DemoTestProp, DemoTestShot, DemoTracks,
    EyePose, FollowPose, KillParty, MAX_DEMO_BYTES, MAX_KILLS, MAX_MOVER_SAMPLES,
    MAX_PROJECTILE_SAMPLES, MAX_PROP_SAMPLES, MAX_TRACK_SAMPLES, MoverPose, PlayerId,
    ProjectileKind, ProjectileView, PropView, TrackCut, TrackedPlayer,
};
pub use vhv::vhv_light;
pub use weapon_models::{ItemTables, WeaponModels};
