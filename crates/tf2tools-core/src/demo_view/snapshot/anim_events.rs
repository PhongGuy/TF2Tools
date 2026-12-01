//! Player anim events from temp entities, decoded under the game's temp-entity delta rule.

use tf_demo_parser::demo::sendprop::SendPropIdentifier;

use crate::demo_view::tracks::ActionKind;

/// The server class that carries player anim events.
#[expect(
    dead_code,
    reason = "the parse collects actions from the next commit on"
)]
pub(crate) const ANIM_EVENT_CLASS: &str = "CTEPlayerAnimEvent";
/// The player handle an anim event is for.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the parse collects actions from the next commit on"
    )
)]
pub(crate) const PLAYER: SendPropIdentifier =
    SendPropIdentifier::new("DT_TEPlayerAnimEvent", "m_hPlayer");
/// The anim event id.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the parse collects actions from the next commit on"
    )
)]
pub(crate) const EVENT: SendPropIdentifier =
    SendPropIdentifier::new("DT_TEPlayerAnimEvent", "m_iEvent");

/// One temp entity as sent: its server class id and the integer props it carried.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the parse collects actions from the next commit on"
    )
)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SentEvent {
    pub class: u16,
    pub props: Vec<(SendPropIdentifier, i64)>,
}

/// One weapon action as the parse saw it: its tick, the player entity and the kind.
#[expect(
    dead_code,
    reason = "the parse collects actions from the next commit on"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActionRow {
    pub tick: u32,
    pub entity: u32,
    pub kind: ActionKind,
}

/// `prop` for each event of `class` in order, under the delta rule: the event's own value,
/// else the value the previous event of `class` in `events` ended with, else 0.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the parse collects actions from the next commit on"
    )
)]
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
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the parse collects actions from the next commit on"
    )
)]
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
}
