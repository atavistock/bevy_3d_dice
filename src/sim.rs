//! Headless physics recording, face orientations, and geometry-preserving result corrections.

mod config;
mod launch;
mod orientations;
mod precompute;
mod recording;
mod symmetry;

pub use config::{DicePhysicsConfig, MAX_DICE_PER_ROLL, SimulationArena, SpawnConfig};
pub use orientations::{DiceOrientations, Face, load_orientations, load_orientations_from_bytes};
pub use precompute::{SimulationError, SimulationInput, simulate_throw};
pub use recording::{ImpactSurface, RecordedImpact, RecordedThrow};
pub use symmetry::{FaceSymmetries, SymmetryError};
