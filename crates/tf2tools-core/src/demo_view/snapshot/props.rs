//! What a prop entity draws: its precached model, whether its class is a prop, and its pose
//! placed in its parent's frame.

use super::movers::brush_model;
use crate::demo_view::materials::clean;
use crate::demo_view::mesh::angle_matrix;

/// Server classes whose entities draw as props. A taunt prop is left out: it belongs to a player
/// and animates.
pub(crate) const PROP_CLASSES: &[&str] =
    &["CDynamicProp", "CPhysicsProp", "CPhysicsPropMultiplayer"];

/// The `m_fEffects` bit that hides an entity.
pub(crate) const EF_NODRAW: i64 = 0x20;
/// The most parent links a prop's chain may have.
pub(crate) const MAX_PARENT_DEPTH: usize = 8;

/// Origin then angles (pitch, yaw, roll in degrees).
pub(crate) type Pose = ([f32; 3], [f32; 3]);

/// The longest studio model path read, in bytes; Source's MAX_PATH.
const MAX_MODEL_PATH: usize = 260;

/// What one prop life shows from this frame on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PropState {
    Shown {
        model: String,
        origin: [f32; 3],
        angles: [f32; 3],
        skin: u8,
    },
    Hidden,
    Gone,
}

/// A change in what one prop life, keyed by entity and serial, shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PropRow {
    pub entity: u32,
    pub serial: u32,
    pub state: PropState,
}

/// What a model precache slot names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Precached {
    Brush(u32),
    Studio(String),
}

/// `*N` (N > 0) is a brush; a cleaned `.mdl` path of at most 260 bytes with a stem is a studio model.
pub(crate) fn precached(text: &str) -> Option<Precached> {
    if let Some(index) = brush_model(text) {
        return Some(Precached::Brush(index));
    }
    // Refuse before cleaning: `clean` would copy an oversized string and strip a `.vmt` ending.
    let trimmed = text.trim();
    if trimmed.len() > MAX_MODEL_PATH || !trimmed.to_ascii_lowercase().ends_with(".mdl") {
        return None;
    }
    let path = clean(trimmed)?;
    let stem = path.strip_suffix(".mdl")?;
    let named = !stem.is_empty() && !stem.ends_with('/');
    (named && path.len() <= MAX_MODEL_PATH).then_some(Precached::Studio(path))
}

/// Exact match against `PROP_CLASSES`.
pub(crate) fn is_prop_class(name: &str) -> bool {
    PROP_CLASSES.contains(&name)
}

/// `local` placed in `parent`'s frame: the parent's rotation turns the child's offset and
/// orientation, then its origin moves them.
pub(crate) fn compose(parent: Pose, local: Pose) -> Pose {
    let turn = angle_matrix(parent.1);
    let offset = multiply_vector(&turn, local.0);
    let origin = [0, 1, 2].map(|i| offset[i] + parent.0[i]);
    let local_turn = angle_matrix(local.1);
    let both =
        [0, 1, 2].map(|r| [0, 1, 2].map(|c| (0..3).map(|k| turn[r][k] * local_turn[k][c]).sum()));
    (origin, matrix_angles(&both))
}

fn multiply_vector(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

/// Pitch, yaw, roll whose `angle_matrix` is `m` (Source's MatrixAngles).
pub(crate) fn matrix_angles(m: &[[f32; 3]; 3]) -> [f32; 3] {
    let forward = [m[0][0], m[1][0], m[2][0]];
    let xy = forward[0].hypot(forward[1]);
    let pitch = (-forward[2]).atan2(xy);
    if xy > 0.001 {
        [pitch, forward[1].atan2(forward[0]), m[2][1].atan2(m[2][2])].map(f32::to_degrees)
    } else {
        // Straight up or down, yaw and roll turn about one axis, so the roll is folded into the yaw.
        [pitch, (-m[0][1]).atan2(m[1][1]), 0.0].map(f32::to_degrees)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::mesh::angle_matrix;

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    fn near_matrix(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> bool {
        (0..3).all(|r| near(a[r], b[r]))
    }

    #[test]
    fn precache_text_is_a_brush_a_cleaned_studio_model_or_nothing() {
        assert_eq!(precached("*3"), Some(Precached::Brush(3)));
        assert_eq!(
            precached("models/props_gameplay/resupply_locker.mdl"),
            Some(Precached::Studio(
                "models/props_gameplay/resupply_locker.mdl".into()
            ))
        );
        assert_eq!(
            precached(" Models\\Props\\Door.MDL "),
            Some(Precached::Studio("models/props/door.mdl".into()))
        );
        let longest = format!("models/{}.mdl", "a".repeat(260 - 11));
        assert_eq!(
            precached(&longest),
            Some(Precached::Studio(longest.clone()))
        );
        let long = format!("models/{}.mdl", "a".repeat(260));
        for bad in [
            "*0",
            "",
            "maps/cp_foo.bsp",
            "sprites/glow01.vmt",
            "models/../x.mdl",
            "/models/x.mdl",
            "c:/x.mdl",
            ".mdl",
            "models/.mdl",
            long.as_str(),
            "models/x.mdl.vmt",
            "models/x.mdl.vtf",
        ] {
            assert_eq!(precached(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_the_prop_classes_count() {
        for &class in PROP_CLASSES {
            assert!(is_prop_class(class), "{class}");
        }
        for class in [
            "CTFPlayer",
            "CBaseDoor",
            "CTFWearable",
            "CTFRagdoll",
            "CTFTauntProp",
            "cdynamicprop",
            "CBaseAnimating",
        ] {
            assert!(!is_prop_class(class), "{class}");
        }
    }

    #[test]
    fn matrix_angles_inverts_angle_matrix() {
        for a in [
            [0., 0., 0.],
            [15., 100., -5.],
            [-60., -170., 30.],
            [89., 45., 10.],
            [0., 180., 0.],
            [30., -90., 179.],
        ] {
            let back = matrix_angles(&angle_matrix(a));
            assert!(
                near_matrix(angle_matrix(back), angle_matrix(a)),
                "{a:?} came back as {back:?}"
            );
        }
    }

    #[test]
    fn straight_up_folds_the_roll_into_the_yaw() {
        let a = [90., 30., 10.];
        let back = matrix_angles(&angle_matrix(a));
        assert!(near_matrix(angle_matrix(back), angle_matrix(a)), "{back:?}");
        assert_eq!(back[2], 0.);
    }

    #[test]
    fn a_child_turns_and_moves_with_its_parent() {
        let parent = ([100., 0., 0.], [0., 90., 0.]);
        let (origin, angles) = compose(parent, ([10., 0., 0.], [0., 0., 0.]));
        assert!(near(origin, [100., 10., 0.]), "{origin:?}");
        assert!(near(angles, [0., 90., 0.]), "{angles:?}");
        let (_, turned) = compose(parent, ([0.; 3], [0., 90., 0.]));
        assert!(
            near_matrix(angle_matrix(turned), angle_matrix([0., 180., 0.])),
            "{turned:?}"
        );
        // Rotations that don't commute: a child turned to face its parent's left must face along
        // the rolled parent's left axis, which a swapped product would leave on the world's +y.
        let rolled = ([0.; 3], [0., 0., 90.]);
        let (_, facing) = compose(rolled, ([0.; 3], [0., 90., 0.]));
        let column = |m: [[f32; 3]; 3], c: usize| [m[0][c], m[1][c], m[2][c]];
        assert!(
            near(
                column(angle_matrix(facing), 0),
                column(angle_matrix(rolled.1), 1)
            ),
            "{facing:?}"
        );
        let (o, a) = compose(([0.; 3], [0.; 3]), ([1., 2., 3.], [10., 20., 30.]));
        assert!(near(o, [1., 2., 3.]));
        assert!(near_matrix(angle_matrix(a), angle_matrix([10., 20., 30.])));
    }
}
