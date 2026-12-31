//! Requests and validation for cached trajectory playback.

use std::iter::repeat_n;

use bevy::prelude::*;
use itertools::Itertools;
use thiserror::Error;

use crate::dice::{DiceRoll, DiceTerm, DieKind, MAX_OPTION_ITERATIONS, RollOutcome};

use crate::sim::{MAX_DICE_PER_ROLL, SimulationError};

/// Requests a cached throw, optionally with externally supplied final faces.
#[derive(Message, Clone, Reflect)]
pub struct RollRequest {
    pub roll_id: u64,
    pub roll: DiceRoll,
    pub arena: Entity,
    pub outcome: Option<RollOutcome>,
}

/// Warms the two-entry trajectory queue for an arena and expression.
#[derive(Message, Clone)]
pub struct PrecomputeRequest {
    pub roll: DiceRoll,
    pub arena: Entity,
}

/// Emitted when a requested cached roll cannot complete.
#[derive(Message, Clone, Debug)]
pub struct RollFailed {
    pub roll_id: u64,
    pub arena: Entity,
    pub reason: RollFailure,
}

/// Failures encountered while preparing or playing a cached roll.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum RollFailure {
    #[error("invalid outcome: {0}")]
    InvalidOutcome(#[from] OutcomeError),
    #[error("arena no longer exists")]
    MissingArena,
    #[error("arena diceset no longer exists")]
    MissingDiceset,
    #[error("diceset asset is unavailable")]
    AssetUnavailable,
    #[error("dice geometry cannot map the requested faces")]
    InvalidGeometry,
    #[error("simulation did not produce a usable throw")]
    SimulationFailed,
    #[error("arena changed during playback")]
    ArenaChanged,
    #[error("dice were removed during playback")]
    DiceRemoved,
}

impl From<SimulationError> for RollFailure {
    fn from(err: SimulationError) -> Self {
        match err {
            SimulationError::InvalidInput => Self::InvalidGeometry,
            SimulationError::DidNotSettle => Self::SimulationFailed,
        }
    }
}

/// Invalid expression settings or externally supplied outcome data.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum OutcomeError {
    #[error("expression must contain at least one dice term")]
    NoDice,
    #[error("invalid dice options")]
    InvalidOptions,
    #[error("outcome term count does not match the expression")]
    TermCount,
    #[error("outcome dice count does not match its terms")]
    DiceCount,
    #[error("outcome die kind does not match its term")]
    DieKind,
    #[error("outcome die value is outside its face range")]
    DieValue,
    #[error("outcome die sign does not match its term")]
    DieSign,
    #[error("outcome total does not match its dice and adjustment")]
    Total,
    #[error("roll exceeds the physical dice limit")]
    TooManyDice,
}

/// Physical dice needed to show one die of `kind`.
fn bodies(kind: DieKind) -> u64 {
    if kind == DieKind::D100 { 2 } else { 1 }
}

/// `count` dice after the term's keep modifiers.
fn kept(term: &DiceTerm, count: u32) -> u32 {
    [term.options.keep_highest, term.options.keep_lowest].into_iter().flatten().fold(count, u32::min)
}

/// Validates expression options and its initial physical body count.
pub fn validate_roll(roll: &DiceRoll) -> Result<(), OutcomeError> {
    if roll.terms.is_empty() {
        return Err(OutcomeError::NoDice);
    }
    let mut body_count = 0;
    for term in roll.terms.iter() {
        term.options.validate_for(term.kind).map_err(|_| OutcomeError::InvalidOptions)?;
        if term.count == 0 {
            return Err(OutcomeError::DiceCount);
        }
        body_count += u64::from(term.count) * bodies(term.kind);
        if body_count > MAX_DICE_PER_ROLL as u64 {
            return Err(OutcomeError::TooManyDice);
        }
    }
    Ok(())
}

/// Canonical base composition after keep modifiers, excluding additional explosions.
pub fn base_composition(roll: &DiceRoll) -> Result<Vec<DieKind>, OutcomeError> {
    validate_roll(roll)?;
    let kinds = roll.terms.iter().flat_map(|term| {
        let ones = (term.kind == DieKind::D100).then_some(DieKind::D10);
        repeat_n([Some(term.kind), ones], kept(term, term.count) as usize).flatten().flatten()
    });
    Ok(kinds.sorted_by_key(|kind| kind.mesh_index()).collect())
}

/// Validates untrusted final dice without indexing through unchecked term lengths.
pub fn validate_outcome(roll: &DiceRoll, outcome: &RollOutcome) -> Result<(), OutcomeError> {
    validate_roll(roll)?;
    if outcome.term_lengths.len() != roll.terms.len() {
        return Err(OutcomeError::TermCount);
    }
    if outcome.term_lengths.iter().map(|&len| u64::from(len)).sum::<u64>() != outcome.dice.len() as u64 {
        return Err(OutcomeError::DiceCount);
    }
    let mut dice = outcome.dice.as_slice();
    let mut body_count = 0;
    let mut total = roll.adjustment;
    for (term, &len) in roll.terms.iter().zip(&outcome.term_lengths) {
        let explodes = term.options.explode_at_or_above.is_some_and(|threshold| threshold <= term.kind.sides());
        let extra = if explodes { MAX_OPTION_ITERATIONS } else { 0 };
        if !(kept(term, term.count)..=kept(term, term.count.saturating_add(extra))).contains(&len) {
            return Err(OutcomeError::DiceCount);
        }
        body_count += u64::from(len) * bodies(term.kind);
        if body_count > MAX_DICE_PER_ROLL as u64 {
            return Err(OutcomeError::TooManyDice);
        }
        let (term_dice, rest) = dice.split_at(len as usize);
        dice = rest;
        let mut term_total = 0i32;
        for die in term_dice {
            if die.kind != term.kind {
                return Err(OutcomeError::DieKind);
            }
            if !(1..=term.kind.sides()).contains(&die.value) {
                return Err(OutcomeError::DieValue);
            }
            if die.negate != term.negate {
                return Err(OutcomeError::DieSign);
            }
            term_total = term_total.saturating_add(die.value as i32);
        }
        total = total.saturating_add(if term.negate { -term_total } else { term_total });
    }
    if total == outcome.total { Ok(()) } else { Err(OutcomeError::Total) }
}

#[cfg(test)]
mod tests {
    use rand::{SeedableRng, rngs::StdRng};

    use super::*;
    use crate::dice::{Options, RolledDie};

    fn outcome(roll: &DiceRoll) -> RollOutcome {
        roll.roll_detailed(&mut StdRng::seed_from_u64(42))
    }

    #[test]
    fn mixed_signs_and_saturating_totals_match_math() {
        let mut roll = DiceRoll::parse("2d20-1d4+5").expect("valid expression");
        for adjustment in [5, i32::MAX, i32::MIN] {
            roll.adjustment = adjustment;
            assert_eq!(validate_outcome(&roll, &outcome(&roll)), Ok(()));
        }
    }

    #[test]
    fn malformed_term_lengths_are_rejected_without_slicing() {
        let roll = DiceRoll::parse("1d6+1d4").expect("valid expression");
        let mut result = outcome(&roll);
        result.term_lengths = vec![u32::MAX, u32::MAX];
        assert_eq!(validate_outcome(&roll, &result), Err(OutcomeError::DiceCount));
        result.term_lengths.clear();
        assert_eq!(validate_outcome(&roll, &result), Err(OutcomeError::TermCount));
    }

    #[test]
    fn rejects_inconsistent_faces_signs_kinds_and_totals() {
        let roll = DiceRoll::parse("1d6").expect("valid expression");
        let valid = outcome(&roll);
        for value in [0, 7, u32::MAX] {
            let mut result = valid.clone();
            result.dice[0].value = value;
            assert_eq!(validate_outcome(&roll, &result), Err(OutcomeError::DieValue));
        }
        let mut result = valid.clone();
        result.dice[0].negate = true;
        assert_eq!(validate_outcome(&roll, &result), Err(OutcomeError::DieSign));
        result = valid.clone();
        result.dice[0].kind = DieKind::D4;
        assert_eq!(validate_outcome(&roll, &result), Err(OutcomeError::DieKind));
        result = valid;
        result.total += 1;
        assert_eq!(validate_outcome(&roll, &result), Err(OutcomeError::Total));
    }

    #[test]
    fn percentile_pairs_count_as_two_bodies() {
        let roll = DiceRoll::parse("10d100").expect("valid expression");
        assert_eq!(validate_outcome(&roll, &outcome(&roll)), Ok(()));
        assert_eq!(
            validate_roll(&DiceRoll::parse("11d100").expect("valid expression")),
            Err(OutcomeError::TooManyDice)
        );
        assert_eq!(
            validate_roll(&DiceRoll::parse("10d100+1d4").expect("valid expression")),
            Err(OutcomeError::TooManyDice)
        );
    }

    #[test]
    fn keep_and_explode_counts_follow_final_contributions() {
        let mut roll = DiceRoll::parse("4d6").expect("valid expression");
        roll.terms[0].options = Options::default().with_keep_highest(3).with_keep_lowest(2);
        assert_eq!(validate_outcome(&roll, &outcome(&roll)), Ok(()));
        roll.terms[0].options = Options::default().with_explode_at_or_above(6).with_keep_highest(6);
        for count in [4, 5, 6] {
            let result = RollOutcome {
                dice: vec![RolledDie { kind: DieKind::D6, value: 6, negate: false }; count],
                term_lengths: vec![count as u32],
                total: count as i32 * 6,
            };
            assert_eq!(validate_outcome(&roll, &result), Ok(()));
        }
        let mut result = outcome(&roll);
        result.dice.truncate(3);
        result.term_lengths = vec![3];
        assert_eq!(validate_outcome(&roll, &result), Err(OutcomeError::DiceCount));
    }

    #[test]
    fn exploded_outcomes_cannot_exceed_body_limit() {
        let roll = DiceRoll::parse("10d100").expect("valid expression").with_explode();
        let result = RollOutcome {
            dice: vec![RolledDie { kind: DieKind::D100, value: 100, negate: false }; 11],
            term_lengths: vec![11],
            total: 1100,
        };
        assert_eq!(validate_outcome(&roll, &result), Err(OutcomeError::TooManyDice));
    }

    #[test]
    fn invalid_options_are_rejected_before_rolling() {
        let roll = DiceRoll::parse("1d6")
            .expect("valid expression")
            .with_options(Options::default().with_reroll_at_or_below(6));
        assert_eq!(validate_roll(&roll), Err(OutcomeError::InvalidOptions));
    }
    #[test]
    fn constant_only_requests_and_warming_are_rejected() {
        for adjustment in [0, 5, -5] {
            let roll = DiceRoll { terms: vec![], adjustment };
            let outcome = RollOutcome { total: adjustment, dice: vec![], term_lengths: vec![] };
            assert_eq!(validate_roll(&roll), Err(OutcomeError::NoDice));
            assert_eq!(base_composition(&roll), Err(OutcomeError::NoDice));
            assert_eq!(validate_outcome(&roll, &outcome), Err(OutcomeError::NoDice));
        }
    }
}
