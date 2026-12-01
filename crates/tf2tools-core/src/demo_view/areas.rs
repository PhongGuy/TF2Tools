//! Which area a point stands in, walked from the map's node tree and its raw leaf lump.
//!
//! vbsp sorts its leaf copy by cluster, so node children (raw leaf indices) cannot index it;
//! the areas are read from lump 10 itself, at the lump's own version.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the map props loader, Plan 2")
)]

use super::lumps::{LUMP_LEAFS, MAX_LUMP_BYTES, lump_version, read_lump};

/// One node of the BSP tree: its plane, and children where a negative child is leaf `!child`.
#[derive(Debug, Clone)]
pub(crate) struct AreaNode {
    pub(crate) normal: [f32; 3],
    pub(crate) dist: f32,
    pub(crate) children: [i32; 2],
}

/// The node tree and each raw leaf's area (None for a solid leaf).
#[derive(Debug, Clone)]
pub(crate) struct MapAreas {
    leaf_areas: Vec<Option<u16>>,
    nodes: Vec<AreaNode>,
}

const CONTENTS_SOLID: i32 = 1;
const AREA_BITS: i16 = 0x1ff;

impl MapAreas {
    /// Areas from lump 10 at its own version and the node tree from vbsp's (unsorted) nodes and
    /// planes. None when the leaf lump's version is not 0 or 1, its size is not a multiple of
    /// the record, or a node names a plane that does not exist.
    pub(crate) fn read(bsp_bytes: &[u8], bsp: &vbsp::Bsp) -> Option<MapAreas> {
        let stride = match lump_version(bsp_bytes, LUMP_LEAFS)? {
            0 => 56,
            1 => 32,
            _ => return None,
        };
        let lump = read_lump(bsp_bytes, LUMP_LEAFS, MAX_LUMP_BYTES).ok()?;
        if lump.len() % stride != 0 {
            return None;
        }
        // Each record opens with contents (i32), cluster (i16) and area plus flags (i16).
        let leaf_areas = lump
            .chunks_exact(stride)
            .map(|leaf| {
                let contents = i32::from_le_bytes([leaf[0], leaf[1], leaf[2], leaf[3]]);
                let area = i16::from_le_bytes([leaf[6], leaf[7]]) & AREA_BITS;
                (contents & CONTENTS_SOLID == 0).then_some(area as u16)
            })
            .collect();
        let nodes = bsp
            .nodes
            .iter()
            .map(|node| {
                let plane = bsp.planes.get(usize::try_from(node.plane_index).ok()?)?;
                Some(AreaNode {
                    normal: [plane.normal.x, plane.normal.y, plane.normal.z],
                    dist: plane.dist,
                    children: node.children,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(MapAreas::from_parts(leaf_areas, nodes))
    }

    pub(crate) fn from_parts(leaf_areas: Vec<Option<u16>>, nodes: Vec<AreaNode>) -> MapAreas {
        MapAreas { leaf_areas, nodes }
    }

    /// The area of the leaf holding `point`; None for a solid leaf, a bad index or a node cycle.
    pub(crate) fn area_at(&self, point: [f32; 3]) -> Option<u16> {
        // A tree visits each node at most once on the way down, so a walk longer than the
        // node count has met a cycle. A point on the plane goes front, as in Source.
        let mut child = 0i32;
        for _ in 0..self.nodes.len() {
            let node = self.nodes.get(usize::try_from(child).ok()?)?;
            let side: f32 = (0..3).map(|i| node.normal[i] * point[i]).sum::<f32>() - node.dist;
            child = node.children[usize::from(side < 0.)];
            if child < 0 {
                return self.leaf_area(!child as usize);
            }
        }
        None
    }

    /// Raw leaf `leaf`'s area; None when solid or out of range.
    pub(crate) fn leaf_area(&self, leaf: usize) -> Option<u16> {
        self.leaf_areas.get(leaf).copied().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::test_support::{BspOptions, Split, bsp};

    fn split_map(leaf_version: i32, back_solid: bool) -> Vec<u8> {
        bsp(&BspOptions {
            leaf_version,
            split: Some(Split { back_solid }),
            ..BspOptions::default()
        })
    }

    #[test]
    fn areas_come_from_the_raw_leaves_not_vbsps_sorted_copy() {
        for version in [0, 1] {
            let map = split_map(version, false);
            let parsed = vbsp::Bsp::read(&map).unwrap();
            // vbsp's copy is sorted by cluster, so the back leaf (cluster 0, area 2) comes first.
            assert_eq!(
                parsed.leaves.iter().next().unwrap().area_and_flags & 0x1ff,
                2
            );
            let areas = MapAreas::read(&map, &parsed).unwrap();
            assert_eq!(areas.area_at([40., 10., 5.]), Some(1), "front, v{version}");
            assert_eq!(areas.area_at([10., 10., 5.]), Some(2), "back, v{version}");
            assert_eq!(areas.leaf_area(0), Some(1));
            assert_eq!(areas.leaf_area(1), Some(2));
            assert_eq!(areas.leaf_area(2), None);
        }
    }

    #[test]
    fn a_point_on_the_plane_goes_front() {
        let map = split_map(1, false);
        let areas = MapAreas::read(&map, &vbsp::Bsp::read(&map).unwrap()).unwrap();
        assert_eq!(areas.area_at([32., 0., 0.]), Some(1));
    }

    #[test]
    fn a_solid_leaf_has_no_area() {
        let map = split_map(1, true);
        let areas = MapAreas::read(&map, &vbsp::Bsp::read(&map).unwrap()).unwrap();
        assert_eq!(areas.area_at([10., 10., 5.]), None);
        assert_eq!(areas.leaf_area(1), None);
        assert_eq!(areas.area_at([40., 10., 5.]), Some(1));
    }

    #[test]
    fn the_one_leaf_map_is_area_zero() {
        let map = bsp(&BspOptions::default());
        let areas = MapAreas::read(&map, &vbsp::Bsp::read(&map).unwrap()).unwrap();
        assert_eq!(areas.area_at([1., 1., 1.]), Some(0));
    }

    #[test]
    fn a_node_cycle_or_bad_child_gives_none() {
        let looped = AreaNode {
            normal: [1., 0., 0.],
            dist: 0.,
            children: [0, 0],
        };
        assert_eq!(
            MapAreas::from_parts(vec![Some(3)], vec![looped]).area_at([1., 0., 0.]),
            None
        );
        let past_nodes = AreaNode {
            normal: [1., 0., 0.],
            dist: 0.,
            children: [5, -1],
        };
        assert_eq!(
            MapAreas::from_parts(vec![Some(3)], vec![past_nodes]).area_at([1., 0., 0.]),
            None
        );
        let past_leaves = AreaNode {
            normal: [1., 0., 0.],
            dist: 0.,
            children: [-9, -1],
        };
        assert_eq!(
            MapAreas::from_parts(vec![Some(3)], vec![past_leaves]).area_at([1., 0., 0.]),
            None
        );
        let good = AreaNode {
            normal: [1., 0., 0.],
            dist: 0.,
            children: [-1, -1],
        };
        assert_eq!(
            MapAreas::from_parts(vec![Some(3)], vec![good]).area_at([1., 0., 0.]),
            Some(3)
        );
    }
}
