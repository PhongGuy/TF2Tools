//! Where a map's static props stand, which of them sit in the 3D skybox, and the map's ambient.

use vbsp::StaticPropLumpFlags;

use super::areas::MapAreas;
use super::materials::clean;
use crate::panic_mark::catching;

/// One drawn static prop, as the map's sprp lump places it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StaticPlacement {
    /// Position in the sprp lump, counting dropped props; names `sp_<index>.vhv`.
    pub(crate) index: u32,
    /// Cleaned path, starting `models/` and ending `.mdl`.
    pub(crate) model: String,
    pub(crate) origin: [f32; 3],
    pub(crate) angles: [f32; 3],
    pub(crate) skin: u8,
    pub(crate) in_sky: bool,
    /// False when the prop is flagged to skip per-vertex lighting.
    pub(crate) vertex_lit: bool,
}

/// The 3D skybox's camera: where the skybox is drawn from and how much it is scaled up.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct SkyCamera {
    pub(crate) origin: [f32; 3],
    pub(crate) scale: f32,
}

impl SkyCamera {
    /// Where the skybox is drawn from, in map units.
    pub fn origin(&self) -> [f32; 3] {
        self.origin
    }

    /// How many times larger the skybox appears than it is built, in 1..=256.
    pub fn scale(&self) -> f32 {
        self.scale
    }
}

/// The first `sky_camera` entity with a finite origin and a scale in 1..=256.
pub(crate) fn sky_camera(bsp: &vbsp::Bsp) -> Option<SkyCamera> {
    bsp.entities
        .iter()
        .filter(|e| e.prop("classname") == Some("sky_camera"))
        .find_map(|camera| {
            let scale: f32 = camera.prop("scale")?.trim().parse().ok()?;
            let origin = vec3(camera.prop("origin"));
            let valid = scale.is_finite()
                && (1.0..=256.0).contains(&scale)
                && origin.iter().all(|c| c.is_finite());
            valid.then_some(SkyCamera { origin, scale })
        })
}

/// A map's static props, its sky camera and the area it stands in, and its ambient light.
#[derive(Debug)]
pub(crate) struct MapPlacement {
    pub(crate) statics: Vec<StaticPlacement>,
    #[cfg_attr(not(test), expect(dead_code, reason = "the sky pass, Plan 4"))]
    pub(crate) sky: Option<SkyCamera>,
    #[cfg_attr(not(test), expect(dead_code, reason = "the sky pass, Plan 4"))]
    pub(crate) sky_area: Option<u16>,
    ldr_ambient: [f32; 3],
    hdr_ambient: Option<[f32; 3]>,
}

impl MapPlacement {
    /// The `light_environment` ambient as linear colour; HDR falls back to the LDR value.
    pub(crate) fn ambient(&self, hdr: bool) -> [f32; 3] {
        match self.hdr_ambient {
            Some(hdr_ambient) if hdr => hdr_ambient,
            _ => self.ldr_ambient,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum PlacementError {
    Unreadable(String),
}

/// The ambient of a map with no usable `light_environment`.
pub(crate) const DEFAULT_AMBIENT: [f32; 3] = [0.5; 3];

/// Reads the map once; a vbsp failure or panic is Unreadable.
pub(crate) fn read_placement(bsp_bytes: &[u8]) -> Result<MapPlacement, PlacementError> {
    // vbsp unwraps on corrupt indices, so a panic is an unreadable map, not a crash.
    catching(|| read(bsp_bytes))
        .unwrap_or_else(|_| Err(PlacementError::Unreadable("the map reader panicked".into())))
}

fn read(bsp_bytes: &[u8]) -> Result<MapPlacement, PlacementError> {
    let bsp = vbsp::Bsp::read(bsp_bytes).map_err(|e| PlacementError::Unreadable(e.to_string()))?;
    let areas = MapAreas::read(bsp_bytes, &bsp);
    let entity = |class: &str| {
        bsp.entities
            .iter()
            .find(|e| e.prop("classname") == Some(class))
    };

    let sky = sky_camera(&bsp);
    let sky_area = sky.and_then(|camera| areas.as_ref()?.area_at(camera.origin));

    // A prop is in the skybox when any leaf it touches lies in the sky camera's area; a leaf
    // range past the leaf list touches nothing.
    let in_sky = |first: u16, count: u16| -> bool {
        let (Some(area), Some(areas)) = (sky_area, areas.as_ref()) else {
            return false;
        };
        let first = usize::from(first);
        let leaves = &bsp.static_props.leaf.leaves;
        leaves
            .get(first..first + usize::from(count))
            .is_some_and(|range| {
                range
                    .iter()
                    .any(|&l| areas.leaf_area(usize::from(l)) == Some(area))
            })
    };

    // The index counts every record, hidden or not, because it names the prop's .vhv file.
    // Names come through `.get` so no prop type can index past the dictionary.
    let statics = bsp
        .static_props
        .props
        .props
        .iter()
        .enumerate()
        .filter(|(_, prop)| !prop.flags.contains(StaticPropLumpFlags::NO_DRAW))
        .filter_map(|(index, prop)| {
            let name = bsp
                .static_props
                .dict
                .name
                .get(usize::from(prop.prop_type))?;
            let model = clean(name.as_str())?;
            if !model.starts_with("models/") || !model.ends_with(".mdl") {
                return None;
            }
            Some(StaticPlacement {
                index: u32::try_from(index).ok()?,
                model,
                origin: [prop.origin.x, prop.origin.y, prop.origin.z],
                angles: [prop.angles.pitch, prop.angles.yaw, prop.angles.roll],
                skin: prop.skin.clamp(0, 255) as u8,
                in_sky: in_sky(prop.first_leaf, prop.leaf_count),
                vertex_lit: !prop
                    .flags
                    .contains(StaticPropLumpFlags::NO_PER_VERTEX_LIGHTING),
            })
        })
        .collect();

    // vbsp lowercases the whole entity lump, so `_ambientHDR` is looked up as `_ambienthdr`.
    let env = entity("light_environment");
    let ldr_ambient = env
        .as_ref()
        .and_then(|e| light_for_string(e.prop("_ambient")?))
        .unwrap_or(DEFAULT_AMBIENT);
    let hdr_ambient = env.and_then(|e| light_for_string(e.prop("_ambienthdr")?));
    Ok(MapPlacement {
        statics,
        sky,
        sky_area,
        ldr_ambient,
        hdr_ambient,
    })
}

// vrad's LightForString: "r g b [brightness]" in gamma bytes, each channel to linear and
// scaled by brightness / 255. A negative channel means "unset" (HDR's "-1 -1 -1 1" defers to
// LDR); any negative, NaN or infinite number is refused so light always stays finite.
fn light_for_string(text: &str) -> Option<[f32; 3]> {
    let numbers: Vec<f32> = text
        .split_whitespace()
        .take(4)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if numbers.iter().any(|n| !n.is_finite() || *n < 0.0) {
        return None;
    }
    let [r, g, b] = <[f32; 3]>::try_from(numbers.get(..3)?).ok()?;
    let scale = numbers.get(3).copied().unwrap_or(255.0) / 255.0;
    Some([r, g, b].map(|c| (c / 255.0).powf(2.2) * scale))
}

// Three space-separated floats, missing or bad parts 0, as the map mesh reads entity vectors.
fn vec3(text: Option<&str>) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (slot, part) in out.iter_mut().zip(text.unwrap_or("").split_whitespace()) {
        *slot = part.parse().unwrap_or(0.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::test_support::{BspOptions, PropSpec, Split, bsp};

    fn sky_map(camera: &str, props: Vec<PropSpec>, leaves: Vec<u16>) -> Vec<u8> {
        bsp(&BspOptions {
            leaf_version: 1,
            split: Some(Split { back_solid: false }),
            entities: vec![camera.to_owned()],
            props,
            prop_leaves: leaves,
            ..BspOptions::default()
        })
    }

    #[test]
    fn props_are_placed_with_clean_names_and_their_sprp_index() {
        let mut hidden = PropSpec::at("models/hidden.mdl", [0.; 3]);
        hidden.flags = 0x4;
        let mut shown = PropSpec::at("Models\\Props\\Crate.MDL", [1., 2., 3.]);
        shown.angles = [0., 90., 0.];
        shown.skin = 2;
        let map = bsp(&BspOptions {
            props: vec![hidden, shown],
            ..BspOptions::default()
        });
        let got = read_placement(&map).unwrap();
        assert_eq!(
            got.statics,
            [StaticPlacement {
                index: 1,
                model: "models/props/crate.mdl".into(),
                origin: [1., 2., 3.],
                angles: [0., 90., 0.],
                skin: 2,
                in_sky: false,
                vertex_lit: true,
            }]
        );
    }

    #[test]
    fn bad_props_are_skipped_without_panicking() {
        let climbs = PropSpec::at("models/../../secret.mdl", [0.; 3]);
        let not_mdl = PropSpec::at("models/a.vmt", [0.; 3]);
        let mut odd_skin = PropSpec::at("models/b.mdl", [0.; 3]);
        odd_skin.skin = -3;
        let mut unlit = PropSpec::at("models/c.mdl", [0.; 3]);
        unlit.flags = 0x40;
        unlit.skin = 300;
        let map = bsp(&BspOptions {
            props: vec![climbs, not_mdl, odd_skin, unlit],
            ..BspOptions::default()
        });
        let got = read_placement(&map).unwrap().statics;
        let summary: Vec<(u32, &str, u8, bool)> = got
            .iter()
            .map(|p| (p.index, p.model.as_str(), p.skin, p.vertex_lit))
            .collect();
        assert_eq!(
            summary,
            [
                (2, "models/b.mdl", 0, true),
                (3, "models/c.mdl", 255, false)
            ]
        );
    }

    #[test]
    fn props_touching_the_sky_cameras_area_are_in_the_sky() {
        let mut front = PropSpec::at("models/top.mdl", [40., 0., 0.]);
        front.first_leaf = 0;
        front.leaf_count = 1;
        let mut back = PropSpec::at("models/bottom.mdl", [10., 0., 0.]);
        back.first_leaf = 1;
        back.leaf_count = 1;
        let mut past = PropSpec::at("models/lost.mdl", [10., 0., 0.]);
        past.first_leaf = 7;
        past.leaf_count = 3;
        let camera = "\"classname\" \"sky_camera\"\n\"origin\" \"40 10 5\"\n\"scale\" \"16\"";
        let got = read_placement(&sky_map(camera, vec![front, back, past], vec![0, 1])).unwrap();
        assert_eq!(
            got.sky,
            Some(SkyCamera {
                origin: [40., 10., 5.],
                scale: 16.
            })
        );
        assert_eq!(got.sky_area, Some(1));
        let flags: Vec<bool> = got.statics.iter().map(|p| p.in_sky).collect();
        assert_eq!(flags, [true, false, false]);
    }

    #[test]
    fn a_missing_or_bad_sky_camera_means_no_sky() {
        for camera in [
            "\"classname\" \"info_target\"\n\"origin\" \"40 10 5\"",
            "\"classname\" \"sky_camera\"\n\"origin\" \"40 10 5\"\n\"scale\" \"0\"",
            "\"classname\" \"sky_camera\"\n\"origin\" \"40 10 5\"\n\"scale\" \"nan\"",
            "\"classname\" \"sky_camera\"\n\"origin\" \"40 10 5\"\n\"scale\" \"1000\"",
            "\"classname\" \"sky_camera\"\n\"origin\" \"40 10 5\"",
            "\"classname\" \"sky_camera\"\n\"origin\" \"40 NaN 5\"\n\"scale\" \"16\"",
            "\"classname\" \"sky_camera\"\n\"origin\" \"inf 10 5\"\n\"scale\" \"16\"",
        ] {
            let mut prop = PropSpec::at("models/top.mdl", [40., 0., 0.]);
            prop.leaf_count = 1;
            let got = read_placement(&sky_map(camera, vec![prop], vec![0])).unwrap();
            assert_eq!((got.sky, got.sky_area), (None, None), "{camera}");
            assert!(!got.statics[0].in_sky, "{camera}");
        }
    }

    #[test]
    fn a_valid_sky_camera_after_an_invalid_one_is_taken() {
        let good = "\"classname\" \"sky_camera\"\n\"origin\" \"40 10 5\"\n\"scale\" \"16\"";
        for bad in [
            "\"classname\" \"sky_camera\"\n\"origin\" \"1 2 3\"\n\"scale\" \"0\"",
            "\"classname\" \"sky_camera\"\n\"origin\" \"1 nan 3\"\n\"scale\" \"8\"",
        ] {
            let map = bsp(&BspOptions {
                entities: vec![bad.into(), good.into()],
                ..BspOptions::default()
            });
            let camera = sky_camera(&vbsp::Bsp::read(&map).unwrap());
            assert_eq!(
                camera,
                Some(SkyCamera {
                    origin: [40., 10., 5.],
                    scale: 16.
                }),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_sky_camera_reads_from_a_parsed_map() {
        let map = bsp(&BspOptions {
            entities: vec![
                "\"classname\" \"sky_camera\"\n\"origin\" \"40 10 5\"\n\"scale\" \"16\"".into(),
            ],
            ..BspOptions::default()
        });
        let camera = sky_camera(&vbsp::Bsp::read(&map).unwrap()).unwrap();
        assert_eq!((camera.origin(), camera.scale()), ([40., 10., 5.], 16.));
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn ambient_follows_vrads_light_for_string() {
        let env = |ldr: &str, hdr: &str| {
            bsp(&BspOptions {
                entities: vec![format!(
                    "\"classname\" \"light_environment\"\n\"_ambient\" \"{ldr}\"\n\"_ambientHDR\" \"{hdr}\""
                )],
                ..BspOptions::default()
            })
        };
        let g = |c: f32| (c / 255.).powf(2.2);
        let got = read_placement(&env("255 128 0 200", "-1 -1 -1 1")).unwrap();
        let ldr = [g(255.) * 200. / 255., g(128.) * 200. / 255., 0.];
        assert!(close(got.ambient(false), ldr));
        assert!(close(got.ambient(true), ldr), "HDR -1 means the LDR value");
        let got = read_placement(&env("255 128 0 200", "10 20 30 100")).unwrap();
        assert!(close(
            got.ambient(true),
            [
                g(10.) * 100. / 255.,
                g(20.) * 100. / 255.,
                g(30.) * 100. / 255.
            ]
        ));
        let got = read_placement(&env("0 -5 0 200", "0 0 -1 100")).unwrap();
        assert!(
            close(got.ambient(false), DEFAULT_AMBIENT) && close(got.ambient(true), DEFAULT_AMBIENT),
            "any negative channel is unset, never NaN light"
        );
        let got = read_placement(&env("64 64 64 -200", "-1 -1 -1 1")).unwrap();
        assert_eq!(
            got.ambient(false),
            DEFAULT_AMBIENT,
            "a negative brightness is refused, never negative light"
        );
        for text in ["nan 0 0", "64 64 64 nan", "64 inf 64", "64 64 64 1e39"] {
            let got = read_placement(&env(text, "-1 -1 -1 1")).unwrap();
            assert_eq!(got.ambient(false), DEFAULT_AMBIENT, "{text}");
        }
        let got = read_placement(&env("64 64 64", "-1 -1 -1 1")).unwrap();
        assert!(
            close(got.ambient(false), [g(64.); 3]),
            "brightness defaults to 255"
        );
        let got = read_placement(&env("bad", "")).unwrap();
        assert_eq!(got.ambient(false), DEFAULT_AMBIENT);
        let none = read_placement(&bsp(&BspOptions::default())).unwrap();
        assert_eq!(
            (none.ambient(false), none.ambient(true)),
            (DEFAULT_AMBIENT, DEFAULT_AMBIENT)
        );
    }

    #[test]
    fn an_unreadable_map_is_an_error() {
        assert!(matches!(
            read_placement(b"not a map"),
            Err(PlacementError::Unreadable(_))
        ));
    }
}
