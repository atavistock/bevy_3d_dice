//! Dice on a felt table, with sound, and with every look one key away.
//!
//! - Space or click: roll.
//! - L: repaint the dice in the next look, even while they lie on the table.
//!
//! Run: `cargo run --example tabletop --features "plain_white sounds"`

use bevy::prelude::*;
use bevy_3d_dice::render::{DiceLooks, DicePlugin, DiceRoller, Diceset, RollComplete};

#[path = "common/mod.rs"]
mod common;
use common::{room_light, spawn_table};

const EXPRESSION: &str = "2d6+1d20+1d12+1d8+1d4";

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, DicePlugin::default()))
        .insert_resource(ClearColor(Color::BLACK))
        .add_systems(Startup, (spawn_table, setup_scene))
        .add_systems(PostStartup, roll)
        .add_systems(Update, (roll.run_if(roll_requested), next_look.run_if(look_requested), show_result))
        .add_plugins(common::SmokeTestPlugin)
        .run();
}

fn setup_scene(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 12.0, 7.0).looking_at(Vec3::new(0.0, 0.0, 0.3), Vec3::Y),
        room_light(&mut images),
    ));
    commands.spawn((
        Text::new(""),
        TextFont { font_size: FontSize::Px(28.0), ..default() },
        Node { position_type: PositionType::Absolute, bottom: Val::Px(28.0), left: Val::Px(32.0), ..default() },
    ));
}

fn roll_requested(keys: Res<ButtonInput<KeyCode>>, buttons: Res<ButtonInput<MouseButton>>) -> bool {
    keys.just_pressed(KeyCode::Space) || buttons.just_pressed(MouseButton::Left)
}

fn look_requested(keys: Res<ButtonInput<KeyCode>>) -> bool {
    keys.just_pressed(KeyCode::KeyL)
}

fn roll(mut roller: DiceRoller, mut text: Single<&mut Text>) {
    match roller.roll_expr(EXPRESSION) {
        Ok(_) => text.0.clear(),
        Err(err) => text.0 = err.to_string(),
    }
}

/// Assigning `look` is all it takes; the plugin repaints the dice in the background.
fn next_look(mut diceset: Single<&mut Diceset>, mut position: Local<usize>) {
    let looks: Vec<_> = DiceLooks::built_in().iter().collect();
    let (name, look) = looks[*position % looks.len()];
    info!("painting the dice {name}");
    diceset.look = Some(look);
    *position += 1;
}

fn show_result(mut completed: MessageReader<RollComplete>, mut text: Single<&mut Text>) {
    for event in completed.read() {
        text.0 = event.outcome.display(&event.roll).to_string();
    }
}
