//! Per-kind face direction table loaded from a diceset gltf.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use bevy::log::warn;
use bevy::math::{Quat, Vec3};
use serde::Deserialize;

use crate::dice::DieKind;

/// One labeled face and its outward direction in die-local space.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub label: String,
    pub direction: Vec3,
}

/// Per-kind face directions (local space), keyed by face label. Clones share one table.
#[derive(Default, Clone, Debug)]
pub struct DiceOrientations {
    by_kind: Arc<HashMap<DieKind, Vec<Face>>>,
}

impl PartialEq for DiceOrientations {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.by_kind, &other.by_kind) || self.by_kind == other.by_kind
    }
}

impl DiceOrientations {
    /// All faces of `kind`.
    pub fn faces(&self, kind: DieKind) -> &[Face] {
        self.by_kind.get(&kind).map_or(&[], Vec::as_slice)
    }

    /// The face that points most toward +Y after `rotation`.
    pub fn top_face(&self, kind: DieKind, rotation: Quat) -> Option<&Face> {
        let height = |face: &Face| (rotation * face.direction).y;
        self.faces(kind).iter().max_by(|left, right| height(left).total_cmp(&height(right)))
    }

    /// Label of the [`top_face`](Self::top_face).
    pub fn up_face(&self, kind: DieKind, rotation: Quat) -> Option<&str> {
        self.top_face(kind, rotation).map(|face| face.label.as_str())
    }

    /// Vertices on the flat faces of `kind`; the rounding between them would only slow collisions down.
    pub fn face_corners(&self, kind: DieKind, vertices: &[Vec3]) -> Vec<Vec3> {
        // A d4 is labeled by its corners, so its flat faces lie opposite the labels.
        let directions = self.faces(kind).iter().flat_map(|face| [face.direction, -face.direction]);
        let mut corners: Vec<Vec3> = Vec::new();
        for direction in directions {
            let height = vertices.iter().map(|vertex| vertex.dot(direction)).fold(f32::NEG_INFINITY, f32::max);
            let lowest = height - height.abs() * 1e-4;
            for vertex in vertices.iter().filter(|vertex| vertex.dot(direction) >= lowest) {
                if !corners.contains(vertex) {
                    corners.push(*vertex);
                }
            }
        }
        corners
    }
}

/// Load orientations from a gltf file on disk.
pub fn load_orientations(path: impl AsRef<Path>) -> DiceOrientations {
    let path = path.as_ref();
    let Ok(bytes) = std::fs::read(path) else {
        warn!("could not read {}; dice will roll without face mapping", path.display());
        return DiceOrientations::default();
    };
    load_orientations_from_bytes(&bytes)
}

/// Load orientations from in-memory gltf bytes. Accepts either a `.gltf`
/// text JSON or a `.glb` binary container.
pub fn load_orientations_from_bytes(bytes: &[u8]) -> DiceOrientations {
    let gltf: GltfExtras = match serde_json::from_slice(glb_json(bytes).unwrap_or(bytes)) {
        Ok(gltf) => gltf,
        Err(err) => {
            warn!("could not read dice orientations: {err}");
            return DiceOrientations::default();
        }
    };
    let by_kind = gltf.extras.dice_orientations.into_iter().filter_map(|(die_name, faces)| {
        let faces = faces.into_iter().filter_map(|(label, direction)| {
            Some(Face { label, direction: Vec3::from_array(direction).try_normalize()? })
        });
        Some((DieKind::from_asset_name(&die_name)?, faces.collect()))
    });
    DiceOrientations { by_kind: Arc::new(by_kind.collect()) }
}

/// The part of a gltf document that describes dice.
#[derive(Default, Deserialize)]
#[serde(default)]
struct GltfExtras {
    extras: DiceExtras,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DiceExtras {
    dice_orientations: BTreeMap<String, BTreeMap<String, [f32; 3]>>,
}

/// The JSON chunk that opens a binary gltf container.
fn glb_json(bytes: &[u8]) -> Option<&[u8]> {
    let chunk = bytes.strip_prefix(b"glTF")?.get(8..)?;
    let (length, chunk) = chunk.split_first_chunk()?;
    chunk.strip_prefix(b"JSON")?.get(..u32::from_le_bytes(*length) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLTF_JSON: &str = r#"{
        "extras": {
            "dice_orientations": {
                "d6": { "1": [0.0, 1.0, 0.0], "6": [0.0, -1.0, 0.0] },
                "d20": { "20": [0.0, 1.0, 0.0] }
            }
        }
    }"#;

    #[test]
    fn parses_raw_gltf_json() {
        let orientations = load_orientations_from_bytes(GLTF_JSON.as_bytes());
        assert_eq!(orientations.faces(DieKind::D6).len(), 2);
        assert_eq!(orientations.faces(DieKind::D20).len(), 1);
    }

    #[test]
    fn directions_are_normalized() {
        let json = r#"{"extras":{"dice_orientations":{"d6":{"1":[0.0,5.0,0.0]}}}}"#;
        let orientations = load_orientations_from_bytes(json.as_bytes());
        let face = &orientations.faces(DieKind::D6)[0];
        assert!((face.direction.length() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn unknown_die_names_are_skipped() {
        let json = r#"{"extras":{"dice_orientations":{"d99":{"1":[0.0,1.0,0.0]}}}}"#;
        let orientations = load_orientations_from_bytes(json.as_bytes());
        assert!(orientations.faces(DieKind::D6).is_empty());
    }

    #[test]
    fn missing_extras_returns_empty() {
        let orientations = load_orientations_from_bytes(b"{}");
        assert!(orientations.faces(DieKind::D6).is_empty());
    }

    #[test]
    fn up_face_picks_label_pointing_to_world_y() {
        let orientations = load_orientations_from_bytes(GLTF_JSON.as_bytes());
        let identity = Quat::IDENTITY;
        assert_eq!(orientations.up_face(DieKind::D6, identity), Some("1"));
    }

    #[test]
    fn face_corners_leave_out_the_rounding() {
        let orientations = load_orientations_from_bytes(GLTF_JSON.as_bytes());
        let top = [Vec3::new(1.0, 1.0, 1.0), Vec3::new(-1.0, 1.0, 1.0)];
        let bottom = [Vec3::new(1.0, -1.0, 1.0), Vec3::new(-1.0, -1.0, 1.0)];
        let rounding = [Vec3::new(1.05, 0.9, 1.0), Vec3::new(1.05, -0.9, 1.0)];
        let corners = orientations.face_corners(DieKind::D6, &[top, bottom, rounding].concat());
        assert_eq!(corners, [top, bottom].concat());
    }

    #[test]
    fn invalid_bytes_return_empty() {
        let orientations = load_orientations_from_bytes(b"not json or glb");
        assert!(orientations.faces(DieKind::D6).is_empty());
    }
}
