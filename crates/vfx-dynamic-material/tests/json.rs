#![cfg(feature = "json")]

use vfx_dynamic_material::material::{
    Material, MaterialInstance, ParameterError, ParameterLayout, PreparedMaterial, Scope, Value,
    VertexAttributes,
};

#[test]
fn a_live_instance_tracks_files_by_field_identity_across_failed_and_valid_reloads() {
    let mut material = Material::default();
    let mut instance = MaterialInstance::default();
    let mesh = VertexAttributes::default();
    let load = |text| {
        ParameterLayout::from_json(text).map(|parameters| PreparedMaterial {
            program: (),
            required: mesh,
            parameters,
        })
    };
    let v1 = material.begin_reload();
    material.finish_reload(v1, load(include_str!("../examples/data/pulse.json")));
    let dissolve = material
        .active()
        .unwrap()
        .parameters
        .get("dissolve")
        .unwrap()
        .clone();
    instance.set(&dissolve, Value::Float(0.75)).unwrap();
    assert_eq!(
        instance.sync(&material, mesh).unwrap().instance_values[0][0],
        0.75
    );

    let broken = material.begin_reload();
    material.finish_reload(
        broken,
        load(r#"{"parameters":[{"type":"float","name":"oops"}]}"#),
    );
    let draw = instance.sync(&material, mesh).unwrap();
    assert_eq!(draw.revision, v1);
    assert!(!draw.updated);
    assert_eq!(draw.instance_values.len(), 2);

    let v2 = material.begin_reload();
    material.finish_reload(v2, load(include_str!("../examples/data/flare.json")));
    let draw = instance.sync(&material, mesh).unwrap();
    assert_eq!(draw.revision, v2);
    assert_eq!(draw.layout.fields(Scope::Material)[0].1, Value::Float(3.0));
    assert_eq!(
        draw.instance_values,
        &[[2., 0.4, 0.1, 0.5], [0.75, 0., 0., 0.], [0., 1., 0., 0.],]
    );
}

#[test]
fn omitted_scope_is_shared_and_only_instance_fields_can_be_overridden() {
    let layout = ParameterLayout::from_json(
        r#"{"parameters":[
            {"name":"time","scope":"instance","type":"float","value":0},
            {"name":"gain","type":"float","value":0.5}
        ]}"#,
    )
    .unwrap();
    let shared = layout.fields(Scope::Material);
    let local = layout.fields(Scope::Instance);
    assert_eq!((shared.len(), local.len()), (1, 1));
    assert_eq!(shared[0].0.name(), "gain");
    assert_eq!(shared[0].1, Value::Float(0.5));
    assert_eq!(local[0].0.name(), "time");
    assert_eq!(local[0].1, Value::Float(0.0));

    let mut instance = MaterialInstance::default();
    assert_eq!(
        instance.set(layout.get("gain").unwrap(), Value::Float(1.0)),
        Err(ParameterError::MaterialScope)
    );
    assert_eq!(
        instance.set(layout.get("time").unwrap(), Value::Float(1.0)),
        Ok(true)
    );
}

#[test]
fn names_must_be_unique_across_scopes() {
    let source = r#"{"parameters":[
        {"name":"gain","scope":"material","type":"float","value":1},
        {"name":"gain","scope":"instance","type":"float","value":2}
    ]}"#;
    assert!(ParameterLayout::from_json(source).is_err());
}

#[test]
fn color_retains_linear_rgba_including_alpha() {
    let source = r#"{"parameters":[
        {"name":"tint","type":"color","space":"linear","value":[1,0,0.5,0.25]}
    ]}"#;
    let layout = ParameterLayout::from_json(source).unwrap();
    assert_eq!(
        layout.fields(Scope::Material)[0].1,
        Value::LinearRgba([1.0, 0.0, 0.5, 0.25])
    );
}

#[test]
fn rejects_wrong_shapes_ambiguous_colors_and_unknown_types() {
    for field in [
        r#"{"name":"p","type":"vec2","value":[1,2,3]}"#,
        r#"{"name":"p","type":"color","value":[1,0,0,1]}"#,
        r#"{"name":"p","type":"unknown","value":1}"#,
    ] {
        let source = format!(r#"{{"parameters":[{field}]}}"#);
        assert!(ParameterLayout::from_json(&source).is_err(), "{field}");
    }
}
