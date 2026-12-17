use bevy::{
    asset::{AssetPlugin, Assets},
    prelude::*,
};
use bevy_vfx_material::{
    DynamicMaterialAsset, DynamicMaterialInstance, DynamicMaterialInstanceState,
    DynamicMaterialPlugin,
};
use vfx_dynamic_material::material::{ParameterLayout, Scope, Value};

fn main() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        DynamicMaterialPlugin,
    ));

    let mut layout = ParameterLayout::default();
    let intensity = layout
        .define("intensity", Scope::Material, Value::Float(1.5))
        .expect("valid material parameter");
    let dissolve = layout
        .define("dissolve", Scope::Instance, Value::Float(0.0))
        .expect("valid instance parameter");
    let handle = app
        .world_mut()
        .resource_mut::<Assets<DynamicMaterialAsset>>()
        .add(DynamicMaterialAsset::new(layout));
    let entity = app
        .world_mut()
        .spawn(DynamicMaterialInstance::new(handle.clone()))
        .id();

    app.update();
    let initial = app
        .world()
        .entity(entity)
        .get::<DynamicMaterialInstance>()
        .unwrap();
    println!("material {:?}: {:?}", handle.id(), initial.state);
    assert!(matches!(
        initial.state,
        DynamicMaterialInstanceState::Ready { .. }
    ));

    app.world_mut()
        .entity_mut(entity)
        .get_mut::<DynamicMaterialInstance>()
        .unwrap()
        .set(&dissolve, Value::Float(0.75))
        .expect("instance parameter");
    app.update();
    let changed = app
        .world()
        .entity(entity)
        .get::<DynamicMaterialInstance>()
        .unwrap();
    println!("instance values: {:?}", changed.values);
    assert_eq!(changed.values, vec![[0.75, 0.0, 0.0, 0.0]]);
    let _ = intensity;
}
