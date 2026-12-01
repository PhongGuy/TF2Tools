//! Player anim events from temp entities, decoded under the game's temp-entity delta rule.

use tf_demo_parser::ParserState;
use tf_demo_parser::demo::message::TempEntitiesMessage;
use tf_demo_parser::demo::sendprop::SendPropIdentifier;

use crate::demo_view::tracks::ActionKind;

/// The server class that carries player anim events.
pub(crate) const ANIM_EVENT_CLASS: &str = "CTEPlayerAnimEvent";
/// The player handle an anim event is for.
pub(crate) const PLAYER: SendPropIdentifier =
    SendPropIdentifier::new("DT_TEPlayerAnimEvent", "m_hPlayer");
/// The anim event id.
pub(crate) const EVENT: SendPropIdentifier =
    SendPropIdentifier::new("DT_TEPlayerAnimEvent", "m_iEvent");

/// One temp entity as sent: its server class id and the integer props it carried.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SentEvent {
    pub class: u16,
    pub props: Vec<(SendPropIdentifier, i64)>,
}

/// One weapon action as the parse saw it: its tick, the player entity and the kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActionRow {
    pub tick: u32,
    pub entity: u32,
    pub kind: ActionKind,
}

/// The events of `msg` whose server class name is in `names`, each with its integer props
/// (props of any other value type are left out); events of unknown class ids are skipped.
pub(crate) fn sent_events(
    msg: &TempEntitiesMessage,
    state: &ParserState,
    names: &[&str],
) -> Vec<SentEvent> {
    msg.events
        .iter()
        .filter_map(|event| {
            let class = state.server_classes.get(usize::from(event.class_id))?;
            if !names.contains(&class.name.as_str()) {
                return None;
            }
            let props = event
                .props
                .iter()
                .filter_map(|prop| Some((prop.identifier, i64::try_from(&prop.value).ok()?)))
                .collect();
            Some(SentEvent {
                class: u16::from(event.class_id),
                props,
            })
        })
        .collect()
}

/// `prop` for each event of `class` in order, under the delta rule: the event's own value,
/// else the value the previous event of `class` in `events` ended with, else 0.
pub(crate) fn delta_values(events: &[SentEvent], class: u16, prop: SendPropIdentifier) -> Vec<i64> {
    // The game delta-encodes each temp entity against the previous one of its class in the
    // same message, so an omitted prop carries the last value forward from a zero start.
    let mut value = 0;
    events
        .iter()
        .filter(|event| event.class == class)
        .map(|event| {
            if let Some(&(_, own)) = event.props.iter().find(|(id, _)| *id == prop) {
                value = own;
            }
            value
        })
        .collect()
}

/// `(entity, kind)` for each event of `class` whose event id is an action, in order; the
/// entity is `m_hPlayer & 0x7FF`.
pub(crate) fn anim_actions(events: &[SentEvent], class: u16) -> Vec<(u32, ActionKind)> {
    let players = delta_values(events, class, PLAYER);
    let ids = delta_values(events, class, EVENT);
    players
        .into_iter()
        .zip(ids)
        .filter_map(|(player, id)| Some(((player & 0x7FF) as u32, ActionKind::from_event(id)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::tracks::ActionKind;

    const ANIM: u16 = 7;
    const OTHER: u16 = 9;
    const BULLET_PLAYER: SendPropIdentifier =
        SendPropIdentifier::new("DT_TEFireBullets", "m_iPlayer");

    fn sent(class: u16, props: &[(SendPropIdentifier, i64)]) -> SentEvent {
        SentEvent {
            class,
            props: props.to_vec(),
        }
    }

    #[test]
    fn an_omitted_event_first_in_a_message_is_zero() {
        let events = [sent(ANIM, &[(PLAYER, 5)])];
        assert_eq!(delta_values(&events, ANIM, EVENT), [0]);
        assert_eq!(anim_actions(&events, ANIM), [(5, ActionKind::Fire)]);
        // The handle's low 11 bits name the entity; the serial above them is ignored.
        let serial = [sent(ANIM, &[(PLAYER, (37 << 11) | 12), (EVENT, 1)])];
        assert_eq!(anim_actions(&serial, ANIM), [(12, ActionKind::AltFire)]);
    }

    #[test]
    fn an_omitted_prop_takes_the_previous_event_of_the_same_class() {
        let events = [
            sent(ANIM, &[(PLAYER, 5), (EVENT, 3)]),
            sent(OTHER, &[(EVENT, 24)]),
            sent(ANIM, &[(PLAYER, 6)]),
            sent(ANIM, &[(EVENT, 23)]),
        ];
        assert_eq!(delta_values(&events, ANIM, EVENT), [3, 3, 23]);
        assert_eq!(delta_values(&events, ANIM, PLAYER), [5, 6, 6]);
        use ActionKind::*;
        assert_eq!(
            anim_actions(&events, ANIM),
            [(5, Reload), (6, Reload), (6, FireStart)]
        );
    }

    #[test]
    fn each_message_starts_from_zeros() {
        let first = [sent(ANIM, &[(PLAYER, 5), (EVENT, 3)])];
        let second = [sent(ANIM, &[(PLAYER, 5)])];
        assert_eq!(anim_actions(&first, ANIM), [(5, ActionKind::Reload)]);
        assert_eq!(anim_actions(&second, ANIM), [(5, ActionKind::Fire)]);
    }

    #[test]
    fn another_class_is_its_own_chain() {
        let events = [
            sent(OTHER, &[(BULLET_PLAYER, 4)]),
            sent(ANIM, &[(PLAYER, 8), (EVENT, 0), (BULLET_PLAYER, 77)]),
            sent(OTHER, &[]),
        ];
        assert_eq!(delta_values(&events, OTHER, BULLET_PLAYER), [4, 4]);
        assert_eq!(delta_values(&events, ANIM, BULLET_PLAYER), [77]);
        assert!(delta_values(&events, 1, PLAYER).is_empty());
    }

    #[test]
    fn only_the_seven_action_events_are_kept() {
        use ActionKind::*;
        let ids = [0, 1, 2, 3, 4, 5, 6, 17, 23, 24, 40, -1, 1 << 40];
        let events: Vec<_> = ids
            .iter()
            .map(|&e| sent(ANIM, &[(PLAYER, 3), (EVENT, e)]))
            .collect();
        let kinds: Vec<_> = anim_actions(&events, ANIM)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        assert_eq!(
            kinds,
            [
                Fire, AltFire, Reload, ReloadLoop, ReloadEnd, FireStart, FireEnd
            ]
        );
    }

    use tf_demo_parser::ParserState;
    use tf_demo_parser::demo::message::{EventInfo, TempEntitiesMessage};
    use tf_demo_parser::demo::packet::datatable::{ClassId, ServerClass};
    use tf_demo_parser::demo::sendprop::{SendProp, SendPropValue};

    #[test]
    fn only_the_named_classes_are_read_with_their_integer_props() {
        let mut state = ParserState::new(24, |_| true, false);
        state.server_classes = ["CTEPlayerAnimEvent", "CTEFireBullets", "CTEEffectDispatch"]
            .iter()
            .enumerate()
            .map(|(i, name)| ServerClass {
                id: ClassId::from(i as u16),
                name: (*name).into(),
                data_table: String::from("DT_X").into(),
            })
            .collect();
        let prop = |identifier, value| SendProp {
            index: 0,
            identifier,
            value,
        };
        let event = |class: u16, props| EventInfo {
            class_id: ClassId::from(class),
            fire_delay: 0.,
            reliable: false,
            props,
        };
        let msg = TempEntitiesMessage {
            events: vec![
                event(2, vec![prop(PLAYER, SendPropValue::Integer(1))]),
                event(
                    0,
                    vec![
                        prop(PLAYER, SendPropValue::Integer(5)),
                        prop(EVENT, SendPropValue::Float(1.5)),
                    ],
                ),
                event(9, vec![prop(PLAYER, SendPropValue::Integer(6))]),
                event(1, vec![]),
            ],
        };
        let got = sent_events(&msg, &state, &["CTEPlayerAnimEvent", "CTEFireBullets"]);
        assert_eq!(got, vec![sent(0, &[(PLAYER, 5)]), sent(1, &[])]);
    }
}

/// Checks against real demos; run with `--ignored` and TF2TOOLS_DEMO set to a .dem.
#[cfg(test)]
mod real_demo {
    use std::collections::HashSet;

    use tf_demo_parser::demo::data::DemoTick;
    use tf_demo_parser::demo::message::Message;
    use tf_demo_parser::demo::parser::MessageHandler;
    use tf_demo_parser::{Demo, DemoParser, MessageType, ParserState};

    use super::*;
    use crate::demo_view::tracks::ActionKind;

    const BULLETS: &str = "CTEFireBullets";
    const BULLET_PLAYER: SendPropIdentifier =
        SendPropIdentifier::new("DT_TEFireBullets", "m_iPlayer");

    // Every Fire's (tick, entity) and every bullet's (tick, shooter entity) in a demo.
    #[derive(Default)]
    struct Probe {
        fires: HashSet<(u32, u32)>,
        bullets: Vec<(u32, u32)>,
    }

    impl MessageHandler for Probe {
        type Output = Probe;

        // The parser builds the send tables temp entities decode against only for a handler
        // that takes packet entities, so the probe claims them and ignores them.
        fn does_handle(message_type: MessageType) -> bool {
            matches!(
                message_type,
                MessageType::TempEntities | MessageType::PacketEntities
            )
        }

        fn handle_message(&mut self, message: &Message, tick: DemoTick, state: &ParserState) {
            let Message::TempEntities(msg) = message else {
                return;
            };
            let tick = u32::from(tick);
            let events = sent_events(msg, state, &[ANIM_EVENT_CLASS, BULLETS]);
            let class_of = |name: &str| {
                state
                    .server_classes
                    .iter()
                    .find(|c| c.name.as_str() == name)
                    .map(|c| u16::from(c.id))
            };
            if let Some(anim) = class_of(ANIM_EVENT_CLASS) {
                for (entity, kind) in anim_actions(&events, anim) {
                    if kind == ActionKind::Fire {
                        self.fires.insert((tick, entity));
                    }
                }
            }
            if let Some(bullet) = class_of(BULLETS) {
                for player in delta_values(&events, bullet, BULLET_PLAYER) {
                    let shooter = u32::try_from(player + 1).unwrap_or(u32::MAX);
                    self.bullets.push((tick, shooter));
                }
            }
        }

        fn into_output(self, _state: &ParserState) -> Probe {
            self
        }
    }

    #[test]
    #[ignore = "needs TF2TOOLS_DEMO set to a demo with hitscan fire"]
    fn every_bullet_has_a_fire_from_its_shooter_on_the_same_tick() {
        let path = std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO");
        let bytes = std::fs::read(path).expect("demo");
        let parser =
            DemoParser::new_with_analyser(Demo::new(&bytes).get_stream(), Probe::default());
        let (_, probe) = parser.parse().expect("parse");
        let missing = probe
            .bullets
            .iter()
            .filter(|b| !probe.fires.contains(b))
            .count();
        println!(
            "{} bullets, {} fires, {missing} without a fire",
            probe.bullets.len(),
            probe.fires.len()
        );
        assert!(probe.bullets.len() > 500, "a match has hitscan fire");
        assert_eq!(missing, 0);
    }
}
