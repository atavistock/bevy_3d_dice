//! Dice colors and finish.

use bevy::color::HexColorError;
use bevy::prelude::*;

/// Colors and finish of a diceset. A `body` with alpha below 1 makes see-through dice.
///
/// ```
/// # use bevy::color::Color;
/// # use bevy_3d_dice::render::DiceLook;
/// let copper = DiceLook::hex("#d9824a", "#ffffff").unwrap();
/// let steel = DiceLook::new(Color::srgb(0.75, 0.76, 0.78), Color::BLACK).metallic(1.0).roughness(0.25);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
pub struct DiceLook {
    pub body: Color,
    /// Color of the engraved numerals.
    pub ink: Color,
    /// Perceptual roughness: 0 is a mirror polish, 1 is chalk.
    pub roughness: f32,
    /// 0 for plastic and resin, 1 for bare metal.
    pub metallic: f32,
    /// Color of a polished metal band inlaid along every edge.
    pub edges: Option<Color>,
    /// Reach of that band onto each face; dice are about 1 in radius.
    pub edge_width: f32,
}

impl DiceLook {
    pub const PLASTIC_ROUGHNESS: f32 = 0.22;
    pub const EDGE_WIDTH: f32 = 0.05;

    /// Glossy plastic in two colors.
    pub fn new(body: impl Into<Color>, ink: impl Into<Color>) -> Self {
        Self {
            body: body.into(),
            ink: ink.into(),
            roughness: Self::PLASTIC_ROUGHNESS,
            metallic: 0.0,
            edges: None,
            edge_width: Self::EDGE_WIDTH,
        }
    }

    /// Glossy plastic from CSS-style hex colors, such as `#d9824a`.
    pub fn hex(body: &str, ink: &str) -> Result<Self, HexColorError> {
        Ok(Self::new(Srgba::hex(body)?, Srgba::hex(ink)?))
    }

    pub fn roughness(mut self, roughness: f32) -> Self {
        self.roughness = roughness;
        self
    }

    pub fn metallic(mut self, metallic: f32) -> Self {
        self.metallic = metallic;
        self
    }

    /// Adds metal edges in any color; see [`DiceLook::edge_width`] for their reach.
    pub fn edges(mut self, color: impl Into<Color>) -> Self {
        self.edges = Some(color.into());
        self
    }

    pub fn edge_width(mut self, width: f32) -> Self {
        self.edge_width = width;
        self
    }
}
