//! Dice clicks, played on every [`DiceImpact`].

use std::time::Duration;

use bevy::audio::Volume;
use bevy::prelude::*;
use rand::RngExt;
use rand::seq::IndexedRandom;

use crate::dice::DieKind;
use crate::sim::ImpactSurface;

use super::roller::DiceImpact;

/// Clicks of equal length, one after the other: first those on the table, then those on other dice.
const CLICKS: &[u8] = include_bytes!("../../assets/dice_clicks.wav");
const CLICK_LENGTH: Duration = Duration::from_millis(160);
const CLICKS_PER_SURFACE: u32 = 6;

/// Shortest pause between two clicks; closer ones blur into noise.
const MIN_GAP: Duration = Duration::from_millis(28);

/// A stretch of an audio file. Turn a handle into one with `into()` to play the whole file.
#[derive(Clone, Debug)]
pub struct SoundClip {
    pub source: Handle<AudioSource>,
    pub start: Duration,
    /// Plays to the end of the file if left out.
    pub length: Option<Duration>,
}

impl From<Handle<AudioSource>> for SoundClip {
    fn from(source: Handle<AudioSource>) -> Self {
        Self { source, start: Duration::ZERO, length: None }
    }
}

/// Clips and volume of the impact sounds. Swap in clips of your own, or set
/// `volume` to 0.0 to mute; an empty list silences that surface.
#[derive(Resource)]
pub struct DiceSounds {
    pub volume: f32,
    /// Dice on the table.
    pub table: Vec<SoundClip>,
    /// Dice on other dice and on the arena's walls.
    pub dice: Vec<SoundClip>,
}

impl FromWorld for DiceSounds {
    fn from_world(world: &mut World) -> Self {
        let source = world.resource_mut::<Assets<AudioSource>>().add(AudioSource { bytes: CLICKS.into() });
        let click =
            |index| SoundClip { source: source.clone(), start: CLICK_LENGTH * index, length: Some(CLICK_LENGTH) };
        Self {
            volume: 0.8,
            table: (0..CLICKS_PER_SURFACE).map(click).collect(),
            dice: (CLICKS_PER_SURFACE..CLICKS_PER_SURFACE * 2).map(click).collect(),
        }
    }
}

/// Plays the hardest impact of each moment, louder for harder hits and lower for bigger dice.
pub fn play_impacts(
    mut commands: Commands,
    mut impacts: MessageReader<DiceImpact>,
    sounds: Res<DiceSounds>,
    time: Res<Time<Real>>,
    mut last_played: Local<Option<Duration>>,
) {
    let Some(impact) = impacts.read().max_by(|left, right| left.strength.total_cmp(&right.strength)) else { return };
    let now = time.elapsed();
    if sounds.volume <= 0.0 || last_played.is_some_and(|last| now.saturating_sub(last) < MIN_GAP) {
        return;
    }
    let clips = match impact.surface {
        ImpactSurface::Table => &sounds.table,
        ImpactSurface::Dice => &sounds.dice,
    };
    let mut random = rand::rng();
    let Some(clip) = clips.choose(&mut random) else { return };
    *last_played = Some(now);
    // Soft hits are duller as well as quieter.
    let speed = pitch(impact.kind) * random.random_range(0.94..1.06) * (0.86 + 0.18 * impact.strength);
    let volume = Volume::Linear(sounds.volume * impact.strength.powf(1.2));
    let settings = PlaybackSettings {
        volume,
        speed,
        start_position: Some(clip.start),
        duration: clip.length,
        ..PlaybackSettings::DESPAWN
    };
    commands.spawn((AudioPlayer::new(clip.source.clone()), settings));
}

/// Playback speed that makes small dice tick and big ones knock.
fn pitch(kind: DieKind) -> f32 {
    match kind {
        DieKind::D4 => 1.16,
        DieKind::D6 | DieKind::D8 => 1.05,
        DieKind::D10 | DieKind::D100 => 1.0,
        DieKind::D12 | DieKind::D20 => 0.92,
    }
}

#[cfg(test)]
mod tests {
    use bevy::audio::Decodable;

    use super::*;

    #[test]
    fn the_file_holds_every_click_and_silence_between_them() {
        let samples: Vec<f32> = AudioSource { bytes: CLICKS.into() }.decoder().collect();
        let clicks = CLICKS_PER_SURFACE as usize * 2;
        assert_eq!(samples.len(), clicks * 44_100 * CLICK_LENGTH.as_millis() as usize / 1000);
        for click in samples.chunks(samples.len() / clicks) {
            assert!(click[..200].iter().any(|sample| sample.abs() > 0.3), "starts with a click");
            assert!(click[click.len() - 200..].iter().all(|sample| sample.abs() < 0.01), "ends quietly");
        }
    }
}
