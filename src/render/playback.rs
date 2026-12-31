//! Playback of one recorded throw on rendered dice.

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;

use crate::sim::RecordedThrow;

use super::{
    diceset::GltfAssetHandles,
    roller::DiceImpact,
    spawn::{SpawnedDie, despawn_all},
};

/// Seconds in which thrown dice grow to full size and the previous ones shrink away.
const ENTER_SECONDS: f32 = 0.1;
const LEAVE_SECONDS: f32 = 0.15;
const ENTER_SCALE: f32 = 0.3;

/// A recording in progress and the dice that act it out.
pub struct Playback {
    arena: Entity,
    recording: RecordedThrow,
    /// Turn of each die that puts the requested face on top.
    corrections: Vec<Quat>,
    dice: Vec<Entity>,
    /// Dice of the previous roll, on their way out.
    leaving: Vec<Entity>,
    elapsed: f32,
}

impl Playback {
    /// Spawns the dice at their first recorded pose, replacing those in `leaving`.
    pub fn start(
        world: &mut World,
        arena: Entity,
        recording: RecordedThrow,
        corrections: Vec<Quat>,
        handles: &GltfAssetHandles,
        layer: u8,
        leaving: Vec<Entity>,
    ) -> Self {
        let dice = recording
            .kinds
            .iter()
            .map(|kind| {
                let bundle = (
                    SpawnedDie { kind: *kind, arena },
                    Mesh3d(handles.mesh(kind.mesh_index())),
                    MeshMaterial3d(handles.material(kind.mesh_index())),
                    Transform::from_scale(Vec3::splat(ENTER_SCALE)),
                    RenderLayers::layer(layer as usize),
                );
                world.spawn(bundle).id()
            })
            .collect();
        let playback = Self { arena, recording, corrections, dice, leaving, elapsed: 0.0 };
        playback.pose_dice(world);
        playback
    }

    pub fn is_intact(&self, world: &World) -> bool {
        self.dice.iter().all(|die| world.get::<Transform>(*die).is_some())
    }

    /// Moves the dice on by `delta` seconds; true once the recording has ended.
    pub fn advance(&mut self, world: &mut World, delta: f32) -> bool {
        let before = self.elapsed;
        let duration = self.recording.duration();
        self.elapsed = (before + delta).min(duration);
        let finished = self.elapsed >= duration;
        self.pose_dice(world);
        if before < ENTER_SECONDS {
            let remaining = 1.0 - (self.elapsed / ENTER_SECONDS).min(1.0);
            set_scale(world, &self.dice, 1.0 - (1.0 - ENTER_SCALE) * remaining.powi(3));
        }
        if finished || self.elapsed >= LEAVE_SECONDS {
            despawn_all(world, self.leaving.drain(..));
        } else {
            set_scale(world, &self.leaving, 1.0 - (self.elapsed / LEAVE_SECONDS).powi(3));
        }
        self.report_impacts(world, before);
        finished
    }

    /// Leaves the dice where they lie.
    pub fn into_dice(self) -> Vec<Entity> {
        self.dice
    }

    /// Removes every die of an interrupted throw.
    pub fn abort(self, world: &mut World) {
        despawn_all(world, self.leaving.into_iter().chain(self.dice));
    }

    fn pose_dice(&self, world: &mut World) {
        for (body, (die, correction)) in self.dice.iter().zip(&self.corrections).enumerate() {
            if let Some((position, rotation)) = self.recording.pose(body, self.elapsed)
                && let Some(mut transform) = world.get_mut::<Transform>(*die)
            {
                transform.translation = position;
                transform.rotation = rotation * correction;
            }
        }
    }

    /// Announces the hits between `before` and the current time.
    fn report_impacts(&self, world: &mut World, before: f32) {
        let impacts = &self.recording.impacts;
        let from = impacts.partition_point(|impact| impact.time <= before);
        for impact in impacts[from..].iter().take_while(|impact| impact.time <= self.elapsed) {
            let Some((position, _)) = self.recording.pose(impact.body, impact.time) else { continue };
            world.write_message(DiceImpact {
                arena: self.arena,
                die: self.dice[impact.body],
                kind: self.recording.kinds[impact.body],
                position,
                strength: impact.strength,
                surface: impact.surface,
            });
        }
    }
}

fn set_scale(world: &mut World, dice: &[Entity], scale: f32) {
    for die in dice {
        if let Some(mut transform) = world.get_mut::<Transform>(*die) {
            transform.scale = Vec3::splat(scale);
        }
    }
}
