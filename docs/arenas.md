# Arenas

A `DiceArena` is the box that dice are thrown in. Its floor and walls exist only in the background simulation, so draw a table yourself if you want to see one.

```rust
use bevy::prelude::*;
use bevy_3d_dice::render::{DefaultArena, DiceArena, Diceset};

fn setup(mut commands: Commands) {
    let diceset = commands.spawn(Diceset::embedded("halloween")).id();
    commands.spawn((
        DiceArena::default()
            .name("table")
            .center(0.0, 0.0, 0.0) // the floor is at y
            .size(12.0, 5.0, 6.0)
            .diceset(diceset),
        DefaultArena,
    ));
}
```

Turn off the automatic arena with `DicePlugin { spawn_default_arena: false, ..default() }` when you spawn your own. Arenas can share a `Diceset`, and each rolls independently.

Dice are about 1 in radius. Give large throws room, such as 12 by 10 for 20 d20s.

## Tuning the throw

Dice enter as a loose handful from a random end of the arena's longer side, already rolling.

- `spawn_config(SpawnConfig { .. })`: `speed` at entry, its random spread, and `angular_speed_factor`, where 1.0 is the spin of a die already rolling at that speed.
- `physics(DicePhysicsConfig { .. })`: `restitution` for bounce, `friction` for grip on the table, and damping.
- `DicePlugin::gravity`: -60 by default, tuned for these dice. Change `DiceSimulationGravity.acceleration` at runtime; your own physics is never touched. Weaker gravity plays like slow motion, and 20 dice can then take ten seconds or more to settle.

## Lighting

Each arena brings a `DirectionalLight` and a reflection probe with soft studio lights, which gives polished dice something to reflect. The probe lights everything inside the box except the floor; set `DicePlugin::studio` to `false` to leave it out.

WebGL2 and WebGPU have no reflection probes. Put an `EnvironmentMapLight` on the camera there.

## Render layers

Dice and their light are on render layer 0, with the rest of your scene. Use another layer to keep the dice light off your scene, to draw dice with a HUD camera, or to split arenas across views. The camera has to include the layer:

```rust
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy_3d_dice::render::{DefaultArena, DiceArena, Diceset};

const DICE_LAYER: u8 = 1;

fn setup(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 12.0, 7.0).looking_at(Vec3::ZERO, Vec3::Y),
        RenderLayers::from_layers(&[0, DICE_LAYER as usize]),
    ));
    let diceset = commands.spawn(Diceset::embedded("plain_white")).id();
    commands.spawn((DiceArena::default().diceset(diceset).render_layer(DICE_LAYER), DefaultArena));
}
```

`DicePlugin::render_layer` sets the layer for every arena that does not choose one. The reflection probe ignores layers.

## Components

- `Diceset`: the dice model and its look.
- `DiceArena`: the box, its tuning, and the `Diceset` it uses.
- `DefaultArena`: marks the arena for rolls that name none.
- `SpawnedDie`: on every die, with its kind and arena.

These, `RollRequest`, `RollComplete`, and `DiceImpact` are registered for reflection, so they show up in tools like `bevy-inspector-egui`.
