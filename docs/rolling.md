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

## Seeding

Results come from `DiceRng`, and the motion of the dice from a separate `DiceSimulationRng`, so background work never changes what is rolled. Both start from entropy; seed either for repeatable rolls. `DiceRng::new` also accepts a generator of your own.

```rust
use bevy_3d_dice::render::{DiceRng, DiceSimulationRng};

app.insert_resource(DiceRng::from_seed(0xD1CE));
app.insert_resource(DiceSimulationRng::from_seed(0xD1CE));
```
