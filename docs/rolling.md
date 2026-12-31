# Rolling

`DiceRoller` is a system parameter. Each call queues a throw and returns a roll id that comes back with the result.

- `roll_expr("3d6+2")`: parse and roll in the default arena.
- `roll(&roll)`: roll a parsed `DiceRoll` in the default arena.
- `roll_expr_in(arena, "3d6+2")` and `roll_in(arena, &roll)`: the same in a specific arena.

The default arena is the one entity tagged `DefaultArena`; rolling without an arena is an error if there are none or several.

## Reading results

`RollComplete` fires the moment the last die lies still.

```rust
use bevy::prelude::*;
use bevy_3d_dice::render::{RollComplete, RollFailed};

fn report(mut completed: MessageReader<RollComplete>, mut failed: MessageReader<RollFailed>) {
    for event in completed.read() {
        info!("roll {} came to {}", event.roll_id, event.outcome.total);
        for die in &event.outcome.dice {
            info!("  d{}: {}", die.kind.sides(), die.value);
        }
    }
    for event in failed.read() {
        warn!("roll {} failed: {}", event.roll_id, event.reason);
    }
}
```

`event.outcome.display(&event.roll)` formats the whole roll, such as `3d6(4,2,1) + 2 = 9`. `RollFailed` reports rolls that cannot complete: invalid input, unavailable assets, or interrupted playback.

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

## Seeding

Results come from `DiceRng`, and the motion of the dice from a separate `DiceSimulationRng`, so background work never changes what is rolled. Both start from entropy; seed either for repeatable rolls. `DiceRng::new` also accepts a generator of your own.

```rust
use bevy_3d_dice::render::{DiceRng, DiceSimulationRng};

app.insert_resource(DiceRng::from_seed(0xD1CE));
app.insert_resource(DiceSimulationRng::from_seed(0xD1CE));
```
