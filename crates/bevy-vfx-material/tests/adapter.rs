use bevy::{
    asset::{AssetPlugin, Assets},
    prelude::*,
};
use bevy_vfx_material::{
    DynamicMaterialAsset, DynamicMaterialInstance, DynamicMaterialInstanceState,
    DynamicMaterialPlugin, DynamicMaterialState,
};
use vfx_dynamic_material::material::{ParameterLayout, Scope, Value, VertexAttributes};

fn layout() -> ParameterLayout {
    let mut layout = ParameterLayout::default();
    layout
        .define("intensity", Scope::Material, Value::Float(1.0))
        .unwrap();
    layout
        .define("dissolve", Scope::Instance, Value::Float(0.0))
        .unwrap();
    layout
}

#[test]
fn asset_events_prepare_core_material_and_sync_instance() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        DynamicMaterialPlugin,
    ));
    let handle = app
        .world_mut()
        .resource_mut::<Assets<DynamicMaterialAsset>>()
        .add(DynamicMaterialAsset::new(layout()));
    app.world_mut()
        .spawn(DynamicMaterialInstance::new(handle.clone()));

    app.update();

    let runtime = app
        .world()
        .resource::<bevy_vfx_material::DynamicMaterialRuntime>();
    assert_eq!(runtime.state(handle.id()), DynamicMaterialState::Ready);
    let state = app
        .world_mut()
        .query::<&DynamicMaterialInstance>()
        .single(app.world())
        .unwrap()
        .state
        .clone();
    assert!(matches!(
        state,
        DynamicMaterialInstanceState::Ready { updated: true, .. }
    ));
}

#[test]
fn instance_changes_are_visible_on_the_next_app_update() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        DynamicMaterialPlugin,
    ));
    let layout = layout();
    let dissolve = layout.get("dissolve").unwrap().clone();
    let handle = app
        .world_mut()
        .resource_mut::<Assets<DynamicMaterialAsset>>()
        .add(DynamicMaterialAsset::new(layout));
    let entity = app
        .world_mut()
        .spawn(DynamicMaterialInstance::new(handle))
        .id();
    app.update();
    app.world_mut()
        .entity_mut(entity)
        .get_mut::<DynamicMaterialInstance>()
        .unwrap()
        .set(&dissolve, Value::Float(0.75))
        .unwrap();
    app.update();

    let instance = app
        .world()
        .entity(entity)
        .get::<DynamicMaterialInstance>()
        .unwrap();
    assert_eq!(instance.values, vec![[0.75, 0.0, 0.0, 0.0]]);
    assert!(matches!(
        instance.state,
        DynamicMaterialInstanceState::Ready { updated: true, .. }
    ));
}

#[test]
fn missing_vertex_attributes_skip_only_the_instance() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        DynamicMaterialPlugin,
    ));
    let asset = DynamicMaterialAsset::with_required_attributes(layout(), VertexAttributes::UV0);
    let handle = app
        .world_mut()
        .resource_mut::<Assets<DynamicMaterialAsset>>()
        .add(asset);
    let entity = app
        .world_mut()
        .spawn(DynamicMaterialInstance::new(handle))
        .id();
    app.world_mut()
        .entity_mut(entity)
        .get_mut::<DynamicMaterialInstance>()
        .unwrap()
        .set_available_attributes(VertexAttributes::POSITION);
    app.update();

    let instance = app
        .world()
        .entity(entity)
        .get::<DynamicMaterialInstance>()
        .unwrap();
    assert!(matches!(
        instance.state,
        DynamicMaterialInstanceState::Skipped(_)
    ));
}

#[test]
fn loader_accepts_the_core_vfxmat_document() {
    let asset = DynamicMaterialAsset::from_json(
        r#"{"parameters":[{"name":"gain","type":"float","value":2.0}]}"#,
    )
    .unwrap();
    assert_eq!(asset.parameters.get("gain").unwrap().name(), "gain");
}
