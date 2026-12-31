//! Named dice looks read from RON files.

use std::{collections::BTreeMap, path::Path, sync::LazyLock};

use bevy::prelude::*;
use serde::{Deserialize, Deserializer, de::Error as _};
use thiserror::Error;

use super::look::DiceLook;

const BUILT_IN: &str = include_str!("../../assets/dice_looks.ron");

/// Dice looks by name. The bundled set is `assets/dice_looks.ron`; files of your
/// own have the same shape:
///
/// ```
/// # use bevy_3d_dice::render::DiceLooks;
/// let looks = DiceLooks::parse(r##"{ "copper": (body: "#d9824a", ink: "#ffffff") }"##).unwrap();
/// assert!(looks.get("copper").is_some());
/// ```
#[derive(Clone, Debug, Default)]
pub struct DiceLooks {
    by_name: BTreeMap<String, DiceLook>,
}

/// Failures while reading a look file.
#[derive(Debug, Error)]
pub enum LookFileError {
    #[error("could not read dice looks: {0}")]
    Read(#[from] std::io::Error),
    #[error("invalid dice looks: {0}")]
    Parse(#[from] ron::error::SpannedError),
}

impl DiceLooks {
    /// The looks bundled with the crate.
    pub fn built_in() -> &'static Self {
        static LOOKS: LazyLock<DiceLooks> =
            LazyLock::new(|| DiceLooks::parse(BUILT_IN).expect("bundled dice looks are valid"));
        &LOOKS
    }

    /// Reads a RON file from disk.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LookFileError> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

    pub fn parse(text: &str) -> Result<Self, LookFileError> {
        let entries: BTreeMap<String, LookEntry> = ron::from_str(text)?;
        Ok(Self { by_name: entries.into_iter().map(|(name, entry)| (name, entry.into())).collect() })
    }

    pub fn get(&self, name: &str) -> Option<DiceLook> {
        self.by_name.get(name).copied()
    }

    /// Every look with its name, in alphabetical order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, DiceLook)> {
        self.by_name.iter().map(|(name, look)| (name.as_str(), *look))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LookEntry {
    #[serde(deserialize_with = "hex_color")]
    body: Color,
    #[serde(deserialize_with = "hex_color")]
    ink: Color,
    #[serde(default = "default_roughness")]
    roughness: f32,
    #[serde(default)]
    metallic: f32,
    #[serde(default, deserialize_with = "optional_hex_color")]
    edges: Option<Color>,
    #[serde(default = "default_edge_width")]
    edge_width: f32,
}

impl From<LookEntry> for DiceLook {
    fn from(entry: LookEntry) -> Self {
        let LookEntry { body, ink, roughness, metallic, edges, edge_width } = entry;
        Self { body, ink, roughness, metallic, edges, edge_width }
    }
}

fn default_roughness() -> f32 {
    DiceLook::PLASTIC_ROUGHNESS
}

fn default_edge_width() -> f32 {
    DiceLook::EDGE_WIDTH
}

/// Lets a file say `edges: "#e3a93c"` without wrapping the color in `Some`.
fn optional_hex_color<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Color>, D::Error> {
    hex_color(deserializer).map(Some)
}

fn hex_color<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Color, D::Error> {
    let text = String::deserialize(deserializer)?;
    Srgba::hex(&text).map(Color::from).map_err(|err| D::Error::custom(format!("color '{text}': {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_looks_cover_every_diceset_feature() {
        for name in ["plain_white", "plain_black", "halloween", "metal", "clear_orange"] {
            assert!(DiceLooks::built_in().get(name).is_some(), "{name} is missing");
        }
    }

    #[test]
    fn optional_fields_default_to_plastic_and_alpha_is_kept() {
        let looks = DiceLooks::parse(r##"{ "glass": (body: "#ff000080", ink: "#fff") }"##).expect("valid looks");
        let glass = looks.get("glass").expect("glass look");
        assert_eq!(glass, DiceLook::hex("#ff000080", "#ffffff").expect("valid colors"));
        assert!(glass.body.alpha() < 0.51);
    }

    #[test]
    fn edges_are_a_plain_color_in_the_file() {
        let looks = DiceLooks::parse(r##"{ "a": (body: "#000", ink: "#fff", edges: "#e3a93c", edge_width: 0.1) }"##)
            .expect("valid looks");
        let expected = DiceLook::hex("#000", "#fff").expect("valid colors").edges(Srgba::rgb_u8(0xe3, 0xa9, 0x3c));
        assert_eq!(looks.get("a"), Some(expected.edge_width(0.1)));
    }

    #[test]
    fn bad_colors_and_misspelled_fields_are_reported() {
        for text in
            [r##"{ "a": (body: "teal", ink: "#fff") }"##, r##"{ "a": (body: "#fff", ink: "#fff", rough: 1.0) }"##]
        {
            assert!(matches!(DiceLooks::parse(text), Err(LookFileError::Parse(_))), "{text}");
        }
        assert!(matches!(DiceLooks::load("missing.ron"), Err(LookFileError::Read(_))));
    }
}
