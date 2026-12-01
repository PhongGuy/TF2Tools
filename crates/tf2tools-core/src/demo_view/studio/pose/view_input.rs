//! What first-person arms need about one player at one tick: the held weapon, its switch age and
//! the latest weapon actions, read from the tracks alone.

use super::AnimSlot;
use crate::hud_maker::Team;
use crate::weapons::TfClass;

/// The most events one view input carries.
pub(crate) const MAX_VIEW_EVENTS: usize = 4;
/// Actions one lookup walks back over.
pub(crate) const MAX_ACTION_WALK: usize = 512;

/// What the viewmodel plays for one weapon event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ViewAction {
    /// A firing loop ended; the weapon settles back to idle.
    Idle,
    /// The primary attack.
    Fire,
    /// The secondary attack.
    AltFire,
    /// A held attack that loops until it ends, such as a minigun spin.
    FireLoop,
    /// A reload, or its first part.
    Reload,
    /// The looping middle of a reload loaded one round at a time.
    ReloadLoop,
}

/// One weapon event and how long before the posed tick it came.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ViewEvent {
    pub(crate) action: ViewAction,
    pub(crate) tick: u32,
    pub(crate) since: f32,
}

impl ViewEvent {
    pub(crate) fn new(action: ViewAction, tick: u32, since: f32) -> ViewEvent {
        ViewEvent {
            action,
            tick,
            since,
        }
    }

    /// What the event plays.
    pub fn action(&self) -> ViewAction {
        self.action
    }

    /// The tick the event happened on.
    pub fn tick(&self) -> u32 {
        self.tick
    }

    /// Seconds from the event to the posed tick.
    pub fn since(&self) -> f32 {
        self.since
    }
}

/// Everything first-person posing needs about one player at one tick.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ViewInput {
    pub(crate) class: TfClass,
    pub(crate) team: Team,
    pub(crate) defindex: Option<u32>,
    pub(crate) slot: Option<AnimSlot>,
    pub(crate) eye: [f32; 3],
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
    pub(crate) time: f64,
    pub(crate) since_switch: Option<f32>,
    pub(crate) events: [ViewEvent; MAX_VIEW_EVENTS],
    pub(crate) len: u8,
    pub(crate) hidden: bool,
}

const NO_EVENT: ViewEvent = ViewEvent {
    action: ViewAction::Idle,
    tick: 0,
    since: 0.,
};

impl ViewInput {
    /// The player's class.
    pub fn class(&self) -> TfClass {
        self.class
    }

    /// The player's team.
    pub fn team(&self) -> Team {
        self.team
    }

    /// The active weapon's defindex, if one is known.
    pub fn weapon(&self) -> Option<u32> {
        self.defindex
    }

    /// The active weapon's animation slot, if the item tables know it for the class.
    pub fn slot(&self) -> Option<AnimSlot> {
        self.slot
    }

    /// The eye position in map units, the same as the followed camera's.
    pub fn eye(&self) -> [f32; 3] {
        self.eye
    }

    /// The yaw in degrees, 0..360.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// The pitch in degrees, positive looking down.
    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    /// Demo time in seconds, which idle loops play on.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// Seconds since the active weapon was drawn, or None once that is past the lookback.
    pub fn since_switch(&self) -> Option<f32> {
        self.since_switch
    }

    /// Whether no viewmodel should be drawn: dead, zoomed or taunting.
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// The newest events after the last switch, newest first.
    pub fn events(&self) -> &[ViewEvent] {
        &self.events[..usize::from(self.len)]
    }

    /// Red, eye at the origin, time 3.0, no defindex, not hidden; the first four `events`.
    #[cfg(test)]
    #[expect(dead_code, reason = "the viewmodel poser's tests are its first caller")]
    pub(crate) fn test(
        class: TfClass,
        slot: Option<AnimSlot>,
        since_switch: Option<f32>,
        events: &[ViewEvent],
    ) -> ViewInput {
        let mut v = ViewInput::idle(class, Team::Red, AnimSlot::Primary, None, false);
        let n = events.len().min(MAX_VIEW_EVENTS);
        v.events[..n].copy_from_slice(&events[..n]);
        (v.slot, v.since_switch, v.time, v.len) = (slot, since_switch, 3.0, n as u8);
        v
    }

    /// Idling with `slot` out, eye at the origin looking along +x, time 0, no switch and no
    /// events; `hidden` as given. For tests and fakes outside the core.
    pub fn idle(
        class: TfClass,
        team: Team,
        slot: AnimSlot,
        weapon: Option<u32>,
        hidden: bool,
    ) -> ViewInput {
        ViewInput {
            class,
            team,
            defindex: weapon,
            slot: Some(slot),
            eye: [0.; 3],
            yaw: 0.,
            pitch: 0.,
            time: 0.,
            since_switch: None,
            events: [NO_EVENT; MAX_VIEW_EVENTS],
            len: 0,
            hidden,
        }
    }
}
