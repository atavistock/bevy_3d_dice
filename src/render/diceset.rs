//! [`Diceset`] entity: the gltf asset path, face orientations, and cached
//! mesh + material handles. Multiple [`super::DiceArena`]s can share one.

use bevy::asset::AssetPath;
use bevy::prelude::*;

use crate::dice::DieKind;

#[cfg(feature = "template")]
use crate::sim::load_orientations_from_bytes;
use crate::sim::{DiceOrientations, load_orientations};

use super::look::DiceLook;
#[cfg(feature = "template")]
use super::look_file::DiceLooks;

/// Dice geometry, numeral masks, and groove normals that every built-in look is painted on.
#[cfg(feature = "template")]
pub const TEMPLATE_BYTES: &[u8] = include_bytes!("../../assets/template_diceset.glb");
#[cfg(feature = "template")]
pub const TEMPLATE_FILE: &str = "bevy_3d_dice/template_diceset.glb";

/// A diceset: gltf asset path, face orientations, and an optional [`DiceLook`]
/// painted onto it. Spawn one entity per distinct diceset; many
/// [`super::DiceArena`]s can reference the same one.
#[derive(Component, Clone, Reflect)]
#[reflect(Component)]
pub struct Diceset {
    /// Bevy asset-server path for the gltf containing the diceset meshes.
    pub asset_path: String,
    /// Per-face direction table, loaded from the gltf's `extras.dice_orientations`.
    #[reflect(ignore)]
    pub orientations: DiceOrientations,
    /// Paint for a template gltf; `None` uses the file's own materials.
    pub look: Option<DiceLook>,
    /// Cached mesh + material handles, populated by [`load_diceset_handles`].
    #[reflect(ignore)]
    pub handles: Option<GltfAssetHandles>,
}

impl Diceset {
    /// The built-in dice painted in `look`. Change [`Diceset::look`] later to repaint them.
    #[cfg(feature = "template")]
    pub fn new(look: DiceLook) -> Self {
        Diceset {
            asset_path: format!("embedded://{TEMPLATE_FILE}"),
            orientations: load_orientations_from_bytes(TEMPLATE_BYTES),
            look: Some(look),
            handles: None,
        }
    }

    /// The built-in dice in a look from `assets/dice_looks.ron`, such as `"plain_white"`.
    /// Panics on an unknown name.
    #[cfg(feature = "template")]
    pub fn embedded(slug: &str) -> Self {
        let look = DiceLooks::built_in().get(slug);
        Self::new(look.unwrap_or_else(|| panic!("no built-in dice look is called '{slug}'")))
    }

    /// Paints this diceset's gltf, which must be a template: numerals in red and the
    /// distance from the face edge in green (255 is 0.25 units), plus a normal map.
    pub fn with_look(mut self, look: DiceLook) -> Self {
        self.look = Some(look);
        self
    }

    /// Diceset whose gltf lives at `assets/{path}`; orientations come from
    /// the same file. Appends `.glb` if `path` has no extension.
    pub fn custom(path: impl Into<String>) -> Self {
        let asset_path = gltf_path(path);
        let orientations = load_orientations(format!("assets/{asset_path}"));
        Diceset { asset_path, orientations, look: None, handles: None }
    }

    /// Custom diceset with caller-supplied orientations (use when the
    /// orientations file lives outside `assets/`).
    pub fn custom_with(path: impl Into<String>, orientations: DiceOrientations) -> Self {
        Diceset { asset_path: gltf_path(path), orientations, look: None, handles: None }
    }

    /// Cached handles for this diceset, populated once [`load_diceset_handles`]
    /// has run. Returns `None` if loading hasn't happened yet.
    pub fn handles(&self) -> Option<&GltfAssetHandles> {
        self.handles.as_ref()
    }

    /// The materials stored in the gltf, in [`DieKind::mesh_index`] order.
    pub fn gltf_materials(&self, asset_server: &AssetServer) -> Vec<Handle<StandardMaterial>> {
        (0..DieKind::ALL.len())
            .map(|index| {
                // The bare material label is a `GltfMaterial`; `/std` selects the `StandardMaterial`.
                let label = format!("{}/std", GltfAssetLabel::Material { index, is_scale_inverted: false });
                asset_server.load(AssetPath::from(self.asset_path.clone()).with_label(label))
            })
            .collect()
    }
}

/// Appends `.glb` to a path that names no gltf file type.
fn gltf_path(path: impl Into<String>) -> String {
    let path = path.into();
    if path.ends_with(".glb") || path.ends_with(".gltf") { path } else { path + ".glb" }
}

/// Mesh + material handles for every [`DieKind`], indexed by [`DieKind::mesh_index`].
#[derive(Clone)]
pub struct GltfAssetHandles {
    asset_path: String,
    painted: bool,
    meshes: Vec<Handle<Mesh>>,
    materials: Vec<Handle<StandardMaterial>>,
}

impl GltfAssetHandles {
    #[cfg(test)]
    pub fn for_test(mesh: Handle<Mesh>, material: Handle<StandardMaterial>) -> Self {
        Self {
            asset_path: String::new(),
            painted: false,
            meshes: vec![mesh; DieKind::ALL.len()],
            materials: vec![material; DieKind::ALL.len()],
        }
    }

    pub fn mesh(&self, idx: usize) -> Handle<Mesh> {
        self.meshes[idx].clone()
    }

    pub fn material(&self, idx: usize) -> Handle<StandardMaterial> {
        self.materials[idx].clone()
    }
}

/// Loads handles when a diceset is initialized, replaced, or changes asset paths.
pub fn load_diceset_handles(
    mut dicesets: Query<&mut Diceset, Changed<Diceset>>,
    asset_server: Res<AssetServer>,
    materials: Res<Assets<StandardMaterial>>,
) {
    for mut diceset in dicesets.iter_mut() {
        let painted = diceset.look.is_some();
        if diceset
            .handles
            .as_ref()
            .is_some_and(|handles| handles.asset_path == diceset.asset_path && handles.painted == painted)
        {
            continue;
        }
        let meshes = (0..DieKind::ALL.len())
            .map(|mesh| {
                let label = GltfAssetLabel::Primitive { mesh, primitive: 0 };
                asset_server.load(label.from_asset(diceset.asset_path.clone()))
            })
            .collect();
        // Painted materials stay empty until their look is ready.
        let materials = if painted {
            DieKind::ALL.iter().map(|_| materials.reserve_handle()).collect()
        } else {
            diceset.gltf_materials(&asset_server)
        };
        diceset.handles = Some(GltfAssetHandles { asset_path: diceset.asset_path.clone(), painted, meshes, materials });
    }
}

#[cfg(test)]
mod tests {
    use bevy::asset::AssetPlugin;

    use super::*;

    fn app_with_diceset() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .add_systems(Update, load_diceset_handles);
        let entity = app.world_mut().spawn(Diceset::custom_with("first.glb", DiceOrientations::default())).id();
        app.update();
        (app, entity)
    }

    fn assert_asset_path(app: &App, entity: Entity, expected: &str) {
        let handles = app.world().get::<Diceset>(entity).unwrap().handles().unwrap();
        assert_eq!(handles.asset_path, expected);
        for mesh_index in 0..DieKind::ALL.len() {
            assert_eq!(handles.mesh(mesh_index).path().unwrap().path().to_str(), Some(expected));
            assert_eq!(handles.material(mesh_index).path().unwrap().path().to_str(), Some(expected));
        }
    }

    #[test]
    fn replacing_existing_diceset_initializes_handles() {
        let (mut app, entity) = app_with_diceset();
        assert_asset_path(&app, entity, "first.glb");
        app.world_mut().entity_mut(entity).insert(Diceset::custom_with("second.glb", DiceOrientations::default()));
        app.update();
        assert_asset_path(&app, entity, "second.glb");
    }

    #[test]
    fn asset_path_mutation_reloads_meshes_and_materials() {
        let (mut app, entity) = app_with_diceset();
        app.world_mut().get_mut::<Diceset>(entity).unwrap().asset_path = "second.glb".into();
        app.update();
        assert_asset_path(&app, entity, "second.glb");
    }

    #[test]
    fn orientation_changes_and_updates_preserve_handles_and_change_tick() {
        let (mut app, entity) = app_with_diceset();
        let mesh = app.world().get::<Diceset>(entity).unwrap().handles().unwrap().mesh(0);
        app.world_mut().get_mut::<Diceset>(entity).unwrap().orientations = DiceOrientations::default();
        let changed = app.world_mut().get_mut::<Diceset>(entity).unwrap().last_changed();
        for _ in 0..3 {
            app.update();
            let diceset = app.world_mut().get_mut::<Diceset>(entity).unwrap();
            assert_eq!(diceset.handles().unwrap().mesh(0), mesh);
            assert_eq!(diceset.last_changed(), changed);
        }
    }
}
