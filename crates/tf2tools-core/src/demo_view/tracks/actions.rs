//! Weapon actions: what each player's weapon did, read from the game's player anim events.

/// The most weapon actions one demo's tracks hold.
#[expect(
    dead_code,
    reason = "the parse collects actions from the next commit on"
)]
pub(crate) const MAX_ACTIONS: usize = 2_000_000;

/// What a player's weapon did, from the game's player anim events.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the parse collects actions from the next commit on"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ActionKind {
    Fire,
    AltFire,
    Reload,
    ReloadLoop,
    ReloadEnd,
    FireStart,
    FireEnd,
}

impl ActionKind {
    /// The kind for anim event id `event`: 0 Fire, 1 AltFire, 3 Reload, 4 ReloadLoop,
    /// 5 ReloadEnd, 23 FireStart, 24 FireEnd; None for any other id.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the parse collects actions from the next commit on"
        )
    )]
    pub(crate) fn from_event(event: i64) -> Option<ActionKind> {
        Some(match event {
            0 => ActionKind::Fire,
            1 => ActionKind::AltFire,
            3 => ActionKind::Reload,
            4 => ActionKind::ReloadLoop,
            5 => ActionKind::ReloadEnd,
            23 => ActionKind::FireStart,
            24 => ActionKind::FireEnd,
            _ => return None,
        })
    }
}
