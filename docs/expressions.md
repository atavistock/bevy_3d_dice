# Dice expressions

- `3d6`: three six-sided dice.
- `d20+5`: one d20 plus five.
- `2d6+1d4-1`: several terms and an adjustment.
- `1d20-1d4`: a subtracted term.
- `2d20kh1+5`: keep the highest die, then add five.
- `4d6kl3r1e6`: reroll ones, explode sixes, then keep the lowest three.

Dice have 4, 6, 8, 10, 12, 20, or 100 sides. Case and whitespace do not matter, and modifiers combine in any order:

- `khN`, `klN`: keep the highest or lowest N dice.
- `rN`: reroll dice at or below N.
- `eN`: roll an extra die for each die at or above N.

Parsing fails on a leading `+` or `-`, on an expression without dice (`ParseError::NoDice`), on an adjustment beyond +/-2147483647 (`ParseError::Overflow`), and on duplicate, incomplete, or invalid modifiers.

## Modifiers in code

```rust
use bevy_3d_dice::dice::{DiceRoll, Options};

let roll = DiceRoll::parse("4d6").unwrap().with_options(Options::default().with_keep_highest(3));
```

`Options` also has `with_keep_lowest`, `with_reroll_at_or_below`, and `with_explode_at_or_above`. Rerolls and explosions stop after `MAX_OPTION_ITERATIONS` per term. `DiceRoll::advantage(modifier)` and `disadvantage(modifier)` build the 5e rolls `2d20kh1` and `2d20kl1`.

Modifiers are resolved before the throw, so only dice that count are thrown.

## Without graphics

The `dice` module works on its own, with no plugin and any `rand` generator:

```rust
use bevy_3d_dice::dice::DiceRoll;

let total = DiceRoll::parse("3d6+2").unwrap().roll(&mut rand::rng());
```

`roll_detailed` returns each die as well.
