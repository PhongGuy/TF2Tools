//! Static prop vertex lighting (`sp_<index>.vhv`): vrad's baked per-vertex colours.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the map props loader, Plan 2")
)]

use super::studio::StripGroupCount;

/// More records than any shipped prop has; a larger count is a corrupt file.
pub(crate) const MAX_VHV_RECORDS: usize = 4096;

const HEADER_LEN: usize = 40;
const RECORD_LEN: usize = 28;
const VERSION: u32 = 2;
const VERTEX_SIZE: u32 = 4;

/// One record: the colours of one strip group at one LOD, as raw LE u32 of bytes B, G, R, A.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VhvRecord {
    pub(crate) lod: u32,
    pub(crate) colours: Vec<u32>,
}

/// A parsed `.vhv`: its records in file order, which is vrad's strip group order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Vhv {
    pub(crate) records: Vec<VhvRecord>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum VhvError {
    /// Cut short, a foreign layout, or more records than allowed.
    Malformed,
    /// Baked for a different build of the model.
    Mismatch,
}

impl Vhv {
    /// Version 2, vertex size 4, checksum equal to the MDL's (else Mismatch), at most
    /// MAX_VHV_RECORDS records, every record's colours inside the file and no more colours in
    /// total than the file could hold (else Malformed).
    pub(crate) fn parse(bytes: &[u8], mdl_checksum: u32) -> Result<Vhv, VhvError> {
        let header = |i: usize| u32_at(bytes, 4 * i);
        if bytes.len() < HEADER_LEN || header(0)? != VERSION || header(3)? != VERTEX_SIZE {
            return Err(VhvError::Malformed);
        }
        if header(1)? != mdl_checksum {
            return Err(VhvError::Mismatch);
        }
        let count = header(5)? as usize;
        if count > MAX_VHV_RECORDS {
            return Err(VhvError::Malformed);
        }

        // Records follow the header; each points at its colours by absolute file offset. Records
        // may not claim more colours in total than the file holds, so aliased ranges can't
        // multiply a small file into a huge allocation.
        let mut budget = bytes.len() / 4;
        let records = (0..count)
            .map(|i| {
                let at = HEADER_LEN + i * RECORD_LEN;
                let lod = u32_at(bytes, at)?;
                let colours = u32_at(bytes, at + 4)? as usize;
                let offset = u32_at(bytes, at + 8)? as usize;
                let end = colours
                    .checked_mul(4)
                    .and_then(|len| offset.checked_add(len))
                    .filter(|&end| end <= bytes.len())
                    .ok_or(VhvError::Malformed)?;
                budget = budget.checked_sub(colours).ok_or(VhvError::Malformed)?;
                let colours = bytes[offset..end]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&c| u32::from_le_bytes(c))
                    .collect();
                Ok(VhvRecord { lod, colours })
            })
            .collect::<Result<_, _>>()?;
        Ok(Vhv { records })
    }
}

/// One raw colour as linear light: bytes B, G, R, A; (2c / 255)^2.2 per channel. vrad stores
/// half the gamma-encoded light and the shader doubles it back (Source's overbright of 2).
pub(crate) fn vhv_light(raw: u32) -> [f32; 3] {
    let [b, g, r, _a] = raw.to_le_bytes();
    [r, g, b].map(|c| (2.0 * f32::from(c) / 255.0).powf(2.2))
}

/// True when the records pair 1:1 with `groups`: same count, and each record's lod and colour
/// count equal its group's lod and verts.
pub(crate) fn pairs_with(vhv: &Vhv, groups: &[StripGroupCount]) -> bool {
    vhv.records.len() == groups.len()
        && vhv
            .records
            .iter()
            .zip(groups)
            .all(|(r, g)| r.lod == g.lod && r.colours.len() == g.verts as usize)
}

/// One raw colour per LOD0 vertex, or None. The records must pair with `groups`; each record
/// of a model 0, LOD 0 group takes the next list of `lod0` in order, which must be as long as
/// the record. Colour k goes to vertex `list[k]`; the first colour a vertex gets wins; vertices
/// no record names hold 0. None when the pairing fails, `lod0` has too few or too many lists,
/// or a vertex is at or past `vertex_count`.
pub(crate) fn map_colours(
    vhv: &Vhv,
    groups: &[StripGroupCount],
    lod0: &[Vec<u32>],
    vertex_count: usize,
) -> Option<Vec<u32>> {
    if !pairs_with(vhv, groups) {
        return None;
    }
    let mut out = vec![0u32; vertex_count];
    let mut named = vec![false; vertex_count];
    let mut lists = lod0.iter();
    for (record, group) in vhv.records.iter().zip(groups) {
        if group.model != 0 || group.lod != 0 {
            continue;
        }
        let list = lists.next()?;
        if list.len() != record.colours.len() {
            return None;
        }
        for (&colour, &vertex) in record.colours.iter().zip(list) {
            let v = usize::try_from(vertex).ok().filter(|&v| v < vertex_count)?;
            if !named[v] {
                named[v] = true;
                out[v] = colour;
            }
        }
    }
    lists.next().is_none().then_some(out)
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, VhvError> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or(VhvError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::test_support::vhv_bytes;

    #[test]
    fn records_keep_their_lod_and_colours_in_file_order() {
        let bytes = vhv_bytes(
            2,
            0xABCD,
            4,
            &[
                (0, vec![[1, 2, 3, 255], [4, 5, 6, 255]]),
                (1, vec![[7, 8, 9, 255]]),
            ],
        );
        let vhv = Vhv::parse(&bytes, 0xABCD).unwrap();
        assert_eq!(
            vhv.records,
            [
                VhvRecord {
                    lod: 0,
                    colours: vec![
                        u32::from_le_bytes([1, 2, 3, 255]),
                        u32::from_le_bytes([4, 5, 6, 255])
                    ]
                },
                VhvRecord {
                    lod: 1,
                    colours: vec![u32::from_le_bytes([7, 8, 9, 255])]
                },
            ]
        );
    }

    #[test]
    fn a_wrong_checksum_is_a_mismatch() {
        let bytes = vhv_bytes(2, 1, 4, &[(0, vec![[0; 4]])]);
        assert_eq!(Vhv::parse(&bytes, 2), Err(VhvError::Mismatch));
    }

    #[test]
    fn bad_headers_and_records_are_malformed() {
        let one = vec![[0u8; 4]];
        assert_eq!(
            Vhv::parse(&vhv_bytes(1, 7, 4, &[(0, one.clone())]), 7),
            Err(VhvError::Malformed)
        );
        assert_eq!(
            Vhv::parse(&vhv_bytes(2, 7, 3, &[(0, one.clone())]), 7),
            Err(VhvError::Malformed)
        );
        assert_eq!(
            Vhv::parse(&vhv_bytes(2, 7, 4, &[(0, one.clone())])[..30], 7),
            Err(VhvError::Malformed)
        );
        let mut cut = vhv_bytes(2, 7, 4, &[(0, vec![[0; 4]; 8])]);
        cut.truncate(512 + 4 * 7);
        assert_eq!(Vhv::parse(&cut, 7), Err(VhvError::Malformed));
        let mut many = vhv_bytes(2, 7, 4, &[(0, one)]);
        many[20..24].copy_from_slice(&(MAX_VHV_RECORDS as u32 + 1).to_le_bytes());
        assert_eq!(Vhv::parse(&many, 7), Err(VhvError::Malformed));
        // Two records over the same colours: each fits the file, together they claim more.
        let mut alias = vhv_bytes(2, 7, 4, &[(0, vec![[0; 4]; 200])]);
        alias[20..24].copy_from_slice(&2u32.to_le_bytes());
        let first = alias[40..68].to_vec();
        alias[68..96].copy_from_slice(&first);
        assert_eq!(Vhv::parse(&alias, 7), Err(VhvError::Malformed));
    }

    #[test]
    fn colours_decode_from_bgra_with_overbright_gamma() {
        let raw = u32::from_le_bytes([0, 128, 255, 255]); // B 0, G 128, R 255
        let [r, g, b] = vhv_light(raw);
        assert!((r - 2f32.powf(2.2)).abs() < 1e-4);
        assert!((g - (256f32 / 255.).powf(2.2)).abs() < 1e-5);
        assert_eq!(b, 0.);
    }

    /// vrad's `LinearToVertexLight` under `MathLib_Init(2.2, 2.2, 0, 2.0)`: half the
    /// gamma-encoded light, clipped at one.
    fn vrad_encode(linear: f32) -> u8 {
        (255. * (0.5 * linear.powf(1. / 2.2)).min(1.)).round() as u8
    }

    #[test]
    fn vrad_encoded_light_decodes_within_one_step() {
        let decode = |c: u8| vhv_light(u32::from_le_bytes([c, c, c, 255]))[0];
        for linear in [0.0, 0.001, 0.02, 0.1, 0.25, 0.5, 1.0, 1.7, 3.0, 4.5] {
            let c = vrad_encode(linear);
            let step = decode(c.saturating_add(1)) - decode(c.saturating_sub(1));
            let got = decode(c);
            assert!(
                (got - linear).abs() <= step,
                "{linear}: decoded {got}, step {step}"
            );
        }
        // Light past 2^2.2 clips to the brightest byte, which decodes to that ceiling.
        let ceiling = 2f32.powf(2.2);
        for linear in [ceiling, 6.0, 50.0] {
            assert_eq!(vrad_encode(linear), 255);
            assert!((decode(255) - ceiling).abs() < 1e-4);
        }
    }

    #[test]
    fn records_pair_with_strip_groups_by_lod_and_count() {
        let sg = |lod, verts| StripGroupCount {
            part: 0,
            model: 0,
            lod,
            mesh: 0,
            verts,
        };
        let vhv = Vhv::parse(
            &vhv_bytes(2, 1, 4, &[(0, vec![[0; 4]; 3]), (1, vec![[0; 4]; 2])]),
            1,
        )
        .unwrap();
        assert!(pairs_with(&vhv, &[sg(0, 3), sg(1, 2)]));
        assert!(!pairs_with(&vhv, &[sg(0, 3)]), "count");
        assert!(!pairs_with(&vhv, &[sg(0, 3), sg(1, 3)]), "verts");
        assert!(!pairs_with(&vhv, &[sg(0, 3), sg(0, 2)]), "lod");
    }

    fn tree() -> (Vec<StripGroupCount>, Vec<Vec<u32>>, Vhv) {
        let sg = |model, lod, verts| StripGroupCount {
            part: 0,
            model,
            lod,
            mesh: 0,
            verts,
        };
        let groups = vec![
            sg(0, 0, 3),
            sg(0, 0, 2),
            sg(0, 0, 2),
            sg(0, 1, 3),
            sg(1, 0, 3),
            sg(0, 0, 3),
        ];
        let lod0 = vec![vec![2, 0, 1], vec![3, 4], vec![4, 5], vec![10, 9, 11]];
        let rec = |lod, colours: &[u32]| VhvRecord {
            lod,
            colours: colours.to_vec(),
        };
        let vhv = Vhv {
            records: vec![
                rec(0, &[10, 11, 12]),
                rec(0, &[20, 21]),
                rec(0, &[30, 31]),
                rec(1, &[40, 41, 42]),
                rec(0, &[60, 61, 62]),
                rec(0, &[70, 71, 72]),
            ],
        };
        (groups, lod0, vhv)
    }

    #[test]
    fn colours_land_on_the_vertex_each_lod0_hardware_vertex_names() {
        let (groups, lod0, vhv) = tree();
        // LOD 1 and model 1 records are skipped; vertex 4 keeps the first colour it got (21, not
        // 30); model 1's vertices 6..9 are never named.
        assert_eq!(
            map_colours(&vhv, &groups, &lod0, 12),
            Some(vec![11, 12, 10, 20, 21, 31, 0, 0, 0, 71, 70, 72])
        );
    }

    #[test]
    fn records_that_do_not_pair_or_fit_map_to_nothing() {
        let (groups, lod0, vhv) = tree();
        let short = Vhv {
            records: vhv.records[..5].to_vec(),
        };
        assert_eq!(
            map_colours(&short, &groups, &lod0, 12),
            None,
            "a record short"
        );
        assert_eq!(
            map_colours(&vhv, &groups, &lod0[..3], 12),
            None,
            "a list short"
        );
        let mut extra = lod0.clone();
        extra.push(vec![0]);
        assert_eq!(map_colours(&vhv, &groups, &extra, 12), None, "a list over");
        let mut wrong = lod0.clone();
        wrong[1] = vec![3];
        assert_eq!(
            map_colours(&vhv, &groups, &wrong, 12),
            None,
            "a list shorter than its record"
        );
        assert_eq!(
            map_colours(&vhv, &groups, &lod0, 11),
            None,
            "a vertex past LOD 0"
        );
    }
}
