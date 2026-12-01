//! Bonemerge: a child model (a weapon or a cosmetic) whose bones copy the parent skeleton's
//! bones of the same name, the way Source attaches a held weapon to a player's hand.

use crate::demo_view::studio::MAX_BONES;
use crate::demo_view::studio::pose::BoneMatrix;
use crate::demo_view::studio::types::Skeleton;
use crate::demo_view::studio::values::{inv34, mul34, pose_matrix};
use crate::demo_view::studio::weapon::WeaponModel;

/// How a child model's bones follow a parent skeleton's palette, matched by bone name.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct BoneMerge {
    bones: Vec<MergeBone>,
}

/// One child bone: the parent bone it copies, if any, and what it needs to hang at bind
/// pose when it copies none.
#[derive(Debug, Clone, PartialEq)]
struct MergeBone {
    follows: Option<Follow>,
    parent: Option<usize>,
    bind: BoneMatrix,
    pose_to_bone: BoneMatrix,
}

/// A merged bone's parent index, that bone's bind-to-world matrix and the precomputed
/// factor turning the parent's palette entry into this bone's.
#[derive(Debug, Clone, PartialEq)]
struct Follow {
    bone: usize,
    bone_to_world: BoneMatrix,
    factor: BoneMatrix,
}

impl BoneMerge {
    /// Matches `child`'s bones to `parent`'s by name, as [`BoneMerge::apply`] then follows.
    pub fn new(parent: &Skeleton, child: &WeaponModel) -> BoneMerge {
        BoneMerge::between(parent, child.skeleton())
    }

    /// Matches each of `child`'s first `MAX_BONES` bones to `parent`'s bone of the same name,
    /// ignoring ASCII case; a match whose parent poseToBone has no inverse stays unmatched.
    pub(crate) fn between(parent: &Skeleton, child: &Skeleton) -> BoneMerge {
        let bones = child
            .bones
            .iter()
            .take(MAX_BONES)
            .enumerate()
            .map(|(i, bone)| {
                let follows = parent.find(&bone.name).and_then(|j| {
                    let bone_to_world = inv34(&parent.bones[j].pose_to_bone)?;
                    Some(Follow {
                        bone: j,
                        factor: mul34(&bone_to_world, &bone.pose_to_bone),
                        bone_to_world,
                    })
                });
                MergeBone {
                    follows,
                    // Bones are parent-first; a parent at or after its child is a root.
                    parent: bone.parent.filter(|&p| p < i),
                    bind: pose_matrix(bone.bind.pos, bone.bind.quat),
                    pose_to_bone: bone.pose_to_bone,
                }
            })
            .collect();
        BoneMerge { bones }
    }

    /// Writes min(bone_count, out.len()) skinning matrices from the parent's palette. Pure.
    pub fn apply(&self, parent: &[BoneMatrix], out: &mut [BoneMatrix]) {
        // A merged bone copies its parent bone's palette entry through the precomputed factor;
        // any other bone, or one whose parent matrix is missing from this palette, hangs at
        // its bind pose under its own parent's world, kept on the stack so nothing allocates.
        let mut world = [[[0.; 4]; 3]; MAX_BONES];
        for (i, (bone, o)) in self.bones.iter().zip(out.iter_mut()).enumerate() {
            let followed = bone
                .follows
                .as_ref()
                .and_then(|f| parent.get(f.bone).map(|m| (f, m)));
            *o = match followed {
                Some((f, m)) => {
                    world[i] = mul34(m, &f.bone_to_world);
                    mul34(m, &f.factor)
                }
                None => {
                    world[i] = match bone.parent {
                        Some(p) => mul34(&world[p], &bone.bind),
                        None => bone.bind,
                    };
                    mul34(&world[i], &bone.pose_to_bone)
                }
            };
        }
    }

    /// The parent bone that child bone `bone` follows; None when it hangs at its bind pose.
    pub fn follows(&self, bone: usize) -> Option<usize> {
        self.bones.get(bone)?.follows.as_ref().map(|f| f.bone)
    }

    /// How many child bones this merge drives.
    pub fn bone_count(&self) -> usize {
        self.bones.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::studio::anim::BonePose;
    use crate::demo_view::studio::types::{RigBone, Skeleton};
    use crate::demo_view::studio::values::{mul34, pose_matrix};

    const ID: BoneMatrix = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
    const JUNK: BoneMatrix = [[9.; 4]; 3];
    fn translate(v: [f32; 3]) -> BoneMatrix {
        pose_matrix(v, [0., 0., 0., 1.])
    }
    /// A bone `pos` from its parent, unrotated, whose poseToBone undoes its model-space bind position `world`.
    fn bone(name: &str, parent: Option<usize>, pos: [f32; 3], world: [f32; 3]) -> RigBone {
        RigBone {
            name: name.to_owned(),
            parent,
            bind: BonePose::new(pos, [0., 0., 0., 1.]),
            pose_to_bone: translate(world.map(|v| -v)),
        }
    }
    fn point(m: &BoneMatrix, p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }
    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-4)
    }
    /// A root at the origin and its `weapon_bone` 10 units along x.
    fn body() -> Skeleton {
        Skeleton {
            bones: vec![
                bone("root", None, [0.; 3], [0.; 3]),
                bone("weapon_bone", Some(0), [10., 0., 0.], [10., 0., 0.]),
            ],
        }
    }
    fn weapon(bones: Vec<RigBone>) -> Skeleton {
        Skeleton { bones }
    }
    fn hand_and_barrel() -> Skeleton {
        weapon(vec![
            bone("weapon_bone", None, [0.; 3], [0.; 3]),
            bone("barrel", Some(0), [0., 0., 3.], [0., 0., 3.]),
        ])
    }

    #[test]
    fn identical_skeletons_return_the_parent_palette() {
        let merge = BoneMerge::between(&body(), &body());
        let parent = [
            pose_matrix([1., 2., 3.], [0., 0., 0.6, 0.8]),
            pose_matrix([4., 5., 6.], [0.6, 0., 0., 0.8]),
        ];
        let mut out = [ID; 2];
        merge.apply(&parent, &mut out);
        for (a, b) in out
            .iter()
            .flatten()
            .flatten()
            .zip(parent.iter().flatten().flatten())
        {
            assert!((a - b).abs() < 1e-5, "{out:?}");
        }
    }

    #[test]
    fn a_merged_bone_follows_the_parent_bone_through_a_turn() {
        let merge = BoneMerge::between(
            &body(),
            &weapon(vec![bone("weapon_bone", None, [0.; 3], [0.; 3])]),
        );
        assert_eq!(merge.follows(0), Some(1));
        // The hand turns 90 degrees about z and sits at (10, 5, 0).
        let hand = pose_matrix([10., 5., 0.], [0., 0., 0.707_106_77, 0.707_106_77]);
        let mut out = [ID; 1];
        merge.apply(&[ID, mul34(&hand, &translate([-10., 0., 0.]))], &mut out);
        assert!(near(point(&out[0], [1., 0., 0.]), [10., 6., 0.]), "{out:?}");
    }

    #[test]
    fn an_unmatched_bone_hangs_under_its_parent_at_bind() {
        let merge = BoneMerge::between(&body(), &hand_and_barrel());
        assert_eq!(merge.follows(1), None);
        let mut out = [ID; 2];
        merge.apply(&[ID, translate([0., 5., 0.])], &mut out);
        assert!(near(point(&out[1], [0., 0., 3.]), [10., 5., 3.]), "{out:?}");
    }

    #[test]
    fn a_bone_with_no_merged_ancestor_hangs_from_the_origin() {
        let stray = weapon(vec![
            bone("stray", None, [1., 2., 3.], [1., 2., 3.]),
            bone("stray_tip", Some(0), [0., 0., 1.], [1., 2., 4.]),
        ]);
        let mut out = [JUNK; 2];
        BoneMerge::between(&body(), &stray).apply(&[ID, ID], &mut out);
        assert!(
            near(point(&out[0], [1., 2., 3.]), [1., 2., 3.])
                && near(point(&out[1], [1., 2., 4.]), [1., 2., 4.]),
            "{out:?}"
        );
    }

    #[test]
    fn names_match_ignoring_case() {
        let merge = BoneMerge::between(
            &body(),
            &weapon(vec![bone("Weapon_Bone", None, [0.; 3], [0.; 3])]),
        );
        assert_eq!(merge.follows(0), Some(1));
    }

    #[test]
    fn a_parent_at_or_after_its_child_is_a_root() {
        let mut out = [JUNK];
        BoneMerge::between(
            &body(),
            &weapon(vec![bone("odd", Some(0), [1., 0., 0.], [1., 0., 0.])]),
        )
        .apply(&[ID, ID], &mut out);
        assert!(near(point(&out[0], [1., 0., 0.]), [1., 0., 0.]), "{out:?}");
    }

    #[test]
    fn a_short_parent_palette_or_output_never_panics() {
        let merge = BoneMerge::between(&body(), &hand_and_barrel());
        // The hand's matrix is missing, so the weapon hangs at its own bind pose.
        let mut out = [JUNK; 2];
        merge.apply(&[ID], &mut out);
        assert!(
            near(point(&out[0], [0.; 3]), [0.; 3])
                && near(point(&out[1], [0., 0., 3.]), [0., 0., 3.]),
            "{out:?}"
        );
        let mut one = [JUNK; 1];
        merge.apply(&[ID, ID], &mut one);
        assert_eq!(merge.bone_count(), 2);
    }

    #[test]
    fn a_singular_parent_pose_to_bone_leaves_the_bone_unmatched() {
        let mut body = body();
        body.bones[1].pose_to_bone = [[0.; 4]; 3];
        let merge = BoneMerge::between(
            &body,
            &weapon(vec![bone("weapon_bone", None, [0.; 3], [0.; 3])]),
        );
        assert_eq!(merge.follows(0), None);
        let mut out = [JUNK];
        merge.apply(&[ID, translate([0., 5., 0.])], &mut out);
        assert!(out[0].iter().flatten().all(|v| v.is_finite()), "{out:?}");
    }
}
