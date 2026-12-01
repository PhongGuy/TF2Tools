//! The animation input: what posing needs to know about one player at one tick.

use crate::hud_maker::Team;
use crate::weapons::TfClass;

/// The slot TF2 animates a held weapon as; it names the activity's suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AnimSlot {
    /// The primary weapon.
    Primary,
    /// The secondary weapon.
    Secondary,
    /// The melee weapon.
    Melee,
    /// A melee weapon shared by every class.
    MeleeAllclass,
    /// A disguise or sapper tool.
    Pda,
    /// A building tool.
    Building,
    /// The first item slot.
    Item1,
    /// The second item slot.
    Item2,
    /// The third item slot.
    Item3,
    /// The fourth item slot.
    Item4,
    /// The second primary pose.
    Primary2,
    /// The second secondary pose.
    Secondary2,
}

impl AnimSlot {
    /// Every slot, in declaration order.
    pub const ALL: [AnimSlot; 12] = [
        AnimSlot::Primary,
        AnimSlot::Secondary,
        AnimSlot::Melee,
        AnimSlot::MeleeAllclass,
        AnimSlot::Pda,
        AnimSlot::Building,
        AnimSlot::Item1,
        AnimSlot::Item2,
        AnimSlot::Item3,
        AnimSlot::Item4,
        AnimSlot::Primary2,
        AnimSlot::Secondary2,
    ];

    /// The activity suffix: "PRIMARY", "MELEE_ALLCLASS", "ITEM1" and so on.
    pub fn suffix(self) -> &'static str {
        match self {
            AnimSlot::Primary => "PRIMARY",
            AnimSlot::Secondary => "SECONDARY",
            AnimSlot::Melee => "MELEE",
            AnimSlot::MeleeAllclass => "MELEE_ALLCLASS",
            AnimSlot::Pda => "PDA",
            AnimSlot::Building => "BUILDING",
            AnimSlot::Item1 => "ITEM1",
            AnimSlot::Item2 => "ITEM2",
            AnimSlot::Item3 => "ITEM3",
            AnimSlot::Item4 => "ITEM4",
            AnimSlot::Primary2 => "PRIMARY2",
            AnimSlot::Secondary2 => "SECONDARY2",
        }
    }

    /// Reads an items_game slot text, case-blind; "pda2" is Pda and anything else is None.
    pub(crate) fn parse(text: &str) -> Option<AnimSlot> {
        if text.eq_ignore_ascii_case("pda2") {
            return Some(AnimSlot::Pda);
        }
        AnimSlot::ALL
            .into_iter()
            .find(|slot| slot.suffix().eq_ignore_ascii_case(text))
    }
}

/// What a player's legs do, as TF2's anim state picks its main activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MoveState {
    /// Standing still.
    Stand,
    /// Running on the ground.
    Run,
    /// Crouched and still.
    Crouch,
    /// Crouched and moving.
    CrouchWalk,
    /// Moving in the air.
    Airwalk,
    /// The first moment of a jump.
    JumpStart,
    /// Floating through a jump.
    JumpFloat,
}

impl MoveState {
    /// Every state, in declaration order.
    pub const ALL: [MoveState; 7] = [
        MoveState::Stand,
        MoveState::Run,
        MoveState::Crouch,
        MoveState::CrouchWalk,
        MoveState::Airwalk,
        MoveState::JumpStart,
        MoveState::JumpFloat,
    ];

    /// The state's index in declaration order, for packing into track flags.
    pub(crate) fn bits(self) -> u8 {
        MoveState::ALL.iter().position(|s| *s == self).unwrap_or(0) as u8
    }

    /// The inverse of `bits`; anything past the last state is Stand.
    pub(crate) fn from_bits(bits: u8) -> MoveState {
        MoveState::ALL
            .get(usize::from(bits))
            .copied()
            .unwrap_or(MoveState::Stand)
    }

    /// The activity name without its slot suffix.
    pub(crate) fn stem(self) -> &'static str {
        match self {
            MoveState::Stand => "ACT_MP_STAND",
            MoveState::Run => "ACT_MP_RUN",
            MoveState::Crouch => "ACT_MP_CROUCH",
            MoveState::CrouchWalk => "ACT_MP_CROUCHWALK",
            MoveState::Airwalk => "ACT_MP_AIRWALK",
            MoveState::JumpStart => "ACT_MP_JUMP_START",
            MoveState::JumpFloat => "ACT_MP_JUMP_FLOAT",
        }
    }
}

/// How far back the tracks look for a change, a jump or a landing.
pub(crate) const LOOKBACK_S: f32 = 1.0;

/// Everything posing needs about one player at one tick, read from the tracks alone.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct AnimInput {
    pub(crate) class: TfClass,
    pub(crate) team: Team,
    pub(crate) feet: [f32; 3],
    pub(crate) feet_yaw: f32,
    pub(crate) eye_yaw: f32,
    pub(crate) eye_pitch: f32,
    pub(crate) velocity: [f32; 2],
    pub(crate) ducked: bool,
    pub(crate) on_ground: bool,
    pub(crate) jump: Option<f32>,
    pub(crate) slot: Option<AnimSlot>,
    pub(crate) weapon: Option<u32>,
    pub(crate) stride: f64,
    pub(crate) time: f64,
    pub(crate) state: MoveState,
    pub(crate) prev_state: MoveState,
    pub(crate) prev_slot: Option<AnimSlot>,
    pub(crate) since_change: f32,
    pub(crate) since_landed: Option<f32>,
}

impl AnimInput {
    /// A player standing at the origin with every angle and the velocity zero.
    #[cfg(test)]
    pub(crate) fn still(class: TfClass, team: Team) -> AnimInput {
        AnimInput {
            class,
            team,
            feet: [0.; 3],
            feet_yaw: 0.,
            eye_yaw: 0.,
            eye_pitch: 0.,
            velocity: [0.; 2],
            ducked: false,
            on_ground: true,
            jump: None,
            slot: None,
            weapon: None,
            stride: 0.,
            time: 0.,
            state: MoveState::Stand,
            prev_state: MoveState::Stand,
            prev_slot: None,
            since_change: LOOKBACK_S,
            since_landed: None,
        }
    }

    /// The player's class.
    pub fn class(&self) -> TfClass {
        self.class
    }

    /// The player's team.
    pub fn team(&self) -> Team {
        self.team
    }

    /// The feet position in world units.
    pub fn feet(&self) -> [f32; 3] {
        self.feet
    }

    /// The body's yaw in degrees.
    pub fn feet_yaw(&self) -> f32 {
        self.feet_yaw
    }

    /// The eyes' yaw in degrees.
    pub fn eye_yaw(&self) -> f32 {
        self.eye_yaw
    }

    /// The eyes' pitch in degrees, positive looking down.
    pub fn eye_pitch(&self) -> f32 {
        self.eye_pitch
    }

    /// The horizontal velocity in world units per second.
    pub fn velocity(&self) -> [f32; 2] {
        self.velocity
    }

    /// Whether the player is ducked.
    pub fn ducked(&self) -> bool {
        self.ducked
    }

    /// Whether the player stands on the ground.
    pub fn on_ground(&self) -> bool {
        self.on_ground
    }

    /// Seconds since the jump began, if one is under way.
    pub fn jump(&self) -> Option<f32> {
        self.jump
    }

    /// The held weapon's animation slot, if known.
    pub fn slot(&self) -> Option<AnimSlot> {
        self.slot
    }

    /// The active weapon's item definition index at the tick, once the demo has named it.
    pub fn weapon(&self) -> Option<u32> {
        self.weapon
    }

    /// This input holding `weapon` as its active item definition index; a seam for app tests.
    #[doc(hidden)]
    pub fn with_weapon(self, weapon: Option<u32>) -> AnimInput {
        AnimInput { weapon, ..self }
    }

    /// Horizontal units walked in the current run.
    pub fn stride(&self) -> f64 {
        self.stride
    }

    /// Seconds of the tick.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// The current movement state.
    pub fn state(&self) -> MoveState {
        self.state
    }

    /// The movement state before the last change.
    pub fn prev_state(&self) -> MoveState {
        self.prev_state
    }

    /// The weapon slot before the last change.
    pub fn prev_slot(&self) -> Option<AnimSlot> {
        self.prev_slot
    }

    /// Seconds since the state or slot last changed, at most one second.
    pub fn since_change(&self) -> f32 {
        self.since_change
    }

    /// Seconds since the player landed, if recently.
    pub fn since_landed(&self) -> Option<f32> {
        self.since_landed
    }
}
