use vfx_dynamic_material::material::{
    Material, MaterialInstance, ParameterError, ParameterLayout, PreparedMaterial, Scope, Value,
    VertexAttributes as Attr,
};

fn publish(material: &mut Material<()>, parameters: ParameterLayout) {
    let revision = material.begin_reload();
    assert!(material.finish_reload(
        revision,
        Ok(PreparedMaterial {
            program: (),
            required: Attr::UV0,
            parameters
        }),
    ));
}

#[test]
fn reorder_rebinds_by_name_and_reset_uses_the_new_default() {
    let mut material = Material::default();
    let mut layout = ParameterLayout::default();
    let t = layout
        .define("time", Scope::Instance, Value::Float(0.))
        .unwrap();
    layout
        .define("uv", Scope::Instance, Value::Vec2([1., 1.]))
        .unwrap();
    publish(&mut material, layout);
    let mut instance = MaterialInstance::default();
    instance.set(&t, Value::Float(1.)).unwrap();
    let initial = instance.sync(&material, Attr::UV0).unwrap();
    assert_eq!(
        initial.instance_values,
        &[[1., 0., 0., 0.], [1., 1., 0., 0.]]
    );

    let mut layout = ParameterLayout::default();
    layout
        .define(
            "tint",
            Scope::Instance,
            Value::LinearRgba([2., 0., 0., 0.25]),
        )
        .unwrap();
    layout
        .define("time", Scope::Instance, Value::Float(3.))
        .unwrap();
    publish(&mut material, layout);
    let rebound = instance.sync(&material, Attr::UV0).unwrap();
    assert!(rebound.updated);
    assert_eq!(
        rebound.instance_values,
        &[[2., 0., 0., 0.25], [1., 0., 0., 0.]]
    );

    // The caller's original handle must now update the second slot.
    instance.set(&t, Value::Float(2.)).unwrap();
    let changed = instance.sync(&material, Attr::UV0).unwrap();
    assert_eq!(
        changed.instance_values,
        &[[2., 0., 0., 0.25], [2., 0., 0., 0.]]
    );
    assert!(instance.reset(&t));
    assert!(!instance.reset(&t));
    assert_eq!(
        instance.sync(&material, Attr::UV0).unwrap().instance_values[1][0],
        3.
    );
}

#[test]
fn missing_or_retyped_parameters_cannot_overwrite_unrelated_slots() {
    let mut material = Material::default();
    let mut layout = ParameterLayout::default();
    let tint = layout
        .define("tint", Scope::Instance, Value::LinearRgba([1.; 4]))
        .unwrap();
    publish(&mut material, layout);
    let mut instance = MaterialInstance::default();
    instance.set(&tint, Value::LinearRgba([0.1; 4])).unwrap();
    assert_eq!(
        instance.sync(&material, Attr::UV0).unwrap().instance_values,
        &[[0.1; 4]]
    );

    publish(&mut material, ParameterLayout::default());
    assert!(
        instance
            .sync(&material, Attr::UV0)
            .unwrap()
            .instance_values
            .is_empty()
    );
    instance.set(&tint, Value::LinearRgba([0.2; 4])).unwrap();
    let mut layout = ParameterLayout::default();
    layout
        .define("tint", Scope::Instance, Value::Vec4([4.; 4]))
        .unwrap();
    publish(&mut material, layout);
    assert_eq!(
        instance.sync(&material, Attr::UV0).unwrap().instance_values,
        &[[4.; 4]]
    );

    let mut layout = ParameterLayout::default();
    layout
        .define("tint", Scope::Instance, Value::LinearRgba([0.; 4]))
        .unwrap();
    publish(&mut material, layout);
    assert_eq!(
        instance.sync(&material, Attr::UV0).unwrap().instance_values,
        &[[0.2; 4]]
    );
}

#[test]
fn invalid_or_unchanged_writes_preserve_the_last_good_data() {
    let mut material = Material::default();
    let mut layout = ParameterLayout::default();
    let value = Value::Vec3([0., -1., 1.]);
    let dir = layout.define("dir", Scope::Instance, value).unwrap();
    publish(&mut material, layout);
    let mut instance = MaterialInstance::default();
    assert!(instance.set(&dir, value).unwrap());
    assert!(instance.sync(&material, Attr::UV0).unwrap().updated);
    assert!(!instance.set(&dir, value).unwrap());
    assert_eq!(
        instance.set(&dir, Value::Float(2.)),
        Err(ParameterError::TypeMismatch)
    );
    assert_eq!(
        instance.set(&dir, Value::Vec3([1., f32::NAN, 2.])),
        Err(ParameterError::NonFinite)
    );
    let unchanged = instance.sync(&material, Attr::UV0).unwrap();
    assert!(!unchanged.updated);
    assert_eq!(unchanged.instance_values, &[[0., -1., 1., 0.]]);
}

#[test]
fn rejected_declarations_do_not_consume_a_slot() {
    let mut layout = ParameterLayout::default();
    let key = layout
        .define("time", Scope::Instance, Value::Float(0.))
        .unwrap();
    assert_eq!(
        layout.define("time", Scope::Instance, Value::Vec2([1.; 2])),
        Err(ParameterError::DuplicateName)
    );
    assert_eq!(
        layout.define("  ", Scope::Instance, Value::Float(0.)),
        Err(ParameterError::EmptyName)
    );
    assert_eq!(
        layout.define("speed", Scope::Instance, Value::Float(f32::INFINITY)),
        Err(ParameterError::NonFinite)
    );
    assert_eq!(layout.get("time"), Some(&key));
    assert_eq!(layout.fields(Scope::Instance).len(), 1);
}

#[test]
fn instances_do_not_share_overrides_or_dirty_state() {
    let mut material = Material::default();
    let mut layout = ParameterLayout::default();
    let age = layout
        .define("age", Scope::Instance, Value::Float(0.))
        .unwrap();
    publish(&mut material, layout);
    let mut a = MaterialInstance::default();
    let mut b = MaterialInstance::default();
    a.set(&age, Value::Float(0.1)).unwrap();
    a.sync(&material, Attr::UV0).unwrap();
    b.sync(&material, Attr::UV0).unwrap();
    a.set(&age, Value::Float(0.2)).unwrap();
    let first = a.sync(&material, Attr::UV0).unwrap();
    let second = b.sync(&material, Attr::UV0).unwrap();
    assert!(first.updated);
    assert!(!second.updated);
    assert_eq!(first.instance_values[0][0], 0.2);
    assert_eq!(second.instance_values[0][0], 0.);
}
