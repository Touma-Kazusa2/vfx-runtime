#![cfg(feature = "wgsl")]

use vfx_dynamic_material::material::{
    BindingKind, Material, MaterialInstance, ParameterLayout, PreparedMaterial, Scope, Texture,
    Value,
};

fn image(path: &str) -> Texture {
    Texture::Image {
        path: path.into(),
        srgb: false,
        mipmaps: false,
    }
}

#[test]
fn reflected_uniform_offsets_and_instance_stride_are_independent() {
    let mut layout = ParameterLayout::default();
    layout
        .define("gain", Scope::Material, Value::Float(0.5))
        .unwrap();
    layout
        .define("uv", Scope::Material, Value::Vec2([1., 2.]))
        .unwrap();
    layout
        .define("velocity", Scope::Instance, Value::Vec3([3., 4., 5.]))
        .unwrap();
    layout
        .define("age", Scope::Instance, Value::Float(6.))
        .unwrap();
    layout
        .define(
            "tint",
            Scope::Instance,
            Value::LinearRgba([7., 8., 9., 0.25]),
        )
        .unwrap();
    let shader = layout.compile(3).unwrap();
    assert_eq!(shader.group(), 3);
    assert_eq!(shader.uniform_size(), 16);
    assert_eq!(shader.instance_stride(), 32);
    let offsets = |scope| {
        shader
            .fields(scope)
            .iter()
            .map(|f| (f.offset, f.size))
            .collect::<Vec<_>>()
    };
    assert_eq!(offsets(Scope::Material), [(0, 4), (8, 8)]);
    assert_eq!(offsets(Scope::Instance), [(0, 12), (12, 4), (16, 16)]);
    let words = |bytes: &[u8]| {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|n| f32::from_le_bytes(*n))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        words(&shader.pack_uniforms(&layout).unwrap()),
        [0.5, 0., 1., 2.]
    );

    let material = publish(layout);
    let mut instance = MaterialInstance::default();
    let draw = instance.sync(&material, Default::default()).unwrap();
    let mut buffer = shader.instance_buffer(1).unwrap();
    assert!(buffer.write(0, &draw).unwrap());
    assert_eq!(words(buffer.bytes()), [3., 4., 5., 6., 7., 8., 9., 0.25]);
    shader.shader("@fragment fn shade() -> @location(0) vec4f { return instance_at(0u).tint * material.gain; }").unwrap();
}

fn publish(parameters: ParameterLayout) -> Material<()> {
    let mut material = Material::default();
    let request = material.begin_reload();
    material.finish_reload(
        request,
        Ok(PreparedMaterial {
            program: (),
            required: Default::default(),
            parameters,
        }),
    );
    material
}

#[test]
fn flush_coalesces_out_of_order_and_duplicate_writes_and_rejects_wrong_rows() {
    let mut layout = ParameterLayout::default();
    let key = layout
        .define("age", Scope::Instance, Value::Float(1.))
        .unwrap();
    let shader = layout.compile(0).unwrap();
    assert_eq!(shader.uniform_size(), 0);
    assert_eq!(shader.instance_stride(), 4);
    let mut rows = shader.instance_buffer(8).unwrap();
    let material = publish(layout);
    let mut instance = MaterialInstance::default();
    for i in [4, 1, 2, 0, 5] {
        assert!(
            rows.write(i, &instance.sync(&material, Default::default()).unwrap())
                .unwrap()
        );
    }
    instance.set(&key, Value::Float(2.)).unwrap();
    let draw = instance.sync(&material, Default::default()).unwrap();
    assert!(rows.write(1, &draw).unwrap());
    assert!(!rows.write(1, &draw).unwrap());
    assert!(rows.write(8, &draw).is_err());
    let mut calls = Vec::new();
    assert_eq!(
        rows.flush(|start, bytes| calls.push((start, bytes.len()))),
        20
    );
    assert_eq!(calls, [(0, 12), (16, 8)]);
    assert_eq!(rows.flush(|_, _| panic!()), 0);

    let mut wrong = ParameterLayout::default();
    wrong
        .define("speed", Scope::Instance, Value::Float(3.))
        .unwrap();
    let other = publish(wrong);
    assert!(
        rows.write(0, &instance.sync(&other, Default::default()).unwrap())
            .is_err()
    );
    assert_eq!(rows.flush(|_, _| panic!()), 0);
}

#[test]
fn optional_bindings_are_emitted_once_and_in_order() {
    for mask in 0..16 {
        let mut layout = ParameterLayout::default();
        let mut expected = Vec::new();
        if mask & 1 != 0 {
            layout
                .define_texture("curve", Texture::FloatLut(vec![0.2]))
                .unwrap();
            expected.push(BindingKind::FloatLut("curve".into()));
        }
        if mask & 2 != 0 {
            layout.define_texture("tex", image("cloud.png")).unwrap();
            expected.push(BindingKind::Texture2D("tex".into()));
            expected.push(BindingKind::Sampler);
        }
        if mask & 4 != 0 {
            layout
                .define("a", Scope::Material, Value::Float(1.))
                .unwrap();
        }
        if mask & 8 != 0 {
            layout
                .define("b", Scope::Instance, Value::Float(2.))
                .unwrap();
        }
        if mask & 4 != 0 {
            expected.push(BindingKind::Uniform);
        }
        if mask & 8 != 0 {
            expected.push(BindingKind::Instances);
        }
        let shader = layout.compile(2).unwrap();
        assert_eq!(shader.bindings().len(), expected.len());
        assert_eq!(
            shader.pack_uniforms(&layout).unwrap().len(),
            if mask & 4 == 0 { 0 } else { 16 }
        );
        for (index, kind) in expected.iter().enumerate() {
            assert_eq!(shader.bindings()[index].index, index as u32);
            assert_eq!(&shader.bindings()[index].kind, kind);
            assert_eq!(
                shader
                    .declarations()
                    .matches(&format!("@group(2) @binding({index})"))
                    .count(),
                1
            );
        }
    }
}

#[test]
fn shared_sampler_cannot_filter_a_float_lut_even_through_a_helper() {
    let mut layout = ParameterLayout::default();
    layout
        .define_texture("curve", Texture::FloatLut(vec![0., 1.]))
        .unwrap();
    layout
        .define_texture("color_map", image("color.png"))
        .unwrap();
    let shader = layout.compile(0).unwrap();
    let body = "
        fn fetch(t: texture_2d<f32>, s: sampler) -> vec4f {
            return textureSample(t, s, vec2f(0.5));
        }
        @fragment fn shade() -> @location(0) vec4f {
            return fetch(color_map, linear_sampler) * textureLoad(curve, vec2i(0), 0).r;
        }";
    shader.shader(body).unwrap();
    let err = shader
        .shader(&body.replace("fetch(color_map", "fetch(curve"))
        .unwrap_err();
    assert!(
        err.contains("curve") && err.contains("textureLoad"),
        "{err}"
    );
}

#[test]
fn value_and_asset_changes_reuse_the_interface_but_schema_changes_do_not() {
    let make = |path, value| {
        let mut layout = ParameterLayout::default();
        layout.define_texture("base", image(path)).unwrap();
        layout.define("gain", Scope::Material, value).unwrap();
        layout
    };
    let old = make("first", Value::Float(1.));
    let shader = old.compile(0).unwrap();
    let other_values = make("new", Value::Float(2.));
    assert!(shader.matches(&other_values));
    assert_eq!(
        &shader.pack_uniforms(&other_values).unwrap()[..4],
        &2f32.to_le_bytes()
    );
    assert!(
        shader
            .pack_uniforms(&make("new", Value::Vec2([2.; 2])))
            .is_err()
    );
    let mut changed = old.clone();
    changed.define_texture("extra", image("second")).unwrap();
    assert!(!shader.matches(&changed));
}

#[test]
fn rejects_names_that_change_the_shader_and_undeclared_bindings() {
    for name in [
        "struct",
        "9bad",
        "__hidden",
        "a: f32, b",
        "linear_sampler",
        "instance_rows",
    ] {
        let mut layout = ParameterLayout::default();
        layout
            .define(name, Scope::Material, Value::Float(1.))
            .unwrap();
        assert!(layout.compile(0).is_err(), "{name}");
    }
    let empty = ParameterLayout::default().compile(0).unwrap();
    assert!(
        empty
            .shader("@group(1) @binding(0) var bad: sampler; @compute @workgroup_size(1) fn go(){}")
            .is_err()
    );
    assert!(empty.shader("fn not_an_entry() {}").is_err());
}

#[test]
fn specialized_batch_hoists_defaults_and_reports_unplanned_overrides() {
    let mut layout = ParameterLayout::default();
    let gain = layout
        .define("gain", Scope::Instance, Value::Float(0.25))
        .unwrap();
    let t = layout
        .define("age", Scope::Instance, Value::Float(1.))
        .unwrap();
    layout
        .define("other", Scope::Instance, Value::Vec4([0.5; 4]))
        .unwrap();
    assert!(layout.compile_for_batch(0, &["misspelled"]).is_err());
    let compact = layout.compile_for_batch(0, &["age"]).unwrap();
    let dense = layout.compile(0).unwrap();
    let body = "@fragment fn shade() -> @location(0) vec4f { let p = instance_at(0u); return p.other * (p.gain + p.age); }";
    compact.shader(body).unwrap();
    dense.shader(body).unwrap();
    assert!(compact.matches(&layout));
    assert_eq!(compact.instance_stride(), 4);
    assert_eq!(dense.instance_stride(), 32);
    assert_eq!(
        &compact.pack_uniforms(&layout).unwrap()[..4],
        &0.25f32.to_le_bytes()
    );
    let material = publish(layout);
    let mut instance = MaterialInstance::default();
    let mut rows = compact.instance_buffer(1).unwrap();
    instance.set(&t, Value::Float(0.75)).unwrap();
    rows.write(0, &instance.sync(&material, Default::default()).unwrap())
        .unwrap();
    assert_eq!(rows.bytes(), &0.75f32.to_le_bytes());
    instance.set(&gain, Value::Float(0.)).unwrap();
    let draw = instance.sync(&material, Default::default()).unwrap();
    assert!(rows.write(0, &draw).unwrap_err().contains("gain"));
    assert!(dense.instance_buffer(1).unwrap().write(0, &draw).is_ok());
}
