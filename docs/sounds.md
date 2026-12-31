# Sounds and impacts

The `sounds` feature makes dice click on the table and on each other: louder for harder hits, lower for bigger dice. The clicks are in [`assets/dice_clicks.wav`](../assets/dice_clicks.wav) and built into your binary, about 170 KB. It needs Bevy's `AudioPlugin`, which `DefaultPlugins` includes once the feature is on.

```rust
use bevy::prelude::*;
use bevy_3d_dice::render::DiceSounds;

fn tune(mut sounds: ResMut<DiceSounds>, assets: Res<AssetServer>) {
    sounds.volume = 0.5; // 0.0 mutes
    sounds.table = vec![assets.load("felt_1.ogg").into(), assets.load("felt_2.ogg").into()];
}
```

`table` holds the clips for hits on the table and `dice` those for hits on other dice and walls. One is picked at random each time. A `SoundClip` can also be a stretch of a longer file, with a `start` and a `length`. Enable the Bevy feature for your file format, such as `vorbis` for `.ogg`.

## Your own effects

`DiceImpact` is sent for every hit, with or without the feature. Use it for camera shake, particles, or another audio engine.

```rust
use bevy::prelude::*;
use bevy_3d_dice::render::DiceImpact;

fn on_impact(mut impacts: MessageReader<DiceImpact>) {
    for impact in impacts.read() {
        info!("{:?} hit {:?} at {}, strength {:.2}", impact.kind, impact.surface, impact.position, impact.strength);
    }
}
```

`strength` runs from just audible near 0.0 to the hardest hits at 1.0.
