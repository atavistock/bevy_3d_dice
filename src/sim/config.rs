//! Physics and throw configuration shared by simulation and presentation.

use bevy::prelude::*;

/// Maximum physical dice per throw; percentile dice consume two bodies each.
pub const MAX_DICE_PER_ROLL: usize = 20;

/// Arena geometry and tuning without rendering or asset references.
#[derive(Clone)]
pub struct SimulationArena {
    pub center: Vec3,
    pub size: Vec3,
    pub physics: DicePhysicsConfig,
    pub spawn: SpawnConfig,
}

impl SimulationArena {
    /// Every throw and physics setting as a plain number; all of them must be finite and at least zero.
    pub fn tuning(&self) -> [f32; 9] {
        let DicePhysicsConfig { restitution, friction, angular_damping, linear_damping } = self.physics;
        let SpawnConfig { speed, speed_min_factor, speed_jitter, vertical_velocity_fraction, angular_speed_factor } =
            self.spawn;
        [
            restitution,
            friction,
            angular_damping,
            linear_damping,
            speed,
            speed_min_factor,
            speed_jitter,
            vertical_velocity_fraction,
            angular_speed_factor,
        ]
    }
}

impl Default for SimulationArena {
    fn default() -> Self {
        Self {
            center: Vec3::ZERO,
            size: Vec3::new(12.0, 5.0, 6.0),
            physics: DicePhysicsConfig::default(),
            spawn: SpawnConfig::default(),
        }
    }
}

/// Tunables for the dice rigid bodies inside an arena.
#[derive(Clone, Reflect)]
pub struct DicePhysicsConfig {
    /// Bounciness on collision (0 = no bounce, 1 = elastic).
    pub restitution: f32,
    /// Grip on the table. Walls and other dice are slicker, so dice slide apart instead of climbing.
    pub friction: f32,
    /// Per-second decay of angular velocity on the table; mostly off in the air, stronger late in a roll.
    pub angular_damping: f32,
    /// Per-second decay of linear velocity, applied the same way.
    pub linear_damping: f32,
}

impl Default for DicePhysicsConfig {
    fn default() -> Self {
        Self { restitution: 0.34, friction: 0.42, angular_damping: 0.6, linear_damping: 0.35 }
    }
}

/// Tunables for the throw. Dice enter as a loose handful from one end of the arena's longer side.
#[derive(Clone, Reflect)]
pub struct SpawnConfig {
    /// Horizontal speed at entry.
    pub speed: f32,
    /// Minimum horizontal-speed multiplier on `speed`.
    pub speed_min_factor: f32,
    /// Additional random range added to the speed multiplier.
    pub speed_jitter: f32,
    /// Initial downward velocity as a fraction of `speed`.
    pub vertical_velocity_fraction: f32,
    /// Forward spin at entry; 1.0 matches a die already rolling at `speed`.
    pub angular_speed_factor: f32,
}

impl Default for SpawnConfig {
    fn default() -> Self {
        Self {
            speed: 13.0,
            speed_min_factor: 0.9,
            speed_jitter: 0.2,
            vertical_velocity_fraction: 0.1,
            angular_speed_factor: 0.8,
        }
    }
}
