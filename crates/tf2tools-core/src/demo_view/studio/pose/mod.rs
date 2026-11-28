//! Posing a class rig: TF2's player animation state and Source's bone setup as behaviour.

mod activity;
mod blend;
mod input;

#[allow(unused_imports)] // Read by the evaluator once it lands.
pub(crate) use input::LOOKBACK_S;
pub use input::{AnimInput, AnimSlot, MoveState};
#[cfg(test)]
pub(crate) mod test_model;
