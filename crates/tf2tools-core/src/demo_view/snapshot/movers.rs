//! Brush entities that move (doors, gates, lifts): their brush model and pose as sent. Prop
//! entities are read from the same tracker, composed onto their parents.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use tf_demo_parser::ParserState;
use tf_demo_parser::demo::message::packetentities::{PacketEntity, UpdateType};
use tf_demo_parser::demo::sendprop::{SendProp, SendPropIdentifier};
use tf_demo_parser::demo::vector::Vector;

use super::props::{
    EF_NODRAW, MAX_PARENT_DEPTH, Pose, Precached, PropRow, PropState, compose, precached,
};
use super::weapons::NULL_HANDLE;

const ORIGIN: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_vecOrigin");
const ANGLES: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_angRotation");
const MODEL: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_nModelIndex");
const PARENT: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "moveparent");
const SKIN: SendPropIdentifier = SendPropIdentifier::new("DT_BaseAnimating", "m_nSkin");
const EFFECTS: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_fEffects");
const ATTACHMENT: SendPropIdentifier =
    SendPropIdentifier::new("DT_BaseEntity", "m_iParentAttachment");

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

/// One send prop a mover or a prop entity is read from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MoverProp {
    Origin([f32; 3]),
    Angles([f32; 3]),
    Model(i64),
    Parent(i64),
    Skin(i64),
    Effects(i64),
    Attachment(i64),
}

/// What an Enter brings: the entity's serial and whether its class is a prop class.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Life {
    pub serial: u32,
    pub prop: bool,
}

/// What a prop entity shows now. The model is the precache slot's shared text, so comparing two
/// `Seen`s never clones a string.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Seen {
    Shown {
        model: Arc<str>,
        origin: [f32; 3],
        angles: [f32; 3],
        skin: u8,
    },
    Hidden,
}

/// The mover props of one entity update; an Enter reads its baseline under its own props.
pub(crate) fn mover_props(entity: &PacketEntity, state: &ParserState) -> Vec<MoverProp> {
    if entity.update_type == UpdateType::Enter {
        // The baseline comes first so the entity's own props, applied after it, win. Reading it
        // in place skips the copy and dedup `PacketEntity::props` makes of every prop.
        enter_props(&entity.get_baseline_props(state), &entity.props)
    } else {
        entity.props.iter().filter_map(mover_prop).collect()
    }
}

// An Enter's baseline then its own props, in that order, so applying them in turn lets the
// entity's own values win.
fn enter_props(baseline: &[SendProp], own: &[SendProp]) -> Vec<MoverProp> {
    baseline.iter().chain(own).filter_map(mover_prop).collect()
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
        id if id == SKIN => integer().map(MoverProp::Skin),
        id if id == EFFECTS => integer().map(MoverProp::Effects),
        id if id == ATTACHMENT => integer().map(MoverProp::Attachment),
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

// What one entity last sent, and the row last emitted for it. The parent is an entity index.
#[derive(Debug, Default, Clone, Copy)]
struct Entity {
    origin: Option<[f32; 3]>,
    angles: [f32; 3],
    model: Option<i64>,
    parent: Option<u32>,
    skin: i64,
    effects: i64,
    attachment: i64,
    prop: bool,
    emitted: Option<MoverRow>,
}

// The prop life an entity holds: its serial, whether it sent a row, and what it last sent.
#[derive(Debug)]
struct LifeSent {
    serial: u32,
    sent: bool,
    last: Option<Seen>,
}

// What a model precache slot names, kept in the form its reader wants.
#[derive(Debug, Clone, PartialEq)]
enum Slot {
    Brush(u32),
    Studio(Arc<str>),
}

/// Every entity's brush model and pose, turning changes into rows the next frame takes.
#[derive(Default)]
pub(crate) struct Movers {
    precache: Vec<Option<Slot>>,
    entities: HashMap<u32, Entity>,
    dirty: Vec<u32>,
    // Set when a precache slot changes, since any entity may name it.
    all_dirty: bool,
    // Rows wait here by entity until a real frame takes them, so signon packets lose none.
    pending: Cell<BTreeMap<u32, MoverRow>>,
    // Prop lives by entity, and each parent index's children, so a moved parent re-poses them.
    lives: HashMap<u32, LifeSent>,
    children: HashMap<u32, Vec<u32>>,
    // Prop rows wait by life, so a Gone and the next life's first row both survive one flush.
    // Re-entering with the same serial before `take_props` overwrites a waiting Gone, on
    // purpose: the tracks then see that life go on.
    pending_props: Cell<BTreeMap<(u32, u32), PropRow>>,
    #[cfg(test)]
    evaluated: usize,
    #[cfg(test)]
    walks: usize,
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
        let slot = precached(text).map(|p| match p {
            Precached::Brush(n) => Slot::Brush(n),
            Precached::Studio(path) => Slot::Studio(path.into()),
        });
        if self.precache[index] != slot {
            self.precache[index] = slot;
            self.all_dirty = true;
        }
    }

    /// One entity update: a `life` (sent on Enter) starts a new one, then the props apply in order.
    pub(crate) fn update(&mut self, entity: u32, life: Option<Life>, props: &[MoverProp]) {
        if entity >= MAX_ENTITIES || (life.is_none() && props.is_empty()) {
            return;
        }
        // A new serial or a class that is no longer a prop ends the life the entity held.
        if let Some(life) = life {
            let ended = self
                .lives
                .get(&entity)
                .is_some_and(|old| !life.prop || old.serial != life.serial);
            if ended {
                self.end_life(entity);
            }
            if life.prop {
                self.lives.entry(entity).or_insert(LifeSent {
                    serial: life.serial,
                    sent: false,
                    last: None,
                });
            }
        }
        let state = self.entities.entry(entity).or_default();
        let parent_before = state.parent;
        if let Some(life) = life {
            *state = Entity {
                prop: life.prop,
                ..Entity::default()
            };
        }
        for prop in props {
            match *prop {
                MoverProp::Origin(o) => state.origin = Some(o),
                MoverProp::Angles(a) => state.angles = a,
                MoverProp::Model(m) => state.model = Some(m),
                // A handle's low 11 bits are the entity index; its serial is not matched.
                MoverProp::Parent(p) => {
                    state.parent = u32::try_from(p & 0x7FF).ok().filter(|_| p != NULL_HANDLE);
                }
                MoverProp::Skin(s) => state.skin = s,
                MoverProp::Effects(e) => state.effects = e,
                MoverProp::Attachment(a) => state.attachment = a,
            }
        }
        let parent_after = state.parent;
        if parent_before != parent_after {
            self.unlink(entity, parent_before);
            if let Some(parent) = parent_after {
                self.children.entry(parent).or_default().push(entity);
            }
        }
        self.dirty.push(entity);
    }

    /// Forgets a deleted entity; its last pose stays with whoever already took it. A prop life
    /// that sent a row sends Gone, and the entity's children are looked at again.
    pub(crate) fn remove(&mut self, entity: u32) {
        self.end_life(entity);
        // Its own child list stays: the children still name this index, and Source resends their
        // parent when the index is reused, which relinks them.
        if let Some(state) = self.entities.remove(&entity) {
            self.unlink(entity, state.parent);
            self.dirty.push(entity);
        }
    }

    // Drops the entity's prop life, sending Gone for it when it ever sent a row.
    fn end_life(&mut self, entity: u32) {
        if let Some(old) = self.lives.remove(&entity).filter(|old| old.sent) {
            let row = PropRow {
                entity,
                serial: old.serial,
                state: PropState::Gone,
            };
            self.pending_props
                .get_mut()
                .insert((entity, old.serial), row);
        }
    }

    // Takes `entity` off its old parent's child list.
    fn unlink(&mut self, entity: u32, parent: Option<u32>) {
        let Some(parent) = parent else {
            return;
        };
        if let Some(list) = self.children.get_mut(&parent) {
            list.retain(|&c| c != entity);
            if list.is_empty() {
                self.children.remove(&parent);
            }
        }
    }

    /// Turns every entity touched since the last flush into a mover row when its pose changed,
    /// and every prop it re-poses into a prop row when what the prop shows changed.
    pub(crate) fn flush(&mut self) {
        let all = std::mem::take(&mut self.all_dirty);
        self.flush_props(all);
        let pending = self.pending.get_mut();
        if all {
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

    /// The prop rows waiting since the last take, by entity then serial.
    pub(crate) fn take_props(&self) -> Vec<PropRow> {
        self.pending_props.take().into_values().collect()
    }

    // Looks again at each prop that changed and each prop riding on a changed entity, found
    // breadth-first through the children index, or at every prop when `all` is set. Only a
    // change from what the life last sent becomes a row.
    fn flush_props(&mut self, all: bool) {
        let mut look: Vec<u32> = if all {
            self.lives.keys().copied().collect()
        } else if !self.dirty.iter().any(|e| self.children.contains_key(e)) {
            // Nothing rides on a changed entity, so only the dirty props themselves can change.
            self.dirty
                .iter()
                .copied()
                .filter(|e| self.lives.contains_key(e))
                .collect()
        } else {
            #[cfg(test)]
            {
                self.walks += 1;
            }
            let mut visited: HashSet<u32> = self.dirty.iter().copied().collect();
            let mut level: Vec<u32> = visited.iter().copied().collect();
            let mut look: Vec<u32> = level
                .iter()
                .copied()
                .filter(|e| self.lives.contains_key(e))
                .collect();
            for _ in 0..MAX_PARENT_DEPTH {
                let next: Vec<u32> = level
                    .iter()
                    .filter_map(|p| self.children.get(p))
                    .flatten()
                    .copied()
                    .filter(|&c| visited.insert(c))
                    .collect();
                look.extend(next.iter().copied().filter(|e| self.lives.contains_key(e)));
                if next.is_empty() {
                    break;
                }
                level = next;
            }
            look
        };
        // An entity updated twice since the last flush is dirty twice but looked at once.
        look.sort_unstable();
        look.dedup();
        for entity in look {
            #[cfg(test)]
            {
                self.evaluated += 1;
            }
            // None keeps the last state: the prop is not drawable yet, or left the map.
            let Some(seen) = self.prop_seen(entity) else {
                continue;
            };
            let Some(life) = self.lives.get_mut(&entity) else {
                continue;
            };
            if life.last.as_ref() == Some(&seen) {
                continue;
            }
            let state = match &seen {
                Seen::Shown {
                    model,
                    origin,
                    angles,
                    skin,
                } => PropState::Shown {
                    model: model.to_string(),
                    origin: *origin,
                    angles: *angles,
                    skin: *skin,
                },
                Seen::Hidden => PropState::Hidden,
            };
            life.last = Some(seen);
            life.sent = true;
            let key = (entity, life.serial);
            self.pending_props.get_mut().insert(
                key,
                PropRow {
                    entity,
                    serial: life.serial,
                    state,
                },
            );
        }
    }

    /// None unless `entity`'s life is a prop class naming a studio model slot with a pose on the
    /// map; Hidden for `EF_NODRAW`, a non-zero attachment anywhere up the chain, or a chain that
    /// is broken (a parent nothing sent or without an origin), longer than `MAX_PARENT_DEPTH` or
    /// a cycle.
    pub(crate) fn prop_seen(&self, entity: u32) -> Option<Seen> {
        let state = self.entities.get(&entity).filter(|s| s.prop)?;
        let slot = usize::try_from(state.model?).ok()?;
        let Some(Slot::Studio(model)) = self.precache.get(slot)? else {
            return None;
        };
        let own = (state.origin?, state.angles);
        // Only the prop's own EF_NODRAW hides it: Source sends a nodraw entity only when
        // something rides on it, so a nodraw parent still carries a shown child.
        if state.effects & EF_NODRAW != 0 || state.attachment != 0 {
            return Some(Seen::Hidden);
        }
        // Collect the parents' local poses from the prop up.
        let mut chain: [Pose; MAX_PARENT_DEPTH] = [([0.; 3], [0.; 3]); MAX_PARENT_DEPTH];
        let mut links = 0;
        let mut next = state.parent;
        while let Some(index) = next {
            let Some(parent) = self.entities.get(&index) else {
                return Some(Seen::Hidden);
            };
            // A link riding an attachment is placed in that attachment's frame, which is not sent.
            let (Some(origin), true, 0) =
                (parent.origin, links < MAX_PARENT_DEPTH, parent.attachment)
            else {
                return Some(Seen::Hidden);
            };
            chain[links] = (origin, parent.angles);
            links += 1;
            next = parent.parent;
        }
        // Fold from the root down, so each link is placed in its parent's world frame.
        let (origin, angles) = chain[..links]
            .iter()
            .rev()
            .copied()
            .reduce(compose)
            .map_or(own, |world| compose(world, own));
        let sane = origin
            .iter()
            .chain(&angles)
            .all(|c| c.is_finite() && c.abs() <= MAX_COORD);
        sane.then(|| Seen::Shown {
            model: Arc::clone(model),
            origin,
            angles,
            skin: u8::try_from(state.skin.clamp(0, 255)).unwrap_or(u8::MAX),
        })
    }
}

// The row an entity draws as: an unparented `*N` model with a pose on the map.
fn row_of(state: &Entity, precache: &[Option<Slot>]) -> Option<MoverRow> {
    let slot = usize::try_from(state.model?).ok()?;
    let Some(Slot::Brush(model)) = *precache.get(slot)? else {
        return None;
    };
    let origin = state.origin?;
    let sane = origin
        .iter()
        .chain(&state.angles)
        .all(|c| c.is_finite() && c.abs() <= MAX_COORD);
    (sane && state.parent.is_none()).then_some(MoverRow {
        model,
        origin,
        angles: state.angles,
    })
}

#[cfg(test)]
mod tests {
    use super::super::props::EF_NODRAW;
    use super::*;
    use MoverProp::{Angles, Attachment, Effects, Model, Origin, Parent, Skin};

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
        m.update(40, Some(Life::default()), &door(2, 0.));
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
        m.update(40, Some(Life::default()), &door(2, 0.));
        assert_eq!(seen(&mut m).len(), 1);
        m.update(40, None, &[Origin([100., 200., 0.])]);
        assert!(seen(&mut m).is_empty(), "same pose");
        m.update(40, None, &[Origin([100., 200., 8.])]);
        assert_eq!(seen(&mut m)[0].origin, [100., 200., 8.]);
        m.update(40, None, &[Angles([0., 95., 0.])]);
        let rows = seen(&mut m);
        assert_eq!(
            (rows[0].origin, rows[0].angles),
            ([100., 200., 8.], [0., 95., 0.])
        );
    }

    #[test]
    fn rows_wait_until_taken_and_keep_the_latest_per_entity() {
        let mut m = movers();
        m.update(40, Some(Life::default()), &door(2, 0.));
        m.flush();
        m.update(40, None, &[Origin([100., 200., 4.])]);
        m.flush();
        m.update(41, Some(Life::default()), &door(3, 0.));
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
        m.update(40, Some(Life::default()), &door(1, 0.));
        m.update(41, Some(Life::default()), &door(4, 0.));
        m.update(42, Some(Life::default()), &door(99, 0.));
        m.update(43, Some(Life::default()), &door(-1, 0.));
        m.update(44, Some(Life::default()), &[Origin([1., 2., 3.])]);
        assert!(seen(&mut m).is_empty());
    }

    #[test]
    fn a_parented_entity_is_skipped() {
        let mut m = movers();
        let mut props = door(2, 0.);
        props[3] = Parent(5 | (1 << 11));
        m.update(40, Some(Life::default()), &props);
        assert!(seen(&mut m).is_empty());
        m.update(40, None, &[Parent(NULL_HANDLE)]);
        assert_eq!(seen(&mut m).len(), 1, "unparented again");
    }

    #[test]
    fn a_pose_off_the_map_or_not_finite_is_refused() {
        let mut m = movers();
        m.update(40, Some(Life::default()), &door(2, 70_000.));
        m.update(41, Some(Life::default()), &door(2, f32::NAN));
        let mut bad_angle = door(3, 0.);
        bad_angle[2] = Angles([0., f32::INFINITY, 0.]);
        m.update(42, Some(Life::default()), &bad_angle);
        assert!(seen(&mut m).is_empty());
    }

    #[test]
    fn out_of_range_slots_and_entities_are_ignored() {
        let mut m = movers();
        m.precache(MAX_PRECACHE, Some("*5"));
        m.update(40, Some(Life::default()), &door(MAX_PRECACHE as i64, 0.));
        m.update(MAX_ENTITIES, Some(Life::default()), &door(2, 0.));
        assert!(seen(&mut m).is_empty());
    }

    #[test]
    fn a_late_precache_entry_resolves_entities_already_seen() {
        let mut m = Movers::default();
        m.update(40, Some(Life::default()), &door(2, 0.));
        assert!(seen(&mut m).is_empty());
        m.precache(2, Some("*3"));
        assert_eq!(seen(&mut m)[0].model, 3);
    }

    #[test]
    fn a_new_life_resends_its_pose_and_a_removed_entity_is_forgotten() {
        let mut m = movers();
        m.update(40, Some(Life::default()), &door(2, 0.));
        seen(&mut m);
        m.remove(40);
        m.update(40, Some(Life::default()), &door(2, 0.));
        assert_eq!(seen(&mut m).len(), 1, "recreated at rest");
        m.remove(40);
        m.update(40, None, &[Origin([0., 0., 1.])]);
        assert!(seen(&mut m).is_empty(), "a delta without a model");
    }

    const LOCKER: &str = "models/props_gameplay/resupply_locker.mdl";

    fn prop_movers() -> Movers {
        let mut m = Movers::default();
        m.precache(2, Some("*3"));
        m.precache(5, Some(LOCKER));
        m.precache(6, Some("Models\\Props\\Door.MDL"));
        m.precache(7, Some("sprites/glow01.vmt"));
        m
    }

    fn life(serial: u32) -> Option<Life> {
        Some(Life { serial, prop: true })
    }

    fn locker(model: i64, x: f32) -> Vec<MoverProp> {
        vec![
            Model(model),
            Origin([x, 0., 0.]),
            Angles([0., 90., 0.]),
            Parent(NULL_HANDLE),
            Skin(1),
            Effects(0),
            Attachment(0),
        ]
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    fn shown(m: &Movers, entity: u32) -> (String, [f32; 3], [f32; 3], u8) {
        match m.prop_seen(entity) {
            Some(Seen::Shown {
                model,
                origin,
                angles,
                skin,
            }) => (model.to_string(), origin, angles, skin),
            other => panic!("{entity}: {other:?}"),
        }
    }

    #[test]
    fn an_enters_own_props_win_over_its_baseline() {
        use tf_demo_parser::demo::sendprop::SendPropValue;
        let prop = |identifier, value| SendProp {
            index: 0,
            identifier,
            value,
        };
        let baseline = [
            prop(SKIN, SendPropValue::Integer(1)),
            prop(EFFECTS, SendPropValue::Integer(0x10)),
        ];
        let own = [prop(SKIN, SendPropValue::Integer(2))];
        let props = enter_props(&baseline, &own);
        let mut m = prop_movers();
        let mut locker = locker(5, 0.);
        locker.retain(|p| !matches!(p, Skin(_) | Effects(_)));
        locker.extend(props);
        m.update(70, life(1), &locker);
        assert_eq!(
            shown(&m, 70).3,
            2,
            "the entity's own skin, not the baseline's"
        );
    }

    #[test]
    fn the_new_props_decode_from_their_tables() {
        use tf_demo_parser::demo::sendprop::SendPropValue;
        let prop = |identifier, value| SendProp {
            index: 0,
            identifier,
            value,
        };
        assert_eq!(
            mover_prop(&prop(SKIN, SendPropValue::Integer(2))),
            Some(Skin(2))
        );
        assert_eq!(
            mover_prop(&prop(EFFECTS, SendPropValue::Integer(0x20))),
            Some(Effects(0x20))
        );
        assert_eq!(
            mover_prop(&prop(ATTACHMENT, SendPropValue::Integer(1))),
            Some(Attachment(1))
        );
    }

    #[test]
    fn a_prop_entity_with_a_studio_model_shows_its_pose_and_clamped_skin() {
        let mut m = prop_movers();
        m.update(70, life(9), &locker(5, 10.));
        m.update(71, life(4), &locker(6, 20.));
        assert_eq!(
            shown(&m, 70),
            (LOCKER.to_owned(), [10., 0., 0.], [0., 90., 0.], 1)
        );
        assert_eq!(shown(&m, 71).0, "models/props/door.mdl");
        m.update(70, None, &[Skin(300)]);
        assert_eq!(shown(&m, 70).3, 255);
        m.update(70, None, &[Skin(-4)]);
        assert_eq!(shown(&m, 70).3, 0);
        m.flush();
        assert!(m.take_rows().is_empty(), "a studio model is no mover");
    }

    #[test]
    fn only_prop_classes_with_studio_models_are_props() {
        let mut m = prop_movers();
        m.update(
            70,
            Some(Life {
                serial: 1,
                prop: false,
            }),
            &locker(5, 0.),
        );
        m.update(71, life(1), &locker(2, 0.));
        m.update(72, life(1), &locker(7, 0.));
        m.update(73, life(1), &locker(99, 0.));
        for e in 70..=74 {
            assert_eq!(m.prop_seen(e), None, "{e}");
        }
        m.flush();
        assert_eq!(m.take_rows().len(), 1, "the *3 entity is still a mover");
    }

    #[test]
    fn nodraw_hides_the_prop_until_it_clears() {
        let mut m = prop_movers();
        m.update(70, life(1), &locker(5, 0.));
        m.update(70, None, &[Effects(EF_NODRAW | 0x10)]);
        assert_eq!(m.prop_seen(70), Some(Seen::Hidden));
        m.update(70, None, &[Effects(0x10)]);
        assert_eq!(shown(&m, 70).1, [0.; 3]);
    }

    #[test]
    fn a_parents_nodraw_leaves_its_child_shown() {
        let mut m = prop_movers();
        m.update(
            50,
            Some(Life::default()),
            &[Origin([100., 0., 0.]), Effects(EF_NODRAW)],
        );
        let mut props = locker(5, 10.);
        props[2] = Angles([0.; 3]);
        props[3] = Parent(50);
        m.update(70, life(1), &props);
        assert!(
            near(shown(&m, 70).1, [110., 0., 0.]),
            "{:?}",
            m.prop_seen(70)
        );
    }

    #[test]
    fn a_prop_on_a_parent_attachment_is_hidden() {
        let mut m = prop_movers();
        m.update(50, Some(Life::default()), &[Origin([0.; 3])]);
        let mut props = locker(5, 0.);
        props[3] = Parent(50);
        props[6] = Attachment(2);
        m.update(70, life(1), &props);
        assert_eq!(m.prop_seen(70), Some(Seen::Hidden));
    }

    #[test]
    fn a_link_riding_an_attachment_hides_the_props_above_it() {
        let mut m = prop_movers();
        m.update(50, Some(Life::default()), &[Origin([0.; 3])]);
        m.update(
            60,
            Some(Life::default()),
            &[Origin([5., 0., 0.]), Parent(50), Attachment(1)],
        );
        let mut props = locker(5, 0.);
        props[3] = Parent(60);
        m.update(70, life(1), &props);
        assert_eq!(m.prop_seen(70), Some(Seen::Hidden));
    }

    #[test]
    fn a_hidden_prop_stays_hidden_off_the_map_and_a_self_parent_is_hidden() {
        let mut m = prop_movers();
        let mut props = locker(5, 1e9);
        props[5] = Effects(EF_NODRAW);
        m.update(70, life(1), &props);
        assert_eq!(m.prop_seen(70), Some(Seen::Hidden));
        let mut props = locker(5, 0.);
        props[3] = Parent(71);
        m.update(71, life(1), &props);
        assert_eq!(m.prop_seen(71), Some(Seen::Hidden));
    }

    #[test]
    fn a_parented_prop_composes_onto_its_parent_and_follows_it() {
        let mut m = prop_movers();
        m.update(
            50,
            Some(Life::default()),
            &[Origin([100., 0., 0.]), Angles([0., 90., 0.])],
        );
        let mut props = locker(5, 10.);
        props[2] = Angles([0.; 3]);
        props[3] = Parent(50 | (3 << 11));
        m.update(70, life(1), &props);
        let (_, origin, angles, _) = shown(&m, 70);
        assert!(near(origin, [100., 10., 0.]), "{origin:?}");
        assert!(near(angles, [0., 90., 0.]), "{angles:?}");
        m.update(50, None, &[Origin([200., 0., 0.])]);
        assert!(near(shown(&m, 70).1, [200., 10., 0.]));
    }

    #[test]
    fn a_chain_past_eight_parents_a_cycle_or_an_unknown_parent_hides_the_prop() {
        let mut m = prop_movers();
        // 101..=109 each one unit along x from the next; 109 has no parent.
        for e in 101..=109u32 {
            let parent = if e == 109 {
                NULL_HANDLE
            } else {
                i64::from(e + 1)
            };
            m.update(
                e,
                Some(Life::default()),
                &[Origin([1., 0., 0.]), Parent(parent)],
            );
        }
        let on = |parent: i64| {
            let mut props = locker(5, 0.);
            props[2] = Angles([0.; 3]);
            props[3] = Parent(parent);
            props
        };
        m.update(70, life(1), &on(101)); // nine links
        m.update(71, life(1), &on(102)); // eight links
        m.update(80, Some(Life::default()), &[Origin([0.; 3]), Parent(81)]);
        m.update(81, Some(Life::default()), &[Origin([0.; 3]), Parent(80)]);
        m.update(72, life(1), &on(80));
        m.update(73, life(1), &on(600));
        m.update(74, life(1), &on(82));
        m.update(82, Some(Life::default()), &[Angles([0.; 3])]);
        assert_eq!(m.prop_seen(70), Some(Seen::Hidden));
        assert!(near(shown(&m, 71).1, [8., 0., 0.]), "{:?}", m.prop_seen(71));
        assert_eq!(m.prop_seen(72), Some(Seen::Hidden), "a cycle");
        assert_eq!(m.prop_seen(73), Some(Seen::Hidden), "a parent nothing sent");
        assert_eq!(
            m.prop_seen(74),
            Some(Seen::Hidden),
            "a parent without an origin"
        );
    }

    #[test]
    fn a_prop_off_the_map_or_before_its_model_is_no_prop() {
        let mut m = Movers::default();
        m.update(70, life(1), &locker(5, 70_000.));
        m.update(71, life(1), &locker(5, 0.));
        assert_eq!(m.prop_seen(71), None, "slot 5 is not precached yet");
        m.precache(5, Some(LOCKER));
        assert_eq!(m.prop_seen(70), None, "off the map");
        assert_eq!(shown(&m, 71).0, LOCKER);
        m.update(50, Some(Life::default()), &[Origin([65_000., 0., 0.])]);
        let mut far = locker(5, 1_000.);
        far[3] = Parent(50);
        m.update(72, life(1), &far);
        assert_eq!(m.prop_seen(72), None, "composed past the map");
    }

    use super::super::props::{PropRow, PropState};

    fn row(
        entity: u32,
        serial: u32,
        model: &str,
        origin: [f32; 3],
        angles: [f32; 3],
        skin: u8,
    ) -> PropRow {
        PropRow {
            entity,
            serial,
            state: PropState::Shown {
                model: model.into(),
                origin,
                angles,
                skin,
            },
        }
    }

    fn state(entity: u32, serial: u32, state: PropState) -> PropRow {
        PropRow {
            entity,
            serial,
            state,
        }
    }

    fn props_seen(m: &mut Movers) -> Vec<PropRow> {
        m.flush();
        m.take_props()
    }

    #[test]
    fn a_prop_life_sends_its_pose_once_and_again_when_it_changes() {
        let mut m = prop_movers();
        m.update(70, life(9), &locker(5, 10.));
        m.update(71, life(4), &locker(6, 20.));
        assert_eq!(
            props_seen(&mut m),
            [
                row(70, 9, LOCKER, [10., 0., 0.], [0., 90., 0.], 1),
                row(
                    71,
                    4,
                    "models/props/door.mdl",
                    [20., 0., 0.],
                    [0., 90., 0.],
                    1
                ),
            ]
        );
        m.update(70, None, &[Origin([10., 0., 0.])]);
        assert!(props_seen(&mut m).is_empty(), "same pose");
        m.update(70, None, &[Origin([12., 0., 0.])]);
        assert_eq!(
            props_seen(&mut m),
            [row(70, 9, LOCKER, [12., 0., 0.], [0., 90., 0.], 1)]
        );
    }

    #[test]
    fn nodraw_sends_hidden_then_shown() {
        let mut m = prop_movers();
        m.update(70, life(1), &locker(5, 0.));
        props_seen(&mut m);
        m.update(70, None, &[Effects(EF_NODRAW)]);
        assert_eq!(props_seen(&mut m), [state(70, 1, PropState::Hidden)]);
        m.update(70, None, &[Effects(0)]);
        assert_eq!(
            props_seen(&mut m),
            [row(70, 1, LOCKER, [0.; 3], [0., 90., 0.], 1)]
        );
    }

    #[test]
    fn a_deleted_prop_is_gone_once_and_a_leave_keeps_it() {
        let mut m = prop_movers();
        m.update(70, life(1), &locker(5, 0.));
        props_seen(&mut m);
        m.update(70, None, &[]);
        assert!(props_seen(&mut m).is_empty(), "a leave sends nothing");
        m.remove(70);
        m.remove(70);
        assert_eq!(props_seen(&mut m), [state(70, 1, PropState::Gone)]);
        m.update(71, life(1), &[Model(5)]);
        m.remove(71);
        assert!(props_seen(&mut m).is_empty(), "never shown, never gone");
    }

    #[test]
    fn a_new_serial_ends_the_old_life_and_the_same_serial_continues_it() {
        let mut m = prop_movers();
        m.update(70, life(1), &locker(5, 0.));
        props_seen(&mut m);
        m.update(70, life(1), &locker(5, 4.));
        assert_eq!(
            props_seen(&mut m),
            [row(70, 1, LOCKER, [4., 0., 0.], [0., 90., 0.], 1)]
        );
        m.update(70, life(2), &locker(5, 8.));
        assert_eq!(
            props_seen(&mut m),
            [
                state(70, 1, PropState::Gone),
                row(70, 2, LOCKER, [8., 0., 0.], [0., 90., 0.], 1)
            ]
        );
    }

    #[test]
    fn a_child_moves_with_its_parent_and_hides_when_the_parent_is_deleted() {
        let mut m = prop_movers();
        m.update(50, Some(Life::default()), &[Origin([100., 0., 0.])]);
        let mut props = locker(5, 10.);
        props[3] = Parent(50);
        m.update(70, life(1), &props);
        props_seen(&mut m);
        m.update(50, None, &[Origin([200., 0., 0.])]);
        assert_eq!(
            props_seen(&mut m),
            [row(70, 1, LOCKER, [210., 0., 0.], [0., 90., 0.], 1)]
        );
        m.remove(50);
        assert_eq!(props_seen(&mut m), [state(70, 1, PropState::Hidden)]);
    }

    #[test]
    fn only_a_changed_prop_and_the_descendants_of_a_changed_entity_are_looked_at_again() {
        let mut m = prop_movers();
        m.update(50, Some(Life::default()), &[Origin([0.; 3])]);
        m.update(60, Some(Life::default()), &[Origin([0.; 3]), Parent(50)]);
        let mut grandchild = locker(5, 1.);
        grandchild[3] = Parent(60);
        m.update(70, life(1), &grandchild);
        for e in 71..=79 {
            m.update(e, life(1), &locker(5, e as f32));
        }
        assert_eq!(props_seen(&mut m).len(), 10);
        m.evaluated = 0;
        m.update(50, None, &[Origin([5., 0., 0.])]);
        assert_eq!(props_seen(&mut m).len(), 1);
        assert_eq!(m.evaluated, 1, "only the grandchild");
        m.evaluated = 0;
        m.update(75, None, &[Origin([0., 1., 0.])]);
        assert_eq!(props_seen(&mut m).len(), 1);
        assert_eq!(m.evaluated, 1, "only the prop itself");
    }

    #[test]
    fn a_reparented_prop_no_longer_follows_its_old_parent() {
        let mut m = prop_movers();
        m.update(50, Some(Life::default()), &[Origin([100., 0., 0.])]);
        m.update(60, Some(Life::default()), &[Origin([0., 100., 0.])]);
        let mut props = locker(5, 10.);
        props[3] = Parent(50);
        m.update(70, life(1), &props);
        props_seen(&mut m);
        m.update(70, None, &[Parent(60)]);
        let moved = props_seen(&mut m);
        m.evaluated = 0;
        m.update(50, None, &[Origin([300., 0., 0.])]);
        assert!(props_seen(&mut m).is_empty());
        assert_eq!(m.evaluated, 0, "the old parent has no children left");
        assert_eq!(
            moved,
            [row(70, 1, LOCKER, [10., 100., 0.], [0., 90., 0.], 1)]
        );
        assert!(near(shown(&m, 70).1, [10., 100., 0.]));
    }

    #[test]
    fn with_no_parents_a_prop_updated_twice_is_looked_at_once() {
        let mut m = prop_movers();
        m.update(70, life(1), &locker(5, 0.));
        m.update(71, life(1), &locker(5, 1.));
        props_seen(&mut m);
        m.evaluated = 0;
        m.update(70, None, &[Origin([2., 0., 0.])]);
        m.update(70, None, &[Origin([3., 0., 0.])]);
        assert_eq!(
            props_seen(&mut m),
            [row(70, 1, LOCKER, [3., 0., 0.], [0., 90., 0.], 1)]
        );
        assert_eq!(m.evaluated, 1);
    }

    #[test]
    fn a_non_prop_class_entering_ends_the_prop_life() {
        let mut m = prop_movers();
        m.update(70, life(3), &locker(5, 0.));
        props_seen(&mut m);
        let brush = Some(Life {
            serial: 3,
            prop: false,
        });
        m.update(70, brush, &door(2, 0.));
        assert_eq!(props_seen(&mut m), [state(70, 3, PropState::Gone)]);
    }

    #[test]
    fn a_parent_cycle_in_the_descendant_walk_ends_and_hides_the_prop() {
        let mut m = prop_movers();
        m.update(80, Some(Life::default()), &[Origin([0.; 3]), Parent(81)]);
        m.update(81, Some(Life::default()), &[Origin([0.; 3]), Parent(80)]);
        let mut props = locker(5, 0.);
        props[3] = Parent(80);
        m.update(70, life(1), &props);
        assert_eq!(props_seen(&mut m), [state(70, 1, PropState::Hidden)]);
        m.evaluated = 0;
        m.update(80, None, &[Origin([1., 0., 0.])]);
        assert!(props_seen(&mut m).is_empty(), "still hidden");
        assert_eq!(m.evaluated, 1);
    }

    #[test]
    fn a_flush_walks_descendants_only_when_a_changed_entity_has_children() {
        let mut m = prop_movers();
        m.update(50, Some(Life::default()), &[Origin([0.; 3])]);
        let mut child = locker(5, 1.);
        child[3] = Parent(50);
        m.update(70, life(1), &child);
        m.update(71, life(1), &locker(5, 2.));
        props_seen(&mut m);
        m.walks = 0;
        m.evaluated = 0;
        m.update(71, None, &[Origin([3., 0., 0.])]);
        m.update(90, None, &[Skin(1), Effects(EF_NODRAW), Attachment(2)]);
        assert_eq!(
            props_seen(&mut m),
            [row(71, 1, LOCKER, [3., 0., 0.], [0., 90., 0.], 1)]
        );
        assert_eq!(
            (m.walks, m.evaluated),
            (0, 1),
            "no changed entity has children"
        );
        m.update(50, None, &[Origin([1., 0., 0.])]);
        assert_eq!(props_seen(&mut m).len(), 1);
        assert_eq!(m.walks, 1, "the parent's child is looked at");
    }

    #[test]
    fn a_late_model_sends_every_prop_that_names_it() {
        let mut m = Movers::default();
        m.update(70, life(1), &locker(5, 70_000.));
        m.update(71, life(1), &locker(5, 0.));
        assert!(props_seen(&mut m).is_empty(), "slot 5 is not precached yet");
        m.precache(5, Some(LOCKER));
        assert_eq!(
            props_seen(&mut m),
            [row(71, 1, LOCKER, [0.; 3], [0., 90., 0.], 1)]
        );
    }
}
