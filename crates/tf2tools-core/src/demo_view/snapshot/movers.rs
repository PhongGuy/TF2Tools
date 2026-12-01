//! Brush entities that move (doors, gates, lifts): their brush model and pose as sent.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};

use tf_demo_parser::ParserState;
use tf_demo_parser::demo::message::packetentities::{PacketEntity, UpdateType};
use tf_demo_parser::demo::sendprop::{SendProp, SendPropIdentifier};
use tf_demo_parser::demo::vector::Vector;

use super::weapons::NULL_HANDLE;

const ORIGIN: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_vecOrigin");
const ANGLES: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_angRotation");
const MODEL: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_nModelIndex");
const PARENT: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "moveparent");

/// Precache slots past this are ignored; Source networks model indices in at most 13 bits.
const MAX_PRECACHE: usize = 1 << 13;
/// Entity indices past this are ignored, as Source has at most 2048 edicts.
const MAX_ENTITIES: u32 = 1 << 11;
/// Largest coordinate or angle a pose may carry before it is refused.
const MAX_COORD: f32 = 65_536.0;

/// One moving brush model's pose, sent only when it changed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MoverRow {
    pub model: u32,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
}

/// One `DT_BaseEntity` prop a mover is read from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MoverProp {
    Origin([f32; 3]),
    Angles([f32; 3]),
    Model(i64),
    Parent(i64),
}

/// The mover props of one entity update; an Enter reads its baseline under its own props.
pub(crate) fn mover_props(entity: &PacketEntity, state: &ParserState) -> Vec<MoverProp> {
    if entity.update_type == UpdateType::Enter {
        entity.props(state).filter_map(|p| mover_prop(&p)).collect()
    } else {
        entity.props.iter().filter_map(mover_prop).collect()
    }
}

// One prop as a mover prop, or None for any prop movers do not read.
fn mover_prop(prop: &SendProp) -> Option<MoverProp> {
    let vector = || Vector::try_from(&prop.value).ok().map(|v| [v.x, v.y, v.z]);
    let integer = || i64::try_from(&prop.value).ok();
    match prop.identifier {
        id if id == ORIGIN => vector().map(MoverProp::Origin),
        id if id == ANGLES => vector().map(MoverProp::Angles),
        id if id == MODEL => integer().map(MoverProp::Model),
        id if id == PARENT => integer().map(MoverProp::Parent),
        _ => None,
    }
}

/// The brush model number N of a precache string `*N`; None for anything else or `*0`.
pub(crate) fn brush_model(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('*')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&n| n > 0)
}

// What one entity last sent, and the row last emitted for it.
#[derive(Debug, Default, Clone, Copy)]
struct Entity {
    origin: Option<[f32; 3]>,
    angles: [f32; 3],
    model: Option<i64>,
    parented: bool,
    emitted: Option<MoverRow>,
}

/// Every entity's brush model and pose, turning changes into rows the next frame takes.
#[derive(Default)]
pub(crate) struct Movers {
    precache: Vec<Option<u32>>,
    entities: HashMap<u32, Entity>,
    dirty: Vec<u32>,
    // Set when a precache slot changes, since any entity may name it.
    all_dirty: bool,
    // Rows wait here by entity until a real frame takes them, so signon packets lose none.
    pending: Cell<BTreeMap<u32, MoverRow>>,
}

impl Movers {
    /// A `modelprecache` entry at `index`; when the slot's model changes, every known entity
    /// is looked at again at the next flush, since one may name the slot. An entry without
    /// text changed only its userdata, so the slot keeps its model.
    pub(crate) fn precache(&mut self, index: usize, text: Option<&str>) {
        let Some(text) = text else {
            return;
        };
        if index >= MAX_PRECACHE {
            return;
        }
        if self.precache.len() <= index {
            self.precache.resize(index + 1, None);
        }
        let model = brush_model(text);
        if self.precache[index] != model {
            self.precache[index] = model;
            self.all_dirty = true;
        }
    }

    /// One entity update: `enter` starts a new life, then the props apply in order.
    pub(crate) fn update(&mut self, entity: u32, enter: bool, props: &[MoverProp]) {
        if entity >= MAX_ENTITIES || (!enter && props.is_empty()) {
            return;
        }
        let state = self.entities.entry(entity).or_default();
        if enter {
            *state = Entity::default();
        }
        for prop in props {
            match *prop {
                MoverProp::Origin(o) => state.origin = Some(o),
                MoverProp::Angles(a) => state.angles = a,
                MoverProp::Model(m) => state.model = Some(m),
                MoverProp::Parent(p) => state.parented = p != NULL_HANDLE,
            }
        }
        self.dirty.push(entity);
    }

    /// Forgets a deleted entity; its last pose stays with whoever already took it.
    pub(crate) fn remove(&mut self, entity: u32) {
        self.entities.remove(&entity);
    }

    /// Turns every entity touched since the last flush into a row when its pose changed.
    pub(crate) fn flush(&mut self) {
        let pending = self.pending.get_mut();
        if std::mem::take(&mut self.all_dirty) {
            self.dirty.clear();
            self.dirty.extend(self.entities.keys());
        }
        for entity in self.dirty.drain(..) {
            let Some(state) = self.entities.get_mut(&entity) else {
                continue;
            };
            let Some(row) = row_of(state, &self.precache) else {
                continue;
            };
            if state.emitted != Some(row) {
                state.emitted = Some(row);
                pending.insert(entity, row);
            }
        }
    }

    /// The rows waiting since the last take, by entity.
    pub(crate) fn take_rows(&self) -> Vec<MoverRow> {
        self.pending.take().into_values().collect()
    }
}

// The row an entity draws as: an unparented `*N` model with a pose on the map.
fn row_of(state: &Entity, precache: &[Option<u32>]) -> Option<MoverRow> {
    let slot = usize::try_from(state.model?).ok()?;
    let model = (*precache.get(slot)?)?;
    let origin = state.origin?;
    let sane = origin
        .iter()
        .chain(&state.angles)
        .all(|c| c.is_finite() && c.abs() <= MAX_COORD);
    (sane && !state.parented).then_some(MoverRow {
        model,
        origin,
        angles: state.angles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use MoverProp::{Angles, Model, Origin, Parent};

    fn door(model: i64, z: f32) -> Vec<MoverProp> {
        vec![
            Model(model),
            Origin([100., 200., z]),
            Angles([0., 90., 0.]),
            Parent(NULL_HANDLE),
        ]
    }

    fn seen(m: &mut Movers) -> Vec<MoverRow> {
        m.flush();
        m.take_rows()
    }

    fn movers() -> Movers {
        let mut m = Movers::default();
        m.precache(1, Some("maps/cp_foo.bsp"));
        m.precache(2, Some("*3"));
        m.precache(3, Some("*12"));
        m
    }

    #[test]
    fn the_four_props_decode_from_their_base_entity_values() {
        use tf_demo_parser::demo::sendprop::SendPropValue;
        use tf_demo_parser::demo::vector::Vector;
        let prop = |identifier, value| SendProp {
            index: 0,
            identifier,
            value,
        };
        let v = Vector {
            x: 1.,
            y: 2.,
            z: 3.,
        };
        assert_eq!(
            mover_prop(&prop(ORIGIN, SendPropValue::Vector(v))),
            Some(Origin([1., 2., 3.]))
        );
        assert_eq!(
            mover_prop(&prop(ANGLES, SendPropValue::Vector(v))),
            Some(Angles([1., 2., 3.]))
        );
        assert_eq!(
            mover_prop(&prop(MODEL, SendPropValue::Integer(7))),
            Some(Model(7))
        );
        assert_eq!(
            mover_prop(&prop(PARENT, SendPropValue::Integer(NULL_HANDLE))),
            Some(Parent(NULL_HANDLE))
        );
        let other = SendPropIdentifier::new("DT_BaseEntity", "m_iTeamNum");
        assert_eq!(mover_prop(&prop(other, SendPropValue::Integer(2))), None);
    }

    #[test]
    fn only_star_numbers_above_zero_are_brush_models() {
        assert_eq!(brush_model("*3"), Some(3));
        assert_eq!(brush_model("*120"), Some(120));
        for bad in [
            "*0",
            "*",
            "3",
            "*-1",
            "*+1",
            "* 1",
            "*1a",
            "*99999999999",
            "models/a.mdl",
        ] {
            assert_eq!(brush_model(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_door_entity_emits_its_brush_model_and_pose() {
        let mut m = movers();
        m.update(40, true, &door(2, 0.));
        let rows = seen(&mut m);
        assert_eq!(
            rows,
            [MoverRow {
                model: 3,
                origin: [100., 200., 0.],
                angles: [0., 90., 0.],
            }]
        );
    }

    #[test]
    fn rows_are_sent_only_on_change() {
        let mut m = movers();
        m.update(40, true, &door(2, 0.));
        assert_eq!(seen(&mut m).len(), 1);
        m.update(40, false, &[Origin([100., 200., 0.])]);
        assert!(seen(&mut m).is_empty(), "same pose");
        m.update(40, false, &[Origin([100., 200., 8.])]);
        assert_eq!(seen(&mut m)[0].origin, [100., 200., 8.]);
        m.update(40, false, &[Angles([0., 95., 0.])]);
        let rows = seen(&mut m);
        assert_eq!(
            (rows[0].origin, rows[0].angles),
            ([100., 200., 8.], [0., 95., 0.])
        );
    }

    #[test]
    fn rows_wait_until_taken_and_keep_the_latest_per_entity() {
        let mut m = movers();
        m.update(40, true, &door(2, 0.));
        m.flush();
        m.update(40, false, &[Origin([100., 200., 4.])]);
        m.flush();
        m.update(41, true, &door(3, 0.));
        m.flush();
        let rows = m.take_rows();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].model, rows[0].origin[2]), (3, 4.));
        assert_eq!(rows[1].model, 12);
        assert!(m.take_rows().is_empty());
    }

    #[test]
    fn non_brush_unknown_and_world_models_emit_nothing() {
        let mut m = movers();
        m.precache(4, Some("*0"));
        m.update(40, true, &door(1, 0.));
        m.update(41, true, &door(4, 0.));
        m.update(42, true, &door(99, 0.));
        m.update(43, true, &door(-1, 0.));
        m.update(44, true, &[Origin([1., 2., 3.])]);
        assert!(seen(&mut m).is_empty());
    }

    #[test]
    fn a_parented_entity_is_skipped() {
        let mut m = movers();
        let mut props = door(2, 0.);
        props[3] = Parent(5 | (1 << 11));
        m.update(40, true, &props);
        assert!(seen(&mut m).is_empty());
        m.update(40, false, &[Parent(NULL_HANDLE)]);
        assert_eq!(seen(&mut m).len(), 1, "unparented again");
    }

    #[test]
    fn a_pose_off_the_map_or_not_finite_is_refused() {
        let mut m = movers();
        m.update(40, true, &door(2, 70_000.));
        m.update(41, true, &door(2, f32::NAN));
        let mut bad_angle = door(3, 0.);
        bad_angle[2] = Angles([0., f32::INFINITY, 0.]);
        m.update(42, true, &bad_angle);
        assert!(seen(&mut m).is_empty());
    }

    #[test]
    fn out_of_range_slots_and_entities_are_ignored() {
        let mut m = movers();
        m.precache(MAX_PRECACHE, Some("*5"));
        m.update(40, true, &door(MAX_PRECACHE as i64, 0.));
        m.update(MAX_ENTITIES, true, &door(2, 0.));
        assert!(seen(&mut m).is_empty());
    }

    #[test]
    fn a_late_precache_entry_resolves_entities_already_seen() {
        let mut m = Movers::default();
        m.update(40, true, &door(2, 0.));
        assert!(seen(&mut m).is_empty());
        m.precache(2, Some("*3"));
        assert_eq!(seen(&mut m)[0].model, 3);
    }

    #[test]
    fn a_new_life_resends_its_pose_and_a_removed_entity_is_forgotten() {
        let mut m = movers();
        m.update(40, true, &door(2, 0.));
        seen(&mut m);
        m.remove(40);
        m.update(40, true, &door(2, 0.));
        assert_eq!(seen(&mut m).len(), 1, "recreated at rest");
        m.remove(40);
        m.update(40, false, &[Origin([0., 0., 1.])]);
        assert!(seen(&mut m).is_empty(), "a delta without a model");
    }
}
