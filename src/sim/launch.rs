//! Starting positions, spin, and speed of a thrown handful.

use std::f32::consts::TAU;

use bevy::math::{Quat, Vec3};
use rand::{RngExt, rngs::StdRng};

use super::SimulationArena;

/// Initial state of one thrown die.
pub struct Launch {
    pub position: Vec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub spin: Vec3,
}

/// Lines `count` dice up at one end of the arena as a loose handful, already rolling toward the middle.
pub fn launches(arena: &SimulationArena, count: usize, radius: f32, random: &mut StdRng) -> Vec<Launch> {
    let spawn = &arena.spawn;
    let half = arena.size * 0.5;
    let (along, across, half_along, half_across) = if arena.size.x >= arena.size.z {
        (Vec3::X, Vec3::Z, half.x, half.z)
    } else {
        (Vec3::Z, Vec3::X, half.z, half.x)
    };
    let forward = if random.random_bool(0.5) { along } else { -along };
    let spacing = radius * 2.1;
    let edge = radius * 1.02;
    let fit = |span: f32| (((span - radius * 2.05) / spacing).floor() as usize) + 1;
    let columns = ((count as f32 * 0.8).sqrt().ceil() as usize).min(fit(half_across * 2.0));
    let rows = count.div_ceil(columns).min(fit(half_along));
    let height = (radius * 2.7).min(arena.size.y - radius);
    (0..count)
        .map(|idx| {
            let (line, col) = (idx / columns, idx % columns);
            let (layer, row) = (line / rows, line % rows);
            let in_row = columns.min(count - line * columns);
            let middle = (in_row - 1) as f32 * 0.5;
            // A lone die may start anywhere along the edge; a full row only jitters.
            let free = (half_across - edge - middle * spacing).max(0.0);
            let reach = free.min(if in_row == 1 { half_across } else { radius * 0.04 });
            let offset = (col as f32 - middle) * spacing + random.random_range(-1.0..=1.0) * reach;
            let start = -half_along + edge + row as f32 * spacing;
            let lift = height + layer as f32 * spacing;
            // Aim past the middle and a little apart so that the handful spreads.
            let aim = offset * 0.4 + random.random_range(-0.25..=0.25) * half_across;
            let heading = (forward * (half_along * 0.3 - start) + across * (aim - offset)).normalize();
            let speed = spawn.speed * (spawn.speed_min_factor + random.random_range(0.0..=1.0) * spawn.speed_jitter);
            let rolling = Vec3::Y.cross(heading) * speed / radius;
            Launch {
                position: arena.center + forward * start + across * offset + Vec3::Y * lift,
                rotation: random_rotation(random),
                velocity: heading * speed + Vec3::NEG_Y * spawn.speed * spawn.vertical_velocity_fraction,
                spin: (rolling + random_unit(random) * speed / radius * 0.5) * spawn.angular_speed_factor,
            }
        })
        .collect()
}

fn random_rotation(random: &mut StdRng) -> Quat {
    Quat::from_axis_angle(random_unit(random), random.random_range(0.0..TAU))
}

/// Uniformly distributed direction.
pub fn random_unit(random: &mut StdRng) -> Vec3 {
    let angle = random.random_range(0.0..TAU);
    let height: f32 = random.random_range(-1.0..1.0);
    let width = (1.0 - height * height).sqrt();
    Vec3::new(width * angle.cos(), height, width * angle.sin())
}
