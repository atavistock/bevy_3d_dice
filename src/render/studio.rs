//! A small photo studio around each arena: soft boxes for glossy dice to reflect.

use std::f32::consts::TAU;

use bevy::asset::RenderAssetUsages;
use bevy::light::{EnvironmentMapLight, LightProbe, ParallaxCorrection};
use bevy::math::FloatExt;
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};

use half::f16;
use itertools::Itertools;

use super::arena::DiceArena;

const DIFFUSE_SIZE: u32 = 8;
const DIFFUSE_SAMPLES: u32 = 128;
const SPECULAR_SIZE: u32 = 64;
const SPECULAR_SAMPLES: u32 = 192;
/// Luminance, in cd/m^2, of a studio surface with a radiance of 1.
const INTENSITY: f32 = 340.0;
/// Gap above the arena floor that keeps the probe from tinting the host's table.
const FLOOR_CLEARANCE: f32 = 0.02;

/// Filtered studio cubemaps, shared by every arena.
#[derive(Resource)]
pub struct StudioMaps {
    diffuse: Handle<Image>,
    specular: Handle<Image>,
}

impl FromWorld for StudioMaps {
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let mips = SPECULAR_SIZE.ilog2() + 1;
        Self {
            diffuse: images.add(cubemap(DIFFUSE_SIZE, 1, |normal, _| matte_light(normal))),
            // Each mip is a rougher surface than the one before.
            specular: images.add(cubemap(SPECULAR_SIZE, mips, |direction, mip| {
                glossy_light(direction, mip as f32 / (mips - 1) as f32)
            })),
        }
    }
}

impl StudioMaps {
    /// Probe that lights whatever stands inside the arena, but not its floor.
    pub fn probe(&self, arena: &DiceArena) -> impl Bundle {
        let height = arena.size.y - FLOOR_CLEARANCE;
        (
            LightProbe { falloff: Vec3::ZERO },
            EnvironmentMapLight {
                diffuse_map: self.diffuse.clone(),
                specular_map: self.specular.clone(),
                intensity: INTENSITY,
                ..default()
            },
            ParallaxCorrection::None,
            Transform::from_translation(arena.center + Vec3::Y * (FLOOR_CLEARANCE + height * 0.5))
                .with_scale(arena.size.with_y(height)),
        )
    }
}

/// Light arriving from `direction`: a neutral room, a large key box above, and two strips.
fn radiance(direction: Vec3) -> Vec3 {
    let room = Vec3::new(0.09, 0.09, 0.1).lerp(Vec3::splat(0.6), direction.y.smoothstep(-0.5, 1.0));
    let key = soft_box(direction, Vec3::new(0.35, 1.0, 0.25), Vec2::new(0.3, 0.2), 0.08);
    let side = soft_box(direction, Vec3::new(-1.0, 0.45, 0.15), Vec2::new(0.6, 0.07), 0.05);
    let back = soft_box(direction, Vec3::new(0.2, 0.4, -1.0), Vec2::new(0.8, 0.07), 0.05);
    room + Vec3::new(1.0, 0.97, 0.92) * key * 16.0
        + Vec3::new(0.88, 0.94, 1.0) * side * 7.0
        + Vec3::new(1.0, 0.99, 0.97) * back * 7.0
}

/// Coverage of a rectangular light facing the studio's center, with a soft border.
fn soft_box(direction: Vec3, toward: Vec3, half_size: Vec2, border: f32) -> f32 {
    let axis = toward.normalize();
    let depth = direction.dot(axis);
    if depth <= 0.05 {
        return 0.0;
    }
    let right = axis.cross(if axis.y.abs() > 0.9 { Vec3::Z } else { Vec3::Y }).normalize();
    let up = right.cross(axis);
    let edge = |offset: f32, half: f32| 1.0 - (offset / depth).abs().smoothstep(half - border, half + border);
    edge(direction.dot(right), half_size.x) * edge(direction.dot(up), half_size.y)
}

/// Light a matte surface facing `normal` scatters back.
fn matte_light(normal: Vec3) -> Vec3 {
    let directions = lobe(normal, DIFFUSE_SAMPLES, |share| (1.0 - share).sqrt());
    directions.map(radiance).sum::<Vec3>() / DIFFUSE_SAMPLES as f32
}

/// Light a glossy surface reflects toward `direction`, seen head on (GGX importance sampling).
fn glossy_light(direction: Vec3, roughness: f32) -> Vec3 {
    if roughness == 0.0 {
        return radiance(direction);
    }
    let spread = roughness.powi(4) - 1.0;
    let mut light = Vec3::ZERO;
    let mut total_weight = 0.0;
    for facet in lobe(direction, SPECULAR_SAMPLES, |share| ((1.0 - share) / (1.0 + spread * share)).sqrt()) {
        let incoming = -direction.reflect(facet);
        let weight = direction.dot(incoming).max(0.0);
        light += radiance(incoming) * weight;
        total_weight += weight;
    }
    light / total_weight
}

/// Directions spread evenly around `axis`. `cosine` gives the height of a direction above the
/// surface, given which share of all directions lies closer to the axis.
fn lobe(axis: Vec3, count: u32, cosine: impl Fn(f32) -> f32) -> impl Iterator<Item = Vec3> {
    let (tangent, bitangent) = axis.any_orthonormal_pair();
    (0..count).map(move |index| {
        let angle = TAU * (index as f32 + 0.5) / count as f32;
        // Reversed bits visit the heights in a well spread order.
        let height = cosine(index.reverse_bits() as f32 / u32::MAX as f32);
        let width = (1.0 - height * height).max(0.0).sqrt();
        tangent * width * angle.cos() + bitangent * width * angle.sin() + axis * height
    })
}

/// Bakes a cubemap whose texels are `shade(world direction, mip)`.
fn cubemap(size: u32, mips: u32, shade: impl Fn(Vec3, u32) -> Vec3) -> Image {
    let mut data = Vec::new();
    for (face, mip) in (0..6).cartesian_product(0..mips) {
        let side = size >> mip;
        for (row, col) in (0..side).cartesian_product(0..side) {
            let position = (Vec2::new(col as f32, row as f32) + 0.5) / side as f32 * 2.0 - 1.0;
            for channel in shade(face_direction(face, position), mip).extend(1.0).to_array() {
                data.extend(f16::from_f32(channel).to_le_bytes());
            }
        }
    }
    let extent = Extent3d { width: size, height: size, depth_or_array_layers: 6 };
    let mut image =
        Image::new_uninit(extent, TextureDimension::D2, TextureFormat::Rgba16Float, RenderAssetUsages::RENDER_WORLD);
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = mips;
    image.texture_view_descriptor =
        Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::Cube), ..default() });
    image
}

/// World direction of a point on a cubemap face; faces are ordered +X, -X, +Y, -Y, +Z, -Z.
fn face_direction(face: u32, Vec2 { x: u, y: v }: Vec2) -> Vec3 {
    let direction = match face {
        0 => Vec3::new(1.0, -v, -u),
        1 => Vec3::new(-1.0, -v, u),
        2 => Vec3::new(u, 1.0, v),
        3 => Vec3::new(u, -1.0, -v),
        4 => Vec3::new(u, -v, 1.0),
        _ => Vec3::new(-u, -v, -1.0),
    };
    // Cubemaps are left-handed, the world is not.
    direction.with_z(-direction.z).normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_is_brightest_above() {
        let diffuse = |normal| matte_light(normal).element_sum();
        assert!(diffuse(Vec3::Y) > diffuse(Vec3::X) && diffuse(Vec3::X) > diffuse(Vec3::NEG_Y));
    }
}
