# Playback

Throws are simulated in the background with `avian3d`, recorded, and played back. Your world needs no physics plugin and never pays for a physics step.

- Each arena keeps two throws ready for every combination of dice it has seen. `3d6` and `3d6+2` share theirs.
- Rolls in one arena play in the order they were submitted. A roll with no throw ready waits for one.
- Physics runs and records at 120 Hz, about 3.4 KB per die per second. Playback interpolates.
- A throw that does not settle is simulated again after 250 ms, doubling up to 8 seconds.
- Changing an arena's size, position, physics, gravity, or meshes discards its throws and fails a roll in progress. Changing its look does not.
- Simulations run on Bevy's async compute task pool. Browser workers are not supported.

## Warming up

The first roll of a new combination has to wait for its simulation. Prepare it ahead of time with `precompute_in`:

```rust
use bevy::prelude::*;
use bevy_3d_dice::dice::DiceRoll;
use bevy_3d_dice::render::{DefaultArena, DiceRoller};

fn warm(mut roller: DiceRoller, arena: Single<Entity, With<DefaultArena>>) {
    let _ = roller.precompute_in(*arena, &DiceRoll::parse("2d20kh1").unwrap());
}
```

`PrecomputeCache::ready_count(arena, &roll)` tells how many throws are ready. Both count the dice left after keep modifiers; extra dice from explosions are simulated on demand.

## Without the roller

Writing a `RollRequest` message does the same as calling `DiceRoller`: `outcome: None` rolls at random and `Some(outcome)` forces the result.

## Forcing a result

Decide the faces yourself and the dice land on them. The throw is still recorded physics; each die is turned beforehand so that the requested face ends up on top.

```rust
use bevy_3d_dice::dice::{DiceRoll, DieKind, RollOutcome, RolledDie};
use bevy_3d_dice::render::DiceRoller;

fn cast(mut roller: DiceRoller) {
    let roll = DiceRoll::parse("2d6+3").unwrap();
    let outcome = RollOutcome {
        total: 14,
        dice: vec![
            RolledDie { kind: DieKind::D6, value: 6, negate: false },
            RolledDie { kind: DieKind::D6, value: 5, negate: false },
        ],
        // Dice per term, in expression order.
        term_lengths: vec![2],
    };
    let _roll_id = roller.roll_with_outcome(&roll, outcome).unwrap();
}
```

- `roll_in_with_outcome(arena, &roll, outcome)` targets a specific arena.
- `roll.roll_detailed(&mut rng)` builds a valid outcome from your own generator.
- List only dice that count toward the total: those kept by `khN` or `klN`, plus any extras from `eN`.
- A d100 value is `1..=100`; `100` lands as `00` and `0`. A d10 value of `10` lands on `0`.
- An outcome that does not fit the expression returns an `OutcomeError` and uses up no roll id. A throw holds at most 20 physical dice, and a d100 is two of them.
