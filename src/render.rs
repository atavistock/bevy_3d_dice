//! Dice arenas, asset loading, roll requests, and trajectory playback.

mod arena;
mod cache;
mod cache_assets;
mod cached_roll;
mod diceset;
mod look;
mod look_file;
mod paint;
mod playback;
mod plugin;
mod rng;
mod roller;
#[cfg(feature = "sounds")]
mod sounds;
mod spawn;
mod studio;

pub use arena::{DefaultArena, DiceArena};
pub use cache::{PRECOMPUTE_QUEUE_DEPTH, PrecomputeCache};
pub use cached_roll::{OutcomeError, PrecomputeRequest, RollFailed, RollFailure, RollRequest};
pub use diceset::Diceset;
pub use look::DiceLook;
pub use look_file::{DiceLooks, LookFileError};
pub use plugin::{DicePlugin, DiceSimulationGravity};
pub use rng::{DiceRng, DiceSimulationRng};
pub use roller::{DiceImpact, DiceRoller, NoDefaultArena, RollComplete, RollError};
#[cfg(feature = "sounds")]
pub use sounds::{DiceSounds, SoundClip};
pub use spawn::SpawnedDie;
