# bevy_3d_dice

Physics-driven 3D dice for Bevy 0.20. Roll a dice expression, watch the dice tumble and settle, read the result.

- d4, d6, d8, d10, d12, d20, and d100, with keep, reroll, and explode modifiers.
- Any color, with optional metal edges, changeable while the dice lie on the table.
- Real recorded physics, without adding a physics plugin to your world.
- Results you can force, so a server or a replay can decide the roll.
- Optional impact sounds.

## Quick start

```toml
[dependencies]
bevy = "0.20"
bevy_3d_dice = { version = "0.6", features = ["plain_white"] }
```

```rust
use bevy::prelude::*;
use bevy_3d_dice::render::{DicePlugin, DiceRoller, RollComplete};

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, DicePlugin::default()))
        .add_systems(Startup, |mut commands: Commands| {
            commands.spawn((Camera3d::default(), Transform::from_xyz(0.0, 12.0, 7.0).looking_at(Vec3::ZERO, Vec3::Y)));
        })
        .add_systems(PostStartup, |mut roller: DiceRoller| {
            let _ = roller.roll_expr("3d6+2");
        })
        .add_systems(Update, |mut completed: MessageReader<RollComplete>| {
            for event in completed.read() {
                info!("{}", event.outcome.display(&event.roll)); // 3d6(4,2,1) + 2 = 9
            }
        })
        .run();
}
```

## Features

- `template`: embeds the built-in dice (about 1 MB) and spawns a default arena for them.
- `plain_white`, `halloween`, `metal`, `clear_orange`: `template`, plus that look for the default arena.
- `sounds`: clicks when dice hit the table or each other.

## Documentation

- [Rolling](docs/rolling.md): reading results, forcing them, seeding.
- [Dice expressions](docs/expressions.md): syntax, modifiers, and rolling without graphics.
- [Looks](docs/looks.md): colors, metal edges, look files, and your own dice models.
- [Arenas](docs/arenas.md): size, throw and physics tuning, lighting, and render layers.
- [Sounds and impacts](docs/sounds.md): volume, your own samples, and effects on impact.
- [Playback](docs/playback.md): how throws are precomputed, and how to warm them up.

## Examples

Start with `cargo run --example tabletop --features "plain_white sounds"`. The others are [`simple_d20`](examples/simple_d20.rs), [`dice_expressions`](examples/dice_expressions.rs), [`two_arenas`](examples/two_arenas.rs), and [`isolated_layer`](examples/isolated_layer.rs); each file says how to run it.

## License

BSD-2-Clause-Patent. See [`LICENSE.txt`](LICENSE.txt).
