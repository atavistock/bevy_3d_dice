//! Paints [`DiceLook`]s onto template dicesets in the background.

use std::sync::Arc;

use bevy::asset::{LoadState, RenderAssetUsages};
use bevy::image::{ImageSampler, ImageSamplerDescriptor};
use bevy::math::FloatExt;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, Face as CullFace, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, futures::check_ready};
use itertools::Itertools;

use super::diceset::Diceset;
use super::look::DiceLook;

/// Distance, in mesh units, that a template stores as full green.
const EDGE_DISTANCE_RANGE: f32 = 0.25;
/// Width of the blend between an edge band and the face, about one texel.
const EDGE_SOFTNESS: f32 = 0.006;
const EDGE_ROUGHNESS: f32 = 0.26;

impl DiceLook {
    /// Share of the edge band at a template's edge distance.
    fn edge_share(&self, distance: u8) -> f32 {
        if self.edges.is_none() {
            return 0.0;
        }
        let distance = distance as f32 / 255.0 * EDGE_DISTANCE_RANGE;
        ((self.edge_width - distance) / EDGE_SOFTNESS + 0.5).clamp(0.0, 1.0)
    }

    /// Colors by ink coverage and edge distance, blended in linear light.
    fn colors(&self) -> TexelTable {
        let (body, ink) = (self.body.to_linear(), self.ink.to_linear());
        let edges = self.edges.unwrap_or(self.body).to_linear();
        TexelTable::new(|coverage, distance| {
            let surface = body.mix(&edges, self.edge_share(distance));
            Srgba::from(surface.mix(&ink, coverage as f32 / 255.0)).to_u8_array()
        })
    }

    /// Roughness in green and metalness in blue; only needed when the edges differ from the body.
    fn finishes(&self) -> Option<TexelTable> {
        self.edges?;
        Some(TexelTable::new(|coverage, distance| {
            let share = self.edge_share(distance) * (1.0 - coverage as f32 / 255.0);
            let finish = [self.roughness.lerp(EDGE_ROUGHNESS, share), self.metallic.lerp(1.0, share)];
            let [roughness, metallic] = finish.map(|value| (value * 255.0).round() as u8);
            [255, roughness, metallic, 255]
        }))
    }

    fn material(&self, paint: Paint<Handle<Image>>, normal: Handle<Image>) -> StandardMaterial {
        let translucent = self.body.alpha() < 1.0;
        // A finish texture multiplies the factors, so it takes over completely.
        let (roughness, metallic) = if paint.finish.is_some() { (1.0, 1.0) } else { (self.roughness, self.metallic) };
        StandardMaterial {
            base_color_texture: Some(paint.color),
            metallic_roughness_texture: paint.finish,
            normal_map_texture: Some(normal),
            perceptual_roughness: roughness,
            metallic,
            alpha_mode: if translucent { AlphaMode::Blend } else { AlphaMode::Opaque },
            double_sided: translucent,
            cull_mode: if translucent { None } else { Some(CullFace::Back) },
            ..default()
        }
    }
}

/// Output texel for every pair of ink coverage and edge distance.
struct TexelTable {
    texels: Vec<[u8; 4]>,
}

impl TexelTable {
    fn new(texel: impl Fn(u8, u8) -> [u8; 4]) -> Self {
        Self { texels: (0..=u16::MAX).map(|pair| texel((pair >> 8) as u8, pair as u8)).collect() }
    }

    fn texel(&self, [coverage, distance]: [u8; 2]) -> [u8; 4] {
        self.texels[usize::from(coverage) << 8 | usize::from(distance)]
    }
}

/// Textures of one painted die.
struct Paint<T> {
    color: T,
    finish: Option<T>,
}

/// Pixels of a texture, row by row.
struct Texels<const CHANNELS: usize> {
    size: UVec2,
    values: Vec<[u8; CHANNELS]>,
}

impl<const CHANNELS: usize> Texels<CHANNELS> {
    /// The first channels of an eight-bit RGBA image.
    fn of(image: &Image) -> Option<Self> {
        let (pixels, _) = image.data.as_ref()?.as_chunks::<4>();
        let values = pixels.iter().map(|pixel| std::array::from_fn(|channel| pixel[channel])).collect();
        Some(Self { size: image.size(), values })
    }

    /// Half as large, joining each group of four pixels with `average`.
    fn halved(&self, average: impl Fn([[u8; CHANNELS]; 4]) -> [u8; CHANNELS]) -> Self {
        let size = (self.size / 2).max(UVec2::ONE);
        let at = |pixel: UVec2| {
            let UVec2 { x, y } = pixel.min(self.size - 1);
            self.values[(y * self.size.x + x) as usize]
        };
        let values = (0..size.y).cartesian_product(0..size.x).map(|(y, x)| {
            let corner = UVec2::new(x, y) * 2;
            average([UVec2::ZERO, UVec2::X, UVec2::Y, UVec2::ONE].map(|offset| at(corner + offset)))
        });
        Self { size, values: values.collect() }
    }
}

/// A texture at every size from full down to a single pixel, so that distant dice do not shimmer.
struct MipChain<const CHANNELS: usize> {
    levels: Vec<Texels<CHANNELS>>,
}

impl<const CHANNELS: usize> MipChain<CHANNELS> {
    fn new(full: Texels<CHANNELS>, average: impl Fn([[u8; CHANNELS]; 4]) -> [u8; CHANNELS]) -> Self {
        let mut levels = vec![full];
        while let Some(smallest) = levels.last()
            && smallest.size.max_element() > 1
        {
            levels.push(smallest.halved(&average));
        }
        Self { levels }
    }

    fn image(&self, format: TextureFormat, color: impl Fn([u8; CHANNELS]) -> [u8; 4]) -> Image {
        let UVec2 { x: width, y: height } = self.levels[0].size;
        let extent = Extent3d { width, height, depth_or_array_layers: 1 };
        let mut image = Image::new_uninit(extent, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
        image.data = Some(self.levels.iter().flat_map(|level| &level.values).flat_map(|value| color(*value)).collect());
        image.texture_descriptor.mip_level_count = self.levels.len() as u32;
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            anisotropy_clamp: 8,
            ..ImageSamplerDescriptor::linear()
        });
        image
    }
}

/// Average of unit vectors stored as unsigned bytes.
fn average_normal(texels: [[u8; 3]; 4]) -> [u8; 3] {
    let sum: Vec3 = texels.iter().map(|texel| Vec3::from(texel.map(|value| value as f32 / 127.5 - 1.0))).sum();
    sum.normalize_or(Vec3::Z).to_array().map(|value| ((value + 1.0) * 127.5).round() as u8)
}

fn average_mask(texels: [[u8; 2]; 4]) -> [u8; 2] {
    std::array::from_fn(|channel| ((texels.iter().map(|texel| u32::from(texel[channel])).sum::<u32>() + 2) / 4) as u8)
}

/// Ink coverage with edge distance, and groove normals, of a template, shared by every look painted from it.
struct Template {
    masks: Vec<Arc<MipChain<2>>>,
    normals: Vec<Handle<Image>>,
}

enum TemplateState {
    /// The gltf's own materials, held until their textures have arrived.
    Loading(Vec<Handle<StandardMaterial>>),
    Preparing(Task<(Vec<MipChain<2>>, Vec<Image>)>),
    Ready(Template),
}

/// Templates by asset path, prepared once per app.
#[derive(Resource, Default)]
pub struct DiceTemplates {
    by_path: HashMap<String, TemplateState>,
}

/// Paint job that turns a template into the textures of one look.
#[derive(Component)]
pub struct LookPainting {
    look: DiceLook,
    path: String,
    stage: PaintStage,
}

enum PaintStage {
    /// Held back until the template is ready.
    Queued,
    Running(Task<Vec<Paint<Image>>>),
    Done,
}

/// Requests a paint job whenever a diceset's look or template changes.
pub fn request_looks(
    mut commands: Commands,
    mut templates: ResMut<DiceTemplates>,
    dicesets: Query<(Entity, &Diceset, Option<&LookPainting>), Changed<Diceset>>,
    asset_server: Res<AssetServer>,
) {
    for (entity, diceset, painting) in dicesets.iter() {
        let Some(look) = diceset.look else { continue };
        if painting.is_some_and(|painting| painting.look == look && painting.path == diceset.asset_path) {
            continue;
        }
        let path = diceset.asset_path.clone();
        templates
            .by_path
            .entry(path.clone())
            .or_insert_with(|| TemplateState::Loading(diceset.gltf_materials(&asset_server)));
        commands.entity(entity).insert(LookPainting { look, path, stage: PaintStage::Queued });
    }
}

/// Decodes freshly loaded templates into mask and normal mip chains.
pub fn prepare_templates(
    mut templates: ResMut<DiceTemplates>,
    mut images: ResMut<Assets<Image>>,
    materials: Res<Assets<StandardMaterial>>,
    asset_server: Res<AssetServer>,
) {
    for (path, state) in templates.by_path.iter_mut() {
        match state {
            TemplateState::Loading(handles) => {
                if handles.iter().any(|handle| matches!(asset_server.load_state(handle), LoadState::Failed(_))) {
                    continue;
                }
                let Some(layers) = template_layers(handles, &materials, &images) else { continue };
                debug!("preparing dice template {path}");
                *state = TemplateState::Preparing(AsyncComputeTaskPool::get().spawn(async move {
                    layers
                        .into_iter()
                        .map(|(mask, normal)| {
                            let normals = MipChain::new(normal, average_normal);
                            let normals = normals.image(TextureFormat::Rgba8Unorm, |[x, y, z]| [x, y, z, 255]);
                            (MipChain::new(mask, average_mask), normals)
                        })
                        .unzip()
                }));
            }
            TemplateState::Preparing(task) => {
                let Some((masks, normals)) = check_ready(task) else { continue };
                *state = TemplateState::Ready(Template {
                    masks: masks.into_iter().map(Arc::new).collect(),
                    normals: normals.into_iter().map(|image| images.add(image)).collect(),
                });
            }
            TemplateState::Ready(_) => {}
        }
    }
}

/// Mask and normal texels per material, or `None` until all of them have loaded.
fn template_layers(
    handles: &[Handle<StandardMaterial>],
    materials: &Assets<StandardMaterial>,
    images: &Assets<Image>,
) -> Option<Vec<(Texels<2>, Texels<3>)>> {
    handles
        .iter()
        .map(|handle| {
            let material = materials.get(handle)?;
            let mask = images.get(material.base_color_texture.as_ref()?)?;
            let normal = images.get(material.normal_map_texture.as_ref()?)?;
            Some((Texels::of(mask)?, Texels::of(normal)?))
        })
        .collect()
}

/// Runs paint jobs and swaps their materials in, recoloring dice already on the table.
pub fn paint_looks(
    mut dicesets: Query<(&Diceset, &mut LookPainting)>,
    templates: Res<DiceTemplates>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (diceset, mut painting) in dicesets.iter_mut() {
        let Some(TemplateState::Ready(template)) = templates.by_path.get(&painting.path) else { continue };
        let Some(handles) = diceset.handles() else { continue };
        let paints = match &mut painting.stage {
            PaintStage::Queued => {
                let masks = template.masks.clone();
                let look = painting.look;
                painting.stage = PaintStage::Running(AsyncComputeTaskPool::get().spawn(async move {
                    let (colors, finishes) = (look.colors(), look.finishes());
                    let paint = |mask: &Arc<MipChain<2>>| Paint {
                        color: mask.image(TextureFormat::Rgba8UnormSrgb, |texel| colors.texel(texel)),
                        finish: finishes
                            .as_ref()
                            .map(|finishes| mask.image(TextureFormat::Rgba8Unorm, |texel| finishes.texel(texel))),
                    };
                    masks.iter().map(paint).collect()
                }));
                continue;
            }
            PaintStage::Running(task) => match check_ready(task) {
                Some(paints) => paints,
                None => continue,
            },
            PaintStage::Done => continue,
        };
        painting.stage = PaintStage::Done;
        for (index, (paint, normal)) in paints.into_iter().zip(&template.normals).enumerate() {
            let paint = Paint { color: images.add(paint.color), finish: paint.finish.map(|finish| images.add(finish)) };
            let material = painting.look.material(paint, normal.clone());
            if let Err(err) = materials.insert(handles.material(index).id(), material) {
                warn!("could not paint dice: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_covers_edges_and_edges_cover_the_body() {
        let look = DiceLook::new(Color::BLACK, Color::WHITE).edges(Srgba::RED);
        let colors = look.colors();
        assert_eq!(colors.texel([0, 0]), [255, 0, 0, 255]);
        assert_eq!(colors.texel([255, 0]), [255; 4]);
        assert_eq!(colors.texel([0, 255]), [0, 0, 0, 255]);
        let finishes = look.finishes().expect("edges need a finish texture");
        assert_eq!(finishes.texel([0, 0])[2], 255);
        assert_eq!(finishes.texel([0, 255])[2], 0);
    }

    #[test]
    fn plain_looks_ignore_the_edge_distance() {
        let look = DiceLook::new(Srgba::BLUE, Color::WHITE);
        assert_eq!(look.colors().texel([0, 0]), look.colors().texel([0, 255]));
        assert!(look.finishes().is_none());
    }

    #[test]
    fn mip_chains_end_in_one_averaged_texel() {
        let chain =
            MipChain::new(Texels { size: UVec2::new(4, 2), values: [[0, 200], [100, 0]].repeat(4) }, average_mask);
        assert_eq!(chain.levels.iter().map(|level| level.values.len()).collect::<Vec<_>>(), [8, 2, 1]);
        assert_eq!(chain.levels[2].values, [[50, 100]]);
    }
}
