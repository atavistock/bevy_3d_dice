//! Roll API: [`DiceRoller`] system param plus [`RollRequest`]/[`RollComplete`] messages.

use bevy::ecs::query::QuerySingleError;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use thiserror::Error;

use crate::dice::{DiceRoll, DieKind, ParseError, RollOutcome};
use crate::sim::ImpactSurface;

use super::arena::DefaultArena;
use super::cached_roll::{OutcomeError, PrecomputeRequest, RollRequest, validate_outcome, validate_roll};

/// Emitted when recorded playback for `roll_id` completes.
#[derive(Message, Clone, Reflect)]
pub struct RollComplete {
    pub roll_id: u64,
    pub roll: DiceRoll,
    pub outcome: RollOutcome,
    pub arena: Entity,
}

/// Emitted when a die strikes something during playback; drives sounds, particles, or shake.
#[derive(Message, Clone, Copy, Debug, Reflect)]
pub struct DiceImpact {
    pub arena: Entity,
    pub die: Entity,
    pub kind: DieKind,
    /// World position of the die's center.
    pub position: Vec3,
    /// From just audible near 0.0 to the hardest hits at 1.0.
    pub strength: f32,
    pub surface: ImpactSurface,
}

/// Reasons [`DiceRoller::roll`] (no-arena form) can fail.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Error)]
pub enum NoDefaultArena {
    /// Zero entities carry the [`DefaultArena`] marker.
    #[error("no DefaultArena in the world")]
    None,
    /// More than one entity carries the [`DefaultArena`] marker.
    #[error("multiple DefaultArenas in the world")]
    Ambiguous,
}

/// Reasons [`DiceRoller::roll_expr`] can fail.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum RollError {
    /// The expression failed to parse.
    #[error("parse error: {0}")]
    Parse(#[from] ParseError),
    /// No (or multiple) [`DefaultArena`] entities exist.
    #[error(transparent)]
    Arena(#[from] NoDefaultArena),
    /// The supplied outcome is inconsistent with the expression.
    #[error("invalid outcome: {0}")]
    Outcome(#[from] OutcomeError),
}

/// Monotonic roll-id counter shared by [`DiceRoller`].
#[derive(Resource, Default)]
pub struct NextRollId {
    pub value: u64,
}

/// System param for triggering rolls. [`roll`](Self::roll) targets the
/// [`DefaultArena`]; [`roll_in`](Self::roll_in) targets a specific arena.
///
/// ```no_run
/// # use bevy_3d_dice::{dice::DiceRoll, render::DiceRoller};
/// fn cast(mut roller: DiceRoller) {
///     let _ = roller.roll(DiceRoll::parse("3d6").unwrap());
/// }
/// ```
#[derive(SystemParam)]
pub struct DiceRoller<'w, 's> {
    writer: MessageWriter<'w, RollRequest>,
    warm_writer: MessageWriter<'w, PrecomputeRequest>,
    default_arena: Query<'w, 's, Entity, With<DefaultArena>>,
    next_roll_id: ResMut<'w, NextRollId>,
}

impl DiceRoller<'_, '_> {
    fn default_arena(&self) -> Result<Entity, NoDefaultArena> {
        self.default_arena.single().map_err(|err| match err {
            QuerySingleError::NoEntities(_) => NoDefaultArena::None,
            QuerySingleError::MultipleEntities(_) => NoDefaultArena::Ambiguous,
        })
    }

    fn submit(&mut self, arena: Entity, roll: DiceRoll, outcome: Option<RollOutcome>) -> u64 {
        self.next_roll_id.value = self.next_roll_id.value.wrapping_add(1);
        let roll_id = self.next_roll_id.value;
        self.writer.write(RollRequest { roll_id, roll, arena, outcome });
        roll_id
    }

    /// Submits `roll` to the [`DefaultArena`]; errors if zero or multiple
    /// arenas carry that marker. Accepts [`DiceRoll`] or `&DiceRoll`.
    pub fn roll(&mut self, roll: impl Into<DiceRoll>) -> Result<u64, NoDefaultArena> {
        Ok(self.roll_in(self.default_arena()?, roll))
    }

    /// Queues a cached throw in `arena`, waiting for refill when empty; returns its roll id.
    pub fn roll_in(&mut self, arena: Entity, roll: impl Into<DiceRoll>) -> u64 {
        self.submit(arena, roll.into(), None)
    }

    /// Submits validated final faces to `arena` for cached trajectory playback.
    pub fn roll_in_with_outcome(
        &mut self,
        arena: Entity,
        roll: impl Into<DiceRoll>,
        outcome: RollOutcome,
    ) -> Result<u64, OutcomeError> {
        let roll = roll.into();
        validate_outcome(&roll, &outcome)?;
        Ok(self.submit(arena, roll, Some(outcome)))
    }

    /// Submits validated final faces to the default arena.
    pub fn roll_with_outcome(&mut self, roll: impl Into<DiceRoll>, outcome: RollOutcome) -> Result<u64, RollError> {
        Ok(self.roll_in_with_outcome(self.default_arena()?, roll, outcome)?)
    }

    /// Fills the arena and expression queue without starting playback.
    pub fn precompute_in(&mut self, arena: Entity, roll: impl Into<DiceRoll>) -> Result<(), OutcomeError> {
        let roll = roll.into();
        validate_roll(&roll)?;
        self.warm_writer.write(PrecomputeRequest { roll, arena });
        Ok(())
    }

    /// Parses `expression` and submits to the [`DefaultArena`]. Combined parse +
    /// roll for one-liner call sites.
    ///
    /// ```no_run
    /// # use bevy_3d_dice::render::DiceRoller;
    /// fn cast(mut roller: DiceRoller) {
    ///     let _ = roller.roll_expr("3d6+2");
    /// }
    /// ```
    pub fn roll_expr(&mut self, expression: &str) -> Result<u64, RollError> {
        Ok(self.roll(DiceRoll::parse(expression)?)?)
    }

    /// Parses `expression` and submits to `arena`.
    pub fn roll_expr_in(&mut self, arena: Entity, expression: &str) -> Result<u64, RollError> {
        Ok(self.roll_in(arena, DiceRoll::parse(expression)?))
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::SystemState;

    use super::*;
    use crate::dice::RolledDie;

    #[test]
    fn rejected_outcome_does_not_consume_id_or_queue_request() {
        let mut world = World::new();
        world.init_resource::<Messages<RollRequest>>();
        world.init_resource::<Messages<PrecomputeRequest>>();
        world.init_resource::<NextRollId>();
        let arena = world.spawn(DefaultArena).id();
        let roll = DiceRoll::parse("1d6").expect("valid expression");
        let mut state = SystemState::<DiceRoller>::new(&mut world);
        let invalid = RollOutcome {
            total: 7,
            dice: vec![RolledDie { kind: DieKind::D6, value: 7, negate: false }],
            term_lengths: vec![1],
        };
        assert_eq!(
            state.get_mut(&mut world).expect("roller parameters").roll_in_with_outcome(arena, &roll, invalid),
            Err(OutcomeError::DieValue)
        );
        assert_eq!(world.resource::<NextRollId>().value, 0);
        assert!(world.resource::<Messages<RollRequest>>().is_empty());
        let valid = RollOutcome {
            total: 6,
            dice: vec![RolledDie { kind: DieKind::D6, value: 6, negate: false }],
            term_lengths: vec![1],
        };
        assert_eq!(
            state.get_mut(&mut world).expect("roller parameters").roll_with_outcome(&roll, valid.clone()),
            Ok(1)
        );
        let queued = world.resource_mut::<Messages<RollRequest>>().drain().collect::<Vec<_>>();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].arena, arena);
        assert_eq!(queued[0].outcome, Some(valid));
        state.get_mut(&mut world).expect("roller parameters").precompute_in(arena, roll).expect("valid warm request");
        assert_eq!(world.resource::<NextRollId>().value, 1);
        assert_eq!(world.resource::<Messages<PrecomputeRequest>>().len(), 1);
    }
}
