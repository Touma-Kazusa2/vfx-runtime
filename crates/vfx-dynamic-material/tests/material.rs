use vfx_dynamic_material::material::{
    Material, MaterialInstance, ParameterLayout, PreparedMaterial, ReloadState, Scope, SkipReason,
    Value, VertexAttributes as Attr,
};

fn prepared(program: &'static str) -> PreparedMaterial<&'static str> {
    PreparedMaterial {
        program,
        required: Attr::NORMAL | Attr::UV0,
        parameters: ParameterLayout::default(),
    }
}

const MESH: Attr = Attr::ALL;

#[test]
fn a_bad_mesh_only_blocks_its_own_draw() {
    let mut material = Material::default();
    let mut a = MaterialInstance::default();
    let mut b = MaterialInstance::default();
    let rev = material.begin_reload();
    assert!(material.finish_reload(rev, Ok(prepared("sparks"))));

    let missing = b.sync(&material, Attr::POSITION).unwrap_err();
    assert_eq!(
        missing,
        SkipReason::MissingAttributes(Attr::NORMAL | Attr::UV0)
    );
    assert_eq!(a.sync(&material, MESH).unwrap().revision, rev);

    // Repairing the mesh is enough. No new material revision is necessary.
    assert_eq!(b.sync(&material, MESH).unwrap().revision, rev);
    drop(b);
    assert!(!a.sync(&material, MESH).unwrap().updated);
}

#[test]
fn changing_vertex_requirements_rechecks_even_unchanged_instances() {
    let mut material = Material::default();
    let mut a = MaterialInstance::default();
    let mut b = MaterialInstance::default();
    let mut first = prepared("flat");
    first.required = Attr::NORMAL;
    let v1 = material.begin_reload();
    material.finish_reload(v1, Ok(first));
    assert_eq!(a.sync(&material, MESH).unwrap().revision, v1);
    assert_eq!(b.sync(&material, Attr::NORMAL).unwrap().revision, v1);

    let v2 = material.begin_reload();
    material.finish_reload(v2, Ok(prepared("textured")));
    assert_eq!(a.sync(&material, MESH).unwrap().revision, v2);
    assert_eq!(
        b.sync(&material, Attr::NORMAL).unwrap_err(),
        SkipReason::MissingAttributes(Attr::UV0)
    );
    assert_eq!(b.sync(&material, MESH).unwrap().revision, v2);
}

#[test]
fn disabled_edits_survive_failed_reload_and_skipped_frames() {
    let mut material = Material::default();
    let mut first = prepared("pulse");
    let time = first
        .parameters
        .define("seconds", Scope::Instance, Value::Float(0.))
        .unwrap();
    let v1 = material.begin_reload();
    material.finish_reload(v1, Ok(first));
    let mut instance = MaterialInstance::default();
    instance.set(&time, Value::Float(1.)).unwrap();
    assert_eq!(
        instance.sync(&material, MESH).unwrap().instance_values[0][0],
        1.
    );

    instance.set_enabled(false);
    instance.set(&time, Value::Float(2.)).unwrap();
    let v2 = material.begin_reload();
    assert_eq!(
        instance.sync(&material, MESH).unwrap_err(),
        SkipReason::Disabled
    );
    material.finish_reload(v2, Err("bad shader".into()));
    instance.set_enabled(true);
    let draw = instance.sync(&material, MESH).unwrap();
    assert!(draw.updated);
    assert_eq!(draw.revision, v1);
    assert_eq!(draw.instance_values[0][0], 2.);

    // A host may skip extraction entirely while the instance is disabled.
    instance.set_enabled(false);
    instance.set_enabled(true);
    assert!(instance.sync(&material, MESH).unwrap().updated);
    assert!(!instance.sync(&material, MESH).unwrap().updated);
}

#[test]
fn the_first_valid_program_stays_in_use_until_its_replacement_is_ready() {
    let mut material = Material::default();
    let mut instance = MaterialInstance::default();
    let bad = material.begin_reload();
    material.finish_reload(bad, Err("not compiled".into()));
    assert_eq!(
        instance.sync(&material, MESH).unwrap_err(),
        SkipReason::NoMaterial
    );

    let v1 = material.begin_reload();
    material.finish_reload(v1, Ok(prepared("old")));
    assert_eq!(*instance.sync(&material, MESH).unwrap().program, "old");

    let v2 = material.begin_reload();
    assert_eq!(instance.sync(&material, MESH).unwrap().revision, v1);
    material.finish_reload(v2, Err("compile error".into()));
    assert_eq!(
        material.reload_state(),
        &ReloadState::Failed("compile error".into())
    );
    assert_eq!(*instance.sync(&material, MESH).unwrap().program, "old");

    let v3 = material.begin_reload();
    material.finish_reload(v3, Ok(prepared("new")));
    let draw = instance.sync(&material, MESH).unwrap();
    assert_eq!(draw.revision, v3);
    assert_eq!(*draw.program, "new");
    assert_eq!(material.reload_state(), &ReloadState::Idle);
}
