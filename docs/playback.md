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
