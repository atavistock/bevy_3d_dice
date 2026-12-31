# Looks

A look is a body color, an ink color, a finish, and optional metal edges. The built-in dice are one model, painted at runtime.

```rust
use bevy::prelude::*;
use bevy_3d_dice::render::{DiceLook, DicePlugin, Diceset};

// Dice of the default arena.
let copper = DiceLook::hex("#d9824a", "#ffffff").unwrap();
app.add_plugins(DicePlugin { look: copper, ..default() });

// Dice for an arena of your own.
let steel = DiceLook::new(Color::srgb(0.75, 0.76, 0.78), Color::BLACK).metallic(1.0).roughness(0.25);
commands.spawn(Diceset::new(steel));

// Blue with gold edges.
let royal = DiceLook::hex("#1d3a94", "#ffffff").unwrap().edges(Color::srgb_u8(227, 169, 60));
```

Assign `look` at any time to repaint, including dice already on the table:

```rust
use bevy::prelude::*;
use bevy_3d_dice::render::{DiceLooks, Diceset};

fn repaint(mut diceset: Single<&mut Diceset>) {
    diceset.look = DiceLooks::built_in().get("plain_black");
}
```

## Look files

The built-in looks are in [`assets/dice_looks.ron`](../assets/dice_looks.ron), and `Diceset::embedded("black_gold")` uses one by name. Files of your own have the same shape:

```ron
{
    "copper": (body: "#d9824a", ink: "#ffffff"),
    "smoke": (body: "#30343ab0", ink: "#ffffff"),
    "royal": (body: "#1d3a94", ink: "#ffffff", edges: "#e3a93c"),
}
```

- `body`, `ink`: `#rrggbb`. A body of `#rrggbbaa` makes see-through dice.
- `roughness`: 0 is polished, 1 is chalky. Defaults to 0.22.
- `metallic`: 1 for bare metal. Defaults to 0.
- `edges`: color of a metal band along every edge. None by default.
- `edge_width`: how far that band reaches onto each face. Defaults to 0.05, for dice about 1 in radius.

```rust
use bevy_3d_dice::render::DiceLooks;

let looks = DiceLooks::load("assets/my_looks.ron").unwrap();
let copper = looks.get("copper");
```

## Your own models

- `Diceset::custom("my_diceset")` loads `assets/my_diceset.glb` with its own materials.
- `Diceset::custom_with(path, orientations)` does the same when the face orientations are stored elsewhere.
- `.with_look(look)` paints a custom model that is made as a template.

The gltf needs:

- One mesh and one material per die, in the order d4, d6, d8, d10, d12, d20, d100, each about 1 in radius.
- `extras.dice_orientations`: for every die, the direction of each face by its number. A d4 lists its corners instead.
- Meshes that look the same after turning any face to any other; otherwise rolls fail with `RollFailure::InvalidGeometry`.

A template also stores numerals in the red channel of its base color texture, the distance from the nearest face edge in green (255 is 0.25 units), and a normal map.
