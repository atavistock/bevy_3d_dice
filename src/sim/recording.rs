//! Packed recording of one throw, with interpolated playback.

use bevy::prelude::*;

use crate::dice::DieKind;

/// Physics steps per second, all of them recorded so that bounces stay crisp.
pub const STEPS_PER_SECOND: usize = 120;
pub const STEP_SECONDS: f32 = 1.0 / STEPS_PER_SECOND as f32;

/// What a die struck.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Reflect)]
pub enum ImpactSurface {
    Table,
    /// Another die, or a wall of the arena.
    Dice,
}

/// One audible hit during a throw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordedImpact {
    /// Seconds since the start of the throw.
    pub time: f32,
    pub body: usize,
    /// From just audible near 0.0 to the hardest hits at 1.0.
    pub strength: f32,
    pub surface: ImpactSurface,
}

/// Poses of every die at every step, frame by frame.
pub struct RecordedThrow {
    pub kinds: Vec<DieKind>,
    /// Hits in order of time.
    pub impacts: Box<[RecordedImpact]>,
    pub positions: Box<[Vec3]>,
    pub rotations: Box<[Quat]>,
}

impl RecordedThrow {
    pub fn frame_count(&self) -> usize {
        self.positions.len().min(self.rotations.len()).checked_div(self.kinds.len()).unwrap_or(0)
    }

    /// Length in seconds.
    pub fn duration(&self) -> f32 {
        self.frame_count().saturating_sub(1) as f32 * STEP_SECONDS
    }

    /// Pose of die `body` after `elapsed` seconds, held at both ends of the recording.
    pub fn pose(&self, body: usize, elapsed: f32) -> Option<(Vec3, Quat)> {
        let last = self.frame_count().checked_sub(1)?;
        if body >= self.kinds.len() || !elapsed.is_finite() {
            return None;
        }
        let sample = (elapsed.max(0.0) * STEPS_PER_SECOND as f32).min(last as f32);
        let [from, to] =
            [sample as usize, (sample as usize + 1).min(last)].map(|frame| frame * self.kinds.len() + body);
        let fraction = sample.fract();
        Some((
            self.positions[from].lerp(self.positions[to], fraction),
            self.rotations[from].slerp(self.rotations[to], fraction),
        ))
    }

    pub fn final_rotation(&self, body: usize) -> Option<Quat> {
        self.pose(body, self.duration()).map(|(_, rotation)| rotation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording(kinds: Vec<DieKind>, positions: Vec<Vec3>, rotations: Vec<Quat>) -> RecordedThrow {
        RecordedThrow { kinds, impacts: Box::default(), positions: positions.into(), rotations: rotations.into() }
    }

    #[test]
    fn playback_interpolates_and_clamps_endpoints() {
        let recording = recording(
            vec![DieKind::D6],
            vec![Vec3::ZERO, Vec3::X * 2.0],
            vec![Quat::IDENTITY, Quat::from_rotation_y(1.0)],
        );
        assert_eq!(recording.frame_count(), 2);
        assert_eq!(recording.duration(), STEP_SECONDS);
        let (position, rotation) = recording.pose(0, STEP_SECONDS / 2.0).expect("interpolated pose");
        assert_eq!(position, Vec3::X);
        assert!(rotation.angle_between(Quat::from_rotation_y(0.5)) < 0.001);
        assert_eq!(recording.pose(0, -1.0).expect("initial pose").0, Vec3::ZERO);
        assert_eq!(recording.pose(0, 100.0).expect("final pose").0, Vec3::X * 2.0);
        assert!(recording.pose(1, 0.0).is_none());
        assert!(recording.pose(0, f32::NAN).is_none());
    }

    #[test]
    fn packed_frames_preserve_body_order() {
        let positions = [0.0, 10.0, 2.0, 14.0].map(|x| Vec3::X * x).to_vec();
        let recording = recording(vec![DieKind::D6, DieKind::D20], positions, vec![Quat::IDENTITY; 4]);
        assert_eq!(recording.frame_count(), 2);
        assert_eq!(recording.pose(0, STEP_SECONDS / 2.0).expect("first body").0.x, 1.0);
        assert_eq!(recording.pose(1, STEP_SECONDS / 2.0).expect("second body").0.x, 12.0);
    }

    #[test]
    fn empty_recordings_have_no_poses() {
        let recording = recording(vec![], vec![], vec![]);
        assert_eq!((recording.frame_count(), recording.duration()), (0, 0.0));
        assert!(recording.pose(0, 0.0).is_none());
    }
}
