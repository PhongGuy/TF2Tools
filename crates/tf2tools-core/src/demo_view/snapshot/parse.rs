//! Feeds a demo's packets through tf-demo-parser, turning each tick into picker rows.

use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::ops::ControlFlow;
use std::path::Path;

use tf_demo_parser::demo::data::{DemoTick, UserInfo};
use tf_demo_parser::demo::gameevent_gen::GameEvent;
use tf_demo_parser::demo::header::Header;
use tf_demo_parser::demo::message::Message;
use tf_demo_parser::demo::message::gameevent::GameEventMessage;
use tf_demo_parser::demo::message::packetentities::{PacketEntity, UpdateType};
use tf_demo_parser::demo::packet::datatable::{ClassId, ParseSendTable, ServerClass};
use tf_demo_parser::demo::packet::message::MessagePacketMeta;
use tf_demo_parser::demo::packet::stringtable::StringTableEntry;
use tf_demo_parser::demo::parser::MessageHandler;
use tf_demo_parser::demo::parser::gamestateanalyser::{
    Class, GameStateAnalyser, PlayerState, Team as ParserTeam,
};
use tf_demo_parser::demo::parser::handler::BorrowMessageHandler;
use tf_demo_parser::demo::sendprop::{SendProp, SendPropIdentifier};
use tf_demo_parser::demo::vector::Vector;
use tf_demo_parser::{Demo, DemoParser, MessageType, ParserState};

use super::anim_events::{ANIM_EVENT_CLASS, ActionRow, SentEvent, anim_actions, sent_events};
use super::kills::{Death, KillRow, PartyRow, kill_row};
use super::movers::{Life, Movers, mover_props};
use super::pick::{SENTINEL_TICK, SnapshotPicker, Step, TickFrame, TickRow, into_snapshot};
use super::props::is_prop_class;
use super::shots::{ShotProp, Shots, is_projectile};
use super::weapons::{NULL_HANDLE, WeaponEntities, is_item_class};
use super::{DemoSnapshot, MAX_SNAPSHOT_BYTES};
use crate::demo_view::tracks::{MAX_ACTIONS, MAX_KILLS};
use crate::error::DemoSnapshotError;
use crate::hud_maker::Team;
use crate::panic_mark::catching;
use crate::weapons::TfClass;

const FLAGS: SendPropIdentifier = SendPropIdentifier::new("DT_BasePlayer", "m_fFlags");
const VIEW_Z: SendPropIdentifier =
    SendPropIdentifier::new("DT_LocalPlayerExclusive", "m_vecViewOffset[2]");
const ACTIVE_WEAPON: SendPropIdentifier =
    SendPropIdentifier::new("DT_BaseCombatCharacter", "m_hActiveWeapon");
const JUMPING: SendPropIdentifier = SendPropIdentifier::new("DT_TFPlayerShared", "m_bJumping");
const PLAYER_COND: SendPropIdentifier =
    SendPropIdentifier::new("DT_TFPlayerShared", "m_nPlayerCond");
const ITEM_DEFINITION: SendPropIdentifier =
    SendPropIdentifier::new("DT_ScriptCreatedItem", "m_iItemDefinitionIndex");
const ROUND_STATE: SendPropIdentifier =
    SendPropIdentifier::new("DT_TeamplayRoundBasedRules", "m_iRoundState");
/// The `m_fFlags` bit Source sets while a player is crouched.
const FL_DUCKING: i64 = 2;
/// The `m_fFlags` bit Source sets while a player stands on the ground.
const FL_ONGROUND: i64 = 1;
/// The `m_nPlayerCond` bit for a taunt.
const TF_COND_TAUNTING: u32 = 7;
/// The `m_nPlayerCond` bit for a scoped-in Sniper (TF_COND_ZOOMED).
const TF_COND_ZOOMED: u32 = 1;
// Every projectile class sends its origin from one of these three tables.
const ORIGINS: [SendPropIdentifier; 3] = [
    SendPropIdentifier::new("DT_TFBaseRocket", "m_vecOrigin"),
    SendPropIdentifier::new("DT_TFWeaponBaseGrenadeProj", "m_vecOrigin"),
    SendPropIdentifier::new("DT_BaseEntity", "m_vecOrigin"),
];
const TEAM_NUM: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_iTeamNum");
const PIPE_TYPE: SendPropIdentifier =
    SendPropIdentifier::new("DT_TFProjectile_Pipebomb", "m_iType");

// What the game-state analyser does not keep, per player entity.
#[derive(Debug, Clone, Copy)]
struct Extra {
    flags: i64,
    view_z: Option<f32>,
    connected: bool,
    alive: bool,
    userinfo: bool,
    deleted: bool,
    jumping: bool,
    cond: i64,
    active_weapon: i64,
}

impl Default for Extra {
    fn default() -> Self {
        Self {
            flags: 0,
            view_z: None,
            connected: false,
            alive: false,
            userinfo: false,
            deleted: false,
            jumping: false,
            cond: 0,
            active_weapon: NULL_HANDLE,
        }
    }
}

impl Extra {
    /// Takes one integer player prop; any prop but the four it follows is ignored.
    fn set(&mut self, prop: SendPropIdentifier, value: i64) {
        if prop == FLAGS {
            self.flags = value;
        } else if prop == JUMPING {
            self.jumping = value != 0;
        } else if prop == PLAYER_COND {
            self.cond = value;
        } else if prop == ACTIVE_WEAPON {
            self.active_weapon = value;
        }
    }

    fn on_ground(&self) -> bool {
        self.flags & FL_ONGROUND != 0
    }

    fn taunting(&self) -> bool {
        self.cond & (1 << TF_COND_TAUNTING) != 0
    }

    fn zoomed(&self) -> bool {
        self.cond & (1 << TF_COND_ZOOMED) != 0
    }
}

// Forwards everything but game events to the game-state analyser and also tracks the round
// state, the player resource's arrays, flags, the view offset, deletions and every kill.
#[derive(Default)]
struct Tracker {
    game: GameStateAnalyser,
    extra: HashMap<u32, Extra>,
    round_state: i64,
    names: BTreeMap<u32, String>,
    names_version: u64,
    shots: Shots,
    users: HashMap<u16, u32>,
    kills: Vec<KillRow>,
    weapons: WeaponEntities,
    // Whether each class id is an item, filled the first time the class is seen.
    item_classes: Vec<Option<bool>>,
    actions: Vec<ActionRow>,
    actions_capped: bool,
    movers: Movers,
}

impl MessageHandler for Tracker {
    type Output = Tracker;

    fn does_handle(message_type: MessageType) -> bool {
        GameStateAnalyser::does_handle(message_type)
    }

    // The analyser would keep every game event on unbounded lists, so deaths are read here.
    fn handle_message(&mut self, message: &Message, tick: DemoTick, state: &ParserState) {
        if let Message::GameEvent(GameEventMessage { event, .. }) = message {
            if let GameEvent::PlayerDeath(death) = event {
                let death = Death {
                    user_id: death.user_id,
                    victim_entity: death.victim_ent_index,
                    attacker: death.attacker,
                    assister: death.assister,
                    weapon: death.weapon.to_string(),
                    crit_type: death.crit_type,
                    death_flags: death.death_flags,
                };
                self.death(u32::from(tick), &death);
            }
            return;
        }
        // Temp entities reach here only through `WithTempEntities`; the analyser never wants them.
        if let Message::TempEntities(msg) = message {
            let events = sent_events(msg, state, &[ANIM_EVENT_CLASS]);
            self.anim_events(u32::from(tick), &events);
            return;
        }
        self.game.handle_message(message, tick, state);
        let Message::PacketEntities(packet) = message else {
            return;
        };
        for entity in &packet.entities {
            let Some(class) = state.server_classes.get(usize::from(entity.server_class)) else {
                continue;
            };
            let props = if is_projectile(class.name.as_str()) {
                shot_props(entity.props(state))
            } else {
                Vec::new()
            };
            self.shot_seen(
                u32::from(entity.entity_index),
                class.name.as_str(),
                entity.update_type,
                props,
            );
            // Item props are decoded only until the entity names its defindex, so a weapon's
            // later deltas and every other class cost a map lookup here.
            let index = u32::from(entity.entity_index);
            if entity.update_type == UpdateType::Delete {
                self.movers.remove(index);
            } else {
                let life = (entity.update_type == UpdateType::Enter).then(|| Life {
                    serial: entity.serial_number,
                    prop: is_prop_class(class.name.as_str()),
                });
                self.movers.update(index, life, &mover_props(entity, state));
            }
            if self.is_item(entity.server_class, state) {
                let wanted =
                    entity.update_type == UpdateType::Enter || self.weapons.wants_props(index);
                let defindex = if wanted {
                    item_definition(entity, state)
                } else {
                    None
                };
                self.weapon_seen(index, entity.update_type, entity.serial_number, defindex);
            } else if entity.update_type == UpdateType::Enter {
                self.weapons.remove(index);
            }
            match class.name.as_str() {
                "CTFPlayer" => {
                    let extra = self
                        .extra
                        .entry(u32::from(entity.entity_index))
                        .or_default();
                    match entity.update_type {
                        UpdateType::Delete => extra.deleted = true,
                        UpdateType::Enter => extra.deleted = false,
                        UpdateType::Delta | UpdateType::Leave => {}
                    }
                    for prop in entity.props(state) {
                        if prop.identifier == VIEW_Z {
                            extra.view_z = f32::try_from(&prop.value).ok();
                        } else {
                            extra.set(
                                prop.identifier,
                                i64::try_from(&prop.value).unwrap_or_default(),
                            );
                        }
                    }
                }
                // The resource arrays are tables named after the field, props "000".."033"
                // indexed by player entity.
                "CTFPlayerResource" => {
                    for prop in entity.props(state) {
                        let Some((table, index)) = prop.identifier.names() else {
                            continue;
                        };
                        let Ok(index) = index.as_str().parse::<u32>() else {
                            continue;
                        };
                        let set = i64::try_from(&prop.value).unwrap_or_default() != 0;
                        match table.as_str() {
                            "m_bConnected" => self.extra.entry(index).or_default().connected = set,
                            "m_bAlive" => self.extra.entry(index).or_default().alive = set,
                            _ => {}
                        }
                    }
                }
                "CTFGameRulesProxy" => {
                    for prop in entity.props(state) {
                        if prop.identifier == ROUND_STATE {
                            self.round_state = i64::try_from(&prop.value).unwrap_or_default();
                        }
                    }
                }
                _ => {}
            }
        }
        for id in &packet.removed_entities {
            self.movers.remove(u32::from(*id));
            self.removed(u32::from(*id));
            if let Some(extra) = self.extra.get_mut(&u32::from(*id)) {
                extra.deleted = true;
            }
        }
        self.movers.flush();
    }

    // A cleared userinfo entry is a disconnect; the analyser keeps the old info, so track it.
    fn handle_string_entry(
        &mut self,
        table: &str,
        index: usize,
        entry: &StringTableEntry,
        state: &ParserState,
    ) {
        self.game.handle_string_entry(table, index, entry, state);
        if table == "modelprecache" {
            self.movers.precache(index, entry.text.as_deref());
        }
        if table == "userinfo" {
            let parsed = UserInfo::parse_from_string_table(
                u16::try_from(index).unwrap_or(u16::MAX),
                entry.text.as_ref().map(|s| s.as_ref()),
                entry.extra_data.as_ref().map(|d| d.data.clone()),
            );
            let entity = u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1);
            self.extra.entry(entity).or_default().userinfo = matches!(parsed, Ok(Some(_)));
            if let Ok(Some(info)) = parsed {
                let user_id = u16::from(info.player_info.user_id);
                self.user_seen(index, user_id, &info.player_info.name);
            }
        }
    }

    fn handle_data_tables(
        &mut self,
        tables: &[ParseSendTable],
        classes: &[ServerClass],
        state: &ParserState,
    ) {
        self.game.handle_data_tables(tables, classes, state);
    }

    fn handle_packet_meta(
        &mut self,
        tick: DemoTick,
        meta: &MessagePacketMeta,
        state: &ParserState,
    ) {
        self.game.handle_packet_meta(tick, meta, state);
    }

    fn into_output(self, _state: &ParserState) -> Tracker {
        self
    }
}

impl BorrowMessageHandler for Tracker {
    fn borrow_output(&self, _state: &ParserState) -> &Tracker {
        self
    }
}

/// Whether a parse decodes temp entities (weapon actions) or skips them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TempEntities {
    Read,
    Skip,
}

/// What the snapshot read uses: it never needs actions, so a temp-entity error cannot touch it.
pub(crate) const SNAPSHOT_TEMP: TempEntities = TempEntities::Skip;

/// The Tracker with temp entities switched on: the same output, one more message type parsed.
// Every method is forwarded by hand: the trait defaults do nothing, so a missed one fails silently.
#[derive(Default)]
struct WithTempEntities(Tracker);

impl MessageHandler for WithTempEntities {
    type Output = Tracker;

    fn does_handle(message_type: MessageType) -> bool {
        Tracker::does_handle(message_type) || matches!(message_type, MessageType::TempEntities)
    }

    fn handle_header(&mut self, header: &Header) {
        self.0.handle_header(header);
    }

    fn handle_message(&mut self, message: &Message, tick: DemoTick, state: &ParserState) {
        self.0.handle_message(message, tick, state);
    }

    fn handle_string_entry(
        &mut self,
        table: &str,
        index: usize,
        entry: &StringTableEntry,
        state: &ParserState,
    ) {
        self.0.handle_string_entry(table, index, entry, state);
    }

    fn handle_data_tables(
        &mut self,
        tables: &[ParseSendTable],
        classes: &[ServerClass],
        state: &ParserState,
    ) {
        self.0.handle_data_tables(tables, classes, state);
    }

    fn handle_packet_meta(
        &mut self,
        tick: DemoTick,
        meta: &MessagePacketMeta,
        state: &ParserState,
    ) {
        self.0.handle_packet_meta(tick, meta, state);
    }

    fn into_output(self, _state: &ParserState) -> Tracker {
        self.0
    }
}

impl BorrowMessageHandler for WithTempEntities {
    fn borrow_output(&self, _state: &ParserState) -> &Tracker {
        &self.0
    }
}

// The props of one projectile update that `Shots` reads; critical comes from whichever table
// the class sends `m_bCritical` in.
fn shot_props(props: impl Iterator<Item = SendProp>) -> Vec<ShotProp> {
    props
        .filter_map(|prop| {
            if ORIGINS.contains(&prop.identifier) {
                let v = Vector::try_from(&prop.value).ok()?;
                Some(ShotProp::Origin([v.x, v.y, v.z]))
            } else if prop.identifier == TEAM_NUM {
                Some(ShotProp::Team(
                    i64::try_from(&prop.value).unwrap_or_default(),
                ))
            } else if prop.identifier == PIPE_TYPE {
                Some(ShotProp::PipeType(
                    i64::try_from(&prop.value).unwrap_or_default(),
                ))
            } else if prop
                .identifier
                .prop_name()
                .is_some_and(|name| name.as_str() == "m_bCritical")
            {
                Some(ShotProp::Critical(
                    bool::try_from(&prop.value).unwrap_or_default(),
                ))
            } else {
                None
            }
        })
        .collect()
}

fn team(team: ParserTeam) -> Option<Team> {
    match team {
        ParserTeam::Red => Some(Team::Red),
        ParserTeam::Blue => Some(Team::Blue),
        ParserTeam::Other | ParserTeam::Spectator => None,
    }
}

fn class(class: Class) -> Option<TfClass> {
    Some(match class {
        Class::Scout => TfClass::Scout,
        Class::Soldier => TfClass::Soldier,
        Class::Pyro => TfClass::Pyro,
        Class::Demoman => TfClass::Demoman,
        Class::Heavy => TfClass::Heavy,
        Class::Engineer => TfClass::Engineer,
        Class::Medic => TfClass::Medic,
        Class::Sniper => TfClass::Sniper,
        Class::Spy => TfClass::Spy,
        Class::Other => return None,
    })
}

impl Tracker {
    /// One entity update of server class `class`: Leave or Delete on a projectile, or any
    /// non-projectile class, ends the shot on that slot; any other projectile update feeds `Shots`.
    fn shot_seen(&mut self, entity: u32, class: &str, update: UpdateType, props: Vec<ShotProp>) {
        if !is_projectile(class) {
            if !self.shots.is_empty() {
                self.shots.end(entity);
            }
            return;
        }
        match update {
            UpdateType::Leave | UpdateType::Delete => self.shots.end(entity),
            UpdateType::Enter | UpdateType::Delta => {
                self.shots
                    .update(entity, class, update == UpdateType::Enter, props);
            }
        }
    }

    /// A parsed userinfo entry at string-table `index` (entity `index + 1`): maps the user id
    /// and keeps a non-empty name, so a player who left is still named.
    fn user_seen(&mut self, index: usize, user_id: u16, name: &str) {
        let entity = u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1);
        self.users.insert(user_id, entity);
        if !name.is_empty() {
            self.names.insert(entity, name.to_owned());
            self.names_version += 1;
        }
    }

    /// One PlayerDeath at `tick`; pushes its row while `kills.len() <= MAX_KILLS`, so one past
    /// the cap is enough for the builder to see the overflow without the list growing further.
    fn death(&mut self, tick: u32, death: &Death) {
        if self.kills.len() > MAX_KILLS {
            return;
        }
        let row = kill_row(tick, death, &self.users, |entity| self.party(entity));
        if let Some(row) = row {
            self.kills.push(row);
        }
    }

    // A kill party as known at this moment: its name, and team and class from its player entity.
    fn party(&self, entity: u32) -> PartyRow {
        let player = self
            .game
            .state
            .players
            .iter()
            .find(|p| u32::from(p.entity) == entity);
        PartyRow {
            entity,
            name: self.names.get(&entity).cloned(),
            team: player.and_then(|p| team(p.team)),
            class: player.and_then(|p| class(p.class)),
        }
    }

    /// Pushes `row` while fewer than MAX_ACTIONS are held; the first row past it logs one warning.
    fn action(&mut self, row: ActionRow) {
        if self.actions.len() < MAX_ACTIONS {
            self.actions.push(row);
        } else if !self.actions_capped {
            self.actions_capped = true;
            tracing::warn!("demo has over {MAX_ACTIONS} weapon actions; later ones are dropped");
        }
    }

    /// The action rows of one message's anim events (all of one class), at `tick`.
    fn anim_events(&mut self, tick: u32, events: &[SentEvent]) {
        let Some(first) = events.first() else {
            return;
        };
        for (entity, kind) in anim_actions(events, first.class) {
            self.action(ActionRow { tick, entity, kind });
        }
    }

    /// An id from `removed_entities`.
    fn removed(&mut self, entity: u32) {
        self.shots.end(entity);
        self.weapons.remove(entity);
    }

    // Whether a class sends a defindex, decided once per class from its flattened props; a
    // class without a send table is no item.
    fn is_item(&mut self, class: ClassId, state: &ParserState) -> bool {
        let at = usize::from(class);
        if let Some(Some(known)) = self.item_classes.get(at) {
            return *known;
        }
        let item = state.send_tables.get(at).is_some_and(|table| {
            let names: Vec<_> = table
                .flattened_props
                .iter()
                .filter_map(|p| p.identifier.prop_name())
                .collect();
            is_item_class(names.iter().map(|n| n.as_str()))
        });
        if self.item_classes.len() <= at {
            self.item_classes.resize(at + 1, None);
        }
        self.item_classes[at] = Some(item);
        item
    }

    /// One update of an item entity: Enter starts a new life, Delete forgets it, and any
    /// update that carries the defindex names it.
    fn weapon_seen(&mut self, entity: u32, update: UpdateType, serial: u32, defindex: Option<i64>) {
        match update {
            UpdateType::Enter => self.weapons.enter(entity, serial),
            UpdateType::Delete => {
                self.weapons.remove(entity);
                return;
            }
            UpdateType::Delta | UpdateType::Leave => {}
        }
        if let Some(defindex) = defindex {
            self.weapons.set_defindex(entity, defindex);
        }
    }

    // Every player the analyser has seen, as picker rows.
    fn frame(&self, tick: u32) -> TickFrame {
        let rows = self
            .game
            .state
            .players
            .iter()
            .map(|player| {
                let entity = u32::from(player.entity);
                let extra = self.extra.get(&entity).copied().unwrap_or_default();
                TickRow {
                    entity,
                    team: team(player.team),
                    class: class(player.class),
                    feet: [player.position.x, player.position.y, player.position.z],
                    yaw: player.view_angle,
                    pitch: player.pitch_angle,
                    view_offset_z: extra.view_z,
                    ducked: extra.flags & FL_DUCKING != 0,
                    has_userinfo: extra.userinfo,
                    deleted: extra.deleted,
                    connected: extra.connected,
                    life_alive: player.state == PlayerState::Alive,
                    resource_alive: extra.alive,
                    in_pvs: player.in_pvs,
                    on_ground: extra.on_ground(),
                    jumping: extra.jumping,
                    taunting: extra.taunting(),
                    zoomed: extra.zoomed(),
                    weapon: self.weapons.resolve(extra.active_weapon),
                }
            })
            .collect();
        TickFrame {
            tick,
            round_state: self.round_state,
            rows,
            projectiles: self.shots.rows(),
            kills: Vec::new(),
            actions: Vec::new(),
            movers: Vec::new(),
            props: Vec::new(),
        }
    }
}

/// The rows past `*seen`, moving `*seen` to the end.
fn rows_since<T: Clone>(all: &[T], seen: &mut usize) -> Vec<T> {
    let new = all.get(*seen..).unwrap_or_default().to_vec();
    *seen = all.len();
    new
}

/// What a parse knows about tick length: the header's totals and the server's interval.
pub(crate) struct Clocking {
    pub header_ticks: u32,
    pub header_duration: f32,
    pub server_interval: f32,
    /// The last non-empty name each player entity was given.
    pub names: BTreeMap<u32, String>,
}

// The entity's defindex as `props` would yield it first: its own props, then on Enter its
// baseline, read in place rather than cloned.
fn item_definition(entity: &PacketEntity, state: &ParserState) -> Option<i64> {
    let first = |props: &[SendProp]| {
        props
            .iter()
            .find(|p| p.identifier == ITEM_DEFINITION)
            .map(|p| i64::try_from(&p.value).ok())
    };
    match first(&entity.props) {
        Some(defindex) => defindex,
        None if entity.update_type == UpdateType::Enter => {
            first(&entity.get_baseline_props(state)).flatten()
        }
        None => None,
    }
}

// Steps packets, handing each real tick's frame to `on_frame` until it breaks or the input
// ends; a cut-off demo simply ends. Signon ticks are skipped. `temp` picks whether weapon
// actions are decoded.
pub(crate) fn drive(
    bytes: &[u8],
    temp: TempEntities,
    on_frame: impl FnMut(TickFrame, &Clocking) -> ControlFlow<()>,
) -> Result<Clocking, String> {
    match temp {
        TempEntities::Read => drive_with::<WithTempEntities>(bytes, on_frame),
        TempEntities::Skip => drive_with::<Tracker>(bytes, on_frame),
    }
}

fn drive_with<H: BorrowMessageHandler<Output = Tracker> + Default>(
    bytes: &[u8],
    mut on_frame: impl FnMut(TickFrame, &Clocking) -> ControlFlow<()>,
) -> Result<Clocking, String> {
    let demo = Demo::new(bytes);
    let parser = DemoParser::new_with_analyser(demo.get_stream(), H::default());
    let (header, mut ticker) = parser.ticker().map_err(|e| e.to_string())?;
    let mut clocking = Clocking {
        header_ticks: header.ticks,
        header_duration: header.duration,
        server_interval: 0.,
        names: BTreeMap::new(),
    };
    // Names are copied only when the parser saw a new one, so frames never carry strings.
    let mut names_version = 0;
    // Signon ticks are skipped before this, so their kills and actions ride on the next real frame.
    let mut kills_seen = 0;
    let mut actions_seen = 0;
    loop {
        match ticker.next() {
            Ok(Some(tick)) => {
                let at = u32::from(tick.tick);
                if at >= SENTINEL_TICK {
                    continue;
                }
                clocking.server_interval = tick.state.game.state.interval_per_tick;
                if tick.state.names_version != names_version {
                    names_version = tick.state.names_version;
                    clocking.names.clone_from(&tick.state.names);
                }
                let mut frame = tick.state.frame(at);
                frame.kills = rows_since(&tick.state.kills, &mut kills_seen);
                frame.actions = rows_since(&tick.state.actions, &mut actions_seen);
                frame.movers = tick.state.movers.take_rows();
                frame.props = tick.state.movers.take_props();
                if on_frame(frame, &clocking).is_break() {
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(clocking)
}

fn until_done(step: Step) -> ControlFlow<()> {
    match step {
        Step::Continue => ControlFlow::Continue(()),
        Step::Done => ControlFlow::Break(()),
    }
}

// Feeds frames to the picker until it settles; a cut-off demo ends with Ok(None).
fn pick(bytes: &[u8]) -> Result<Option<(u32, Vec<TickRow>)>, String> {
    let mut picker = SnapshotPicker::new();
    drive(bytes, SNAPSHOT_TEMP, |frame, _| {
        until_done(picker.push(frame))
    })?;
    Ok(picker.finish())
}

/// Reads at most MAX_SNAPSHOT_BYTES of `dem` and returns its players at the picked tick.
pub fn read_demo_snapshot(dem: &Path) -> Result<DemoSnapshot, DemoSnapshotError> {
    let bytes = read_prefix(dem, MAX_SNAPSHOT_BYTES)
        .map_err(|e| DemoSnapshotError::Unreadable(e.to_string()))?;
    snapshot_from_bytes(&bytes, || {})
}

// The first `cap` bytes of the file, or all of it when shorter.
pub(crate) fn read_prefix(dem: &Path, cap: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(dem)?
        .take(cap)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

// Runs `before_parse` then the parse under the panic guard, so a parser panic on a hostile
// demo becomes an error; `before_parse` lets a test force that panic.
fn snapshot_from_bytes(
    bytes: &[u8],
    before_parse: impl FnOnce(),
) -> Result<DemoSnapshot, DemoSnapshotError> {
    let picked = catching(|| {
        before_parse();
        pick(bytes)
    })
    .map_err(|_| DemoSnapshotError::Unreadable("the demo parser panicked".into()))?;
    match picked {
        Err(text) => Err(DemoSnapshotError::Unreadable(text)),
        Ok(None) => Err(DemoSnapshotError::NoPlayers),
        Ok(Some((tick, rows))) => Ok(into_snapshot(tick, rows)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parser_panic_is_unreadable_and_leaves_the_thread_unmarked() {
        let got = snapshot_from_bytes(b"HL2DEMO\0", || panic!("forced"));
        match got {
            Err(DemoSnapshotError::Unreadable(text)) => {
                assert_eq!(text, "the demo parser panicked")
            }
            other => panic!("{other:?}"),
        }
        assert!(!crate::panic_mark::is_marked());
    }

    #[test]
    fn only_the_prefix_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.dem");
        std::fs::write(&path, vec![7u8; 4096]).unwrap();
        assert_eq!(read_prefix(&path, 1000).unwrap().len(), 1000);
        assert_eq!(read_prefix(&path, 10_000).unwrap().len(), 4096);
    }

    use super::super::shots::ShotProp;
    use tf_demo_parser::demo::message::packetentities::UpdateType;

    #[test]
    fn leave_delete_removal_and_a_new_class_end_a_shot() {
        let mut t = Tracker::default();
        let o = ShotProp::Origin([1., 2., 3.]);
        for entity in 1..=5 {
            t.shot_seen(entity, "CTFProjectile_Rocket", UpdateType::Enter, vec![o]);
        }
        assert_eq!(t.frame(10).projectiles.len(), 5);
        t.shot_seen(1, "CTFProjectile_Rocket", UpdateType::Leave, vec![]);
        t.shot_seen(2, "CTFProjectile_Rocket", UpdateType::Delete, vec![]);
        t.removed(3);
        t.shot_seen(4, "CTFPlayer", UpdateType::Delta, vec![]);
        t.shot_seen(5, "CTFProjectile_Rocket", UpdateType::Delta, vec![]);
        let left = t.frame(11).projectiles;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].origin, Some([1., 2., 3.]));
    }
    use super::super::kills::Death;
    use crate::demo_view::tracks::MAX_KILLS;

    fn death(user_id: u16, attacker: u16) -> Death {
        Death {
            user_id,
            victim_entity: 0,
            attacker,
            assister: 0,
            weapon: "knife".into(),
            crit_type: 0,
            death_flags: 0,
        }
    }

    #[test]
    fn deaths_become_kill_rows_with_the_names_of_the_moment() {
        let mut t = Tracker::default();
        t.user_seen(0, 10, "Alice");
        t.user_seen(1, 11, "Bob");
        t.death(500, &death(10, 11));
        t.user_seen(0, 10, "Renamed");
        t.death(600, &death(99, 11));
        assert_eq!(t.kills.len(), 1, "an unknown victim is dropped");
        let k = &t.kills[0];
        assert_eq!(
            (k.tick, k.victim.entity, k.victim.name.as_deref()),
            (500, 1, Some("Alice"))
        );
        assert_eq!(
            k.killer.as_ref().map(|p| (p.entity, p.name.as_deref())),
            Some((2, Some("Bob")))
        );
        assert_eq!(
            (k.victim.team, k.victim.class),
            (None, None),
            "no player entity was seen"
        );
    }

    #[test]
    fn an_empty_name_keeps_the_old_one_and_the_new_user_id_still_maps() {
        let mut t = Tracker::default();
        t.user_seen(4, 20, "Old");
        t.user_seen(4, 21, "");
        t.death(1, &death(21, 0));
        assert_eq!(t.kills[0].victim.entity, 5);
        assert_eq!(t.kills[0].victim.name.as_deref(), Some("Old"));
    }

    #[test]
    fn the_kill_list_stops_one_past_the_cap() {
        let mut t = Tracker::default();
        t.user_seen(0, 10, "Alice");
        for tick in 0..(MAX_KILLS as u32 + 5) {
            t.death(tick, &death(10, 0));
        }
        assert_eq!(t.kills.len(), MAX_KILLS + 1);
    }

    #[test]
    fn each_frame_gets_only_the_kills_since_the_last() {
        let mut t = Tracker::default();
        t.user_seen(0, 10, "Alice");
        let mut seen = 0;
        t.death(1, &death(10, 0));
        t.death(1, &death(10, 0));
        assert_eq!(rows_since(&t.kills, &mut seen).len(), 2);
        assert!(rows_since(&t.kills, &mut seen).is_empty());
        t.death(2, &death(10, 0));
        let next = rows_since(&t.kills, &mut seen);
        assert_eq!((next.len(), next[0].tick), (1, 2));
    }

    use super::super::weapons::handle;

    #[test]
    fn player_props_carry_ground_jump_taunt_and_the_active_weapon() {
        let mut e = Extra::default();
        e.set(FLAGS, FL_ONGROUND | FL_DUCKING);
        e.set(JUMPING, 1);
        e.set(PLAYER_COND, 1 << TF_COND_TAUNTING);
        e.set(ACTIVE_WEAPON, handle(77, 3));
        assert!(e.on_ground() && e.jumping && e.taunting());
        assert_eq!(e.active_weapon, handle(77, 3));
        e.set(FLAGS, FL_DUCKING);
        e.set(JUMPING, 0);
        e.set(PLAYER_COND, 1 << 3);
        assert!(!e.on_ground() && !e.jumping && !e.taunting());
    }

    #[test]
    fn the_zoomed_condition_is_bit_1_of_the_player_cond() {
        let mut e = Extra::default();
        e.set(PLAYER_COND, 1 << TF_COND_ZOOMED);
        assert!(e.zoomed() && !e.taunting());
        e.set(PLAYER_COND, (1 << TF_COND_TAUNTING) | 1);
        assert!(!e.zoomed() && e.taunting());
        assert_eq!(TF_COND_ZOOMED, 1);
    }

    #[test]
    fn the_defindex_prop_is_the_one_items_are_recognised_by() {
        let name = ITEM_DEFINITION.prop_name().map(|n| n.as_str().to_owned());
        assert_eq!(name.as_deref(), Some("m_iItemDefinitionIndex"));
    }

    #[test]
    fn a_weapon_entity_names_its_item_once_its_defindex_arrives() {
        let mut t = Tracker::default();
        t.weapon_seen(60, UpdateType::Enter, 5, None);
        assert_eq!(t.weapons.resolve(handle(60, 5)), None);
        t.weapon_seen(60, UpdateType::Delta, 0, Some(207));
        assert_eq!(
            t.weapons.resolve(handle(60, 5)),
            Some(207),
            "a late defindex"
        );
        t.weapon_seen(60, UpdateType::Leave, 0, None);
        assert_eq!(
            t.weapons.resolve(handle(60, 5)),
            Some(207),
            "out of view is not gone"
        );
        t.weapon_seen(60, UpdateType::Delete, 0, None);
        assert_eq!(t.weapons.resolve(handle(60, 5)), None);
        t.weapon_seen(61, UpdateType::Enter, 2, Some(18));
        t.removed(61);
        assert_eq!(t.weapons.resolve(handle(61, 2)), None);
    }

    use super::super::anim_events::{ActionRow, EVENT, PLAYER, SentEvent};
    use crate::demo_view::tracks::{ActionKind, MAX_ACTIONS};

    #[test]
    fn only_the_wrapper_parses_temp_entities_and_the_snapshot_skips_them() {
        assert!(!<Tracker as MessageHandler>::does_handle(
            MessageType::TempEntities
        ));
        assert!(<WithTempEntities as MessageHandler>::does_handle(
            MessageType::TempEntities
        ));
        for t in [
            MessageType::PacketEntities,
            MessageType::GameEvent,
            MessageType::ServerInfo,
        ] {
            assert!(<Tracker as MessageHandler>::does_handle(t));
            assert!(<WithTempEntities as MessageHandler>::does_handle(t));
        }
        assert_eq!(SNAPSHOT_TEMP, TempEntities::Skip);
    }

    #[test]
    fn anim_events_become_action_rows_at_their_tick() {
        let mut t = Tracker::default();
        let ev = |props: &[(SendPropIdentifier, i64)]| SentEvent {
            class: 3,
            props: props.to_vec(),
        };
        t.anim_events(
            40,
            &[ev(&[(PLAYER, 7)]), ev(&[(EVENT, 6)]), ev(&[(EVENT, 3)])],
        );
        assert_eq!(
            t.actions,
            [
                ActionRow {
                    tick: 40,
                    entity: 7,
                    kind: ActionKind::Fire
                },
                ActionRow {
                    tick: 40,
                    entity: 7,
                    kind: ActionKind::Reload
                },
            ]
        );
    }

    #[test]
    fn actions_stop_at_the_cap_and_log_once() {
        let mut t = Tracker::default();
        for i in 0..MAX_ACTIONS + 5 {
            t.action(ActionRow {
                tick: i as u32,
                entity: 1,
                kind: ActionKind::Fire,
            });
        }
        assert_eq!(t.actions.len(), MAX_ACTIONS);
        assert!(t.actions_capped);
        assert_eq!(MAX_ACTIONS, 2_000_000);
    }

    type Frames = Vec<(u32, i64, Vec<TickRow>, Vec<KillRow>)>;

    // Every frame's rows, round state and kills, plus the final names, for one drive.
    fn drive_all(bytes: &[u8], temp: TempEntities) -> (Frames, BTreeMap<u32, String>, usize) {
        let mut frames = Vec::new();
        let mut actions = 0;
        let clocking = drive(bytes, temp, |f, _| {
            actions += f.actions.len();
            frames.push((f.tick, f.round_state, f.rows, f.kills));
            ControlFlow::Continue(())
        })
        .expect("parse");
        (frames, clocking.names, actions)
    }

    #[test]
    #[ignore = "needs TF2TOOLS_DEMO set to a .dem"]
    fn reading_temp_entities_changes_nothing_but_the_actions() {
        let path = std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO");
        let bytes = read_prefix(std::path::Path::new(&path), 32 * 1024 * 1024).expect("demo");
        let (read_frames, read_names, read_actions) = drive_all(&bytes, TempEntities::Read);
        let (skip_frames, skip_names, skip_actions) = drive_all(&bytes, TempEntities::Skip);
        assert!(
            read_actions > 0 && skip_actions == 0,
            "{read_actions} {skip_actions}"
        );
        assert!(!read_names.is_empty());
        assert_eq!(read_names, skip_names);
        assert_eq!(
            read_frames, skip_frames,
            "rows, round state and kills match frame for frame"
        );
    }

    #[test]
    fn a_precache_update_without_text_keeps_the_slot_and_its_doors_moving() {
        use super::super::movers::MoverProp::{Model, Origin, Parent};
        let state = ParserState::new(24, Tracker::does_handle, false);
        let entry = |text: Option<&'static str>| StringTableEntry {
            text: text.map(Into::into),
            extra_data: None,
        };
        let mut t = Tracker::default();
        t.handle_string_entry("modelprecache", 2, &entry(Some("*3")), &state);
        let door = |z| [Model(2), Origin([1., 2., z]), Parent(NULL_HANDLE)];
        t.movers.update(40, Some(Life::default()), &door(0.));
        t.movers.flush();
        assert_eq!(t.movers.take_rows().len(), 1);
        // A userdata-only change sends the entry with no text.
        t.handle_string_entry("modelprecache", 2, &entry(None), &state);
        t.movers.update(40, None, &[Origin([1., 2., 8.])]);
        t.movers.flush();
        let rows = t.movers.take_rows();
        assert_eq!(rows.len(), 1, "the door still moves");
        assert_eq!((rows[0].model, rows[0].origin[2]), (3, 8.));
    }
}
