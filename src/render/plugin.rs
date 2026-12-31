//! Recorded dice playback, background precomputation, and arena lighting.

#[cfg(feature = "template")]
use std::path::{Path, PathBuf};

use bevy::prelude::*;

use super::arena::{DefaultArena, DiceArena, spawn_arena_lights};
use super::cache::{PrecomputeCache, queue_cached_rolls, update_precompute_cache};
use super::cached_roll::{PrecomputeRequest, RollFailed, RollRequest};
use super::diceset::{Diceset, load_diceset_handles};
#[cfg(feature = "template")]
use super::diceset::{TEMPLATE_BYTES, TEMPLATE_FILE};
use super::look::DiceLook;
use super::look_file::DiceLooks;
use super::paint::{DiceTemplates, paint_looks, prepare_templates, request_looks};
use super::rng::{DiceRng, DiceSimulationRng};
use super::roller::{DiceImpact, NextRollId, RollComplete};
#[cfg(feature = "sounds")]
use super::sounds::{DiceSounds, play_impacts};
use super::spawn::{SpawnedDie, despawn_orphaned_dice};

/// Adds cached roll playback and arena lighting, optionally spawning a default arena.
pub struct DicePlugin {
    /// Simulation gravity along Y in m/s^2; `None` defaults to `-60.0`.
    pub gravity: Option<f32>,
    /// Auto-spawn a [`DiceArena`] + [`DefaultArena`] when a built-in diceset
    /// feature is enabled. Set `false` when supplying your own arena.
    pub spawn_default_arena: bool,
    /// Colors and finish of the default arena's dice.
    pub look: DiceLook,
    /// Surround each arena with soft boxes for the dice to reflect. Affects
    /// everything inside the arena's box; needs reflection probe support.
    pub studio: bool,
    /// Default render layer for spawned dice and their overhead light.
    /// Defaults to `0` (shares the host scene). Set higher (e.g. `1`) and
    /// add that layer to your camera to isolate dice lighting.
    pub render_layer: u8,
}

impl Default for DicePlugin {
    fn default() -> Self {
        Self { gravity: None, spawn_default_arena: true, look: default_look(), studio: true, render_layer: 0 }
    }
}

/// Built-in look named by the first enabled diceset feature.
fn default_look() -> DiceLook {
    let name = match () {
        _ if cfg!(feature = "plain_white") => "plain_white",
        _ if cfg!(feature = "halloween") => "halloween",
        _ if cfg!(feature = "metal") => "metal",
        _ if cfg!(feature = "clear_orange") => "clear_orange",
        _ => "plain_white",
    };
    DiceLooks::built_in().get(name).expect("every diceset feature has a built-in look")
}

/// Default background simulation gravity along Y.
const DEFAULT_GRAVITY: f32 = -60.0;

/// Gravity used only by background dice simulations.
#[derive(Resource, Clone, Copy, Reflect)]
#[reflect(Resource)]
pub struct DiceSimulationGravity {
    pub acceleration: Vec3,
}

impl Default for DiceSimulationGravity {
    fn default() -> Self {
        Self { acceleration: Vec3::new(0.0, DEFAULT_GRAVITY, 0.0) }
    }
}

/// Lighting settings from [`DicePlugin`] for arenas that have none of their own.
#[derive(Resource, Clone, Copy)]
pub struct ArenaDefaults {
    pub render_layer: u8,
    pub studio: bool,
}

impl Plugin for DicePlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "template")]
        register_template(app);

        app.init_resource::<DiceSimulationGravity>();
        if let Some(gravity) = self.gravity {
            app.insert_resource(DiceSimulationGravity { acceleration: Vec3::new(0.0, gravity, 0.0) });
        }
        app.init_resource::<PrecomputeCache>()
            .init_resource::<NextRollId>()
            .init_resource::<DiceTemplates>()
            .init_resource::<DiceRng>()
            .init_resource::<DiceSimulationRng>()
            .insert_resource(ArenaDefaults { render_layer: self.render_layer, studio: self.studio })
            .add_message::<RollRequest>()
            .add_message::<RollComplete>()
            .add_message::<PrecomputeRequest>()
            .add_message::<RollFailed>()
            .add_message::<DiceImpact>()
            // Registers the types of their fields as well.
            .register_type::<DiceArena>()
            .register_type::<DefaultArena>()
            .register_type::<DiceSimulationGravity>()
            .register_type::<Diceset>()
            .register_type::<SpawnedDie>()
            .register_type::<RollRequest>()
            .register_type::<RollComplete>()
            .register_type::<DiceImpact>()
            .add_systems(
                Update,
                (
                    spawn_arena_lights,
                    (
                        load_diceset_handles,
                        request_looks,
                        prepare_templates,
                        paint_looks,
                        queue_cached_rolls,
                        update_precompute_cache,
                    )
                        .chain(),
                    despawn_orphaned_dice,
                ),
            );

        #[cfg(feature = "sounds")]
        if app.is_plugin_added::<bevy::audio::AudioPlugin>() {
            app.init_resource::<DiceSounds>().add_systems(PostUpdate, play_impacts);
        }

        #[cfg(feature = "template")]
        if self.spawn_default_arena {
            let look = self.look;
            app.add_systems(Startup, move |mut commands: Commands| {
                let diceset = commands.spawn(Diceset::new(look)).id();
                commands.spawn((DiceArena::default().diceset(diceset), DefaultArena));
            });
        }
    }
}

/// Registers the template gltf with Bevy's embedded asset source.
#[cfg(feature = "template")]
fn register_template(app: &mut App) {
    use bevy::asset::io::embedded::EmbeddedAssetRegistry;
    let embedded = app.world().get_resource::<EmbeddedAssetRegistry>().expect(
        "DicePlugin requires bevy::asset::AssetPlugin (provided by DefaultPlugins). \
             Add DefaultPlugins before DicePlugin.",
    );
    embedded.insert_asset(PathBuf::new(), Path::new(TEMPLATE_FILE), TEMPLATE_BYTES);
}

#[cfg(test)]
mod tests {
    use avian3d::prelude::{Collider, Gravity, PhysicsSchedulePlugin, RigidBody};
    use bevy::asset::AssetPlugin;

    use super::*;
    use crate::dice::{DiceRoll, DiceTerm, DieKind, Options, RollOutcome, RolledDie};
    use crate::sim::{DicePhysicsConfig, SpawnConfig};

    fn app_with_assets() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        app
    }

    #[test]
    fn presentation_does_not_install_host_physics() {
        let mut app = app_with_assets();
        app.add_plugins(DicePlugin { spawn_default_arena: false, ..default() });
        assert!(!app.is_plugin_added::<PhysicsSchedulePlugin>());
        assert!(!app.world().contains_resource::<Gravity>());
        assert_eq!(app.world().resource::<DiceSimulationGravity>().acceleration, Vec3::new(0.0, DEFAULT_GRAVITY, 0.0));
    }

    #[test]
    fn field_types_are_registered_for_reflection() {
        use std::any::TypeId;
        let mut app = app_with_assets();
        app.add_plugins(DicePlugin { spawn_default_arena: false, ..default() });
        let registry = app.world().resource::<AppTypeRegistry>().read();
        for id in [
            TypeId::of::<DicePhysicsConfig>(),
            TypeId::of::<SpawnConfig>(),
            TypeId::of::<DiceLook>(),
            TypeId::of::<DieKind>(),
            TypeId::of::<Options>(),
            TypeId::of::<DiceTerm>(),
            TypeId::of::<DiceRoll>(),
            TypeId::of::<RolledDie>(),
            TypeId::of::<RollOutcome>(),
        ] {
            assert!(registry.contains(id), "{id:?} is missing");
        }
    }

    #[test]
    fn simulation_gravity_is_independent_of_host_gravity() {
        let mut app = app_with_assets();
        let host_gravity = Vec3::new(1.0, -9.81, 2.0);
        app.insert_resource(Gravity(host_gravity));
        app.add_plugins(DicePlugin { gravity: Some(-15.0), spawn_default_arena: false, ..default() });
        assert_eq!(app.world().resource::<Gravity>().0, host_gravity);
        assert_eq!(app.world().resource::<DiceSimulationGravity>().acceleration, Vec3::new(0.0, -15.0, 0.0));
        assert!(!app.is_plugin_added::<PhysicsSchedulePlugin>());
    }

    #[test]
    fn arenas_spawn_lighting_without_host_colliders() {
        let mut world = World::new();
        world.insert_resource(ArenaDefaults { render_layer: 0, studio: false });
        let arena = world.spawn(DiceArena::default()).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(spawn_arena_lights);
        schedule.run(&mut world);
        assert_eq!(world.query::<&DirectionalLight>().iter(&world).count(), 1);
        assert_eq!(world.query::<&Collider>().iter(&world).count(), 0);
        assert_eq!(world.query::<&RigidBody>().iter(&world).count(), 0);
        assert!(world.get::<Transform>(arena).is_some());
    }
}
