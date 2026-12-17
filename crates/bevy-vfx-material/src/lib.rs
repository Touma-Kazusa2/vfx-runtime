//! Bevy's asset and ECS adapter for [`vfx_dynamic_material`].
//!
//! This crate deliberately stops at the host seam. It loads parameter assets,
//! owns the Bevy-facing instance components, and keeps the engine-agnostic
//! runtime responsible for layout matching and reload semantics. A renderer
//! can consume [`DynamicMaterialInstance::values`] without knowing how the
//! instance was authored.

use bevy::{
    asset::{AssetEventSystems, AssetLoader, LoadContext, io::Reader},
    prelude::*,
};
use std::collections::HashMap;
use vfx_dynamic_material::material::{
    Material, MaterialInstance, PreparedMaterial, Revision, SkipReason,
};
pub use vfx_dynamic_material::material::{
    NumericType, Parameter, ParameterError, ParameterLayout, Scope, Value, VertexAttributes,
};

/// A Bevy asset containing a runtime parameter layout.
#[derive(Asset, TypePath, Clone, Debug)]
pub struct DynamicMaterialAsset {
    /// Values and fields are owned by the engine-agnostic runtime.
    pub parameters: ParameterLayout,
    /// Mesh data required by the material's eventual render pipeline.
    pub required: VertexAttributes,
}

impl DynamicMaterialAsset {
    /// Creates an asset that accepts all vertex attributes.
    pub fn new(parameters: ParameterLayout) -> Self {
        Self {
            parameters,
            required: VertexAttributes::ALL,
        }
    }

    /// Creates an asset with an explicit mesh contract.
    pub fn with_required_attributes(
        parameters: ParameterLayout,
        required: VertexAttributes,
    ) -> Self {
        Self {
            parameters,
            required,
        }
    }

    /// Parses the shared `.vfxmat` JSON format used by the core crate.
    pub fn from_json(source: &str) -> Result<Self, String> {
        Ok(Self::new(ParameterLayout::from_json(source)?))
    }
}

/// Errors produced by the Bevy asset loader.
#[derive(Debug, thiserror::Error)]
pub enum DynamicMaterialLoaderError {
    #[error("could not read dynamic material: {0}")]
    Read(#[from] std::io::Error),
    #[error("invalid dynamic material: {0}")]
    Parse(String),
}

/// Loads `.vfxmat` files containing a `parameters` array.
#[derive(Default, TypePath)]
pub struct DynamicMaterialLoader;

impl AssetLoader for DynamicMaterialLoader {
    type Asset = DynamicMaterialAsset;
    type Settings = ();
    type Error = DynamicMaterialLoaderError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &Self::Settings,
        _load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let source = String::from_utf8(bytes)
            .map_err(|error| DynamicMaterialLoaderError::Parse(error.to_string()))?;
        DynamicMaterialAsset::from_json(&source).map_err(DynamicMaterialLoaderError::Parse)
    }

    fn extensions(&self) -> &[&str] {
        &["vfxmat"]
    }
}

/// The externally visible state of one loaded material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DynamicMaterialState {
    Missing,
    Ready,
    Failed(String),
}

/// A compact copy of the latest instance synchronization result.
#[derive(Clone, Debug, PartialEq)]
pub enum DynamicMaterialInstanceState {
    Waiting,
    Ready { revision: Revision, updated: bool },
    Skipped(SkipReason),
}

/// ECS component that stores one independent material instance.
#[derive(Component, Debug)]
pub struct DynamicMaterialInstance {
    material: Handle<DynamicMaterialAsset>,
    runtime: MaterialInstance,
    available: VertexAttributes,
    /// Packed instance fields in the current layout's order.
    pub values: Vec<[f32; 4]>,
    /// Result from the most recent synchronization system.
    pub state: DynamicMaterialInstanceState,
}

impl DynamicMaterialInstance {
    pub fn new(material: Handle<DynamicMaterialAsset>) -> Self {
        Self {
            material,
            runtime: MaterialInstance::default(),
            available: VertexAttributes::ALL,
            values: Vec::new(),
            state: DynamicMaterialInstanceState::Waiting,
        }
    }

    pub fn material(&self) -> &Handle<DynamicMaterialAsset> {
        &self.material
    }

    pub fn set_material(&mut self, material: Handle<DynamicMaterialAsset>) {
        self.material = material;
        self.state = DynamicMaterialInstanceState::Waiting;
    }

    pub fn set_available_attributes(&mut self, available: VertexAttributes) {
        self.available = available;
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.runtime.set_enabled(enabled);
        self.state = DynamicMaterialInstanceState::Waiting;
    }

    pub fn set(&mut self, parameter: &Parameter, value: Value) -> Result<bool, ParameterError> {
        self.runtime.set(parameter, value)
    }

    pub fn reset(&mut self, parameter: &Parameter) -> bool {
        self.runtime.reset(parameter)
    }
}

/// Core material state owned by the Bevy main world.
#[derive(Resource, Default)]
pub struct DynamicMaterialRuntime {
    materials: HashMap<AssetId<DynamicMaterialAsset>, Material<()>>,
    states: HashMap<AssetId<DynamicMaterialAsset>, DynamicMaterialState>,
}

impl DynamicMaterialRuntime {
    pub fn state(&self, id: AssetId<DynamicMaterialAsset>) -> DynamicMaterialState {
        self.states
            .get(&id)
            .cloned()
            .unwrap_or(DynamicMaterialState::Missing)
    }

    pub fn material(&self, id: AssetId<DynamicMaterialAsset>) -> Option<&Material<()>> {
        self.materials.get(&id)
    }
}

/// Installs the asset loader and deterministic CPU-side synchronization systems.
pub struct DynamicMaterialPlugin;

impl Plugin for DynamicMaterialPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<DynamicMaterialAsset>()
            .init_asset_loader::<DynamicMaterialLoader>()
            .init_resource::<DynamicMaterialRuntime>()
            .add_systems(
                PostUpdate,
                (prepare_material_assets, sync_material_instances)
                    .chain()
                    .after(AssetEventSystems),
            );
    }
}

fn prepare_material_assets(
    mut events: MessageReader<AssetEvent<DynamicMaterialAsset>>,
    assets: Res<Assets<DynamicMaterialAsset>>,
    mut runtime: ResMut<DynamicMaterialRuntime>,
) {
    for event in events.read() {
        let id = match event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => *id,
            AssetEvent::Removed { id } => {
                runtime.materials.remove(id);
                runtime.states.remove(id);
                continue;
            }
            _ => continue,
        };
        let Some(asset) = assets.get(id) else {
            continue;
        };
        let material = runtime.materials.entry(id).or_default();
        let revision = material.begin_reload();
        let prepared = asset.parameters.compile(2).map(|_| PreparedMaterial {
            program: (),
            required: asset.required,
            parameters: asset.parameters.clone(),
        });
        let result = match prepared {
            Ok(prepared) => {
                material.finish_reload(revision, Ok(prepared));
                DynamicMaterialState::Ready
            }
            Err(error) => {
                material.finish_reload(revision, Err(error.clone()));
                DynamicMaterialState::Failed(error)
            }
        };
        runtime.states.insert(id, result);
    }
}

fn sync_material_instances(
    runtime: Res<DynamicMaterialRuntime>,
    mut instances: Query<&mut DynamicMaterialInstance>,
) {
    for mut instance in &mut instances {
        let id = instance.material.id();
        let Some(material) = runtime.material(id) else {
            instance.state = DynamicMaterialInstanceState::Waiting;
            continue;
        };
        let available = instance.available;
        match instance.runtime.sync(material, available) {
            Ok(draw) => {
                let revision = draw.revision;
                let updated = draw.updated;
                let values = draw.instance_values.to_vec();
                instance.values = values;
                instance.state = DynamicMaterialInstanceState::Ready { revision, updated };
            }
            Err(reason) => {
                instance.values.clear();
                instance.state = DynamicMaterialInstanceState::Skipped(reason);
            }
        }
    }
}

/// Convenience helper for applications that want to register the loader manually.
pub fn register_loader(app: &mut App) {
    app.init_asset_loader::<DynamicMaterialLoader>();
}
