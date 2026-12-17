#![cfg(feature = "json")]

use vfx_dynamic_material::material::{ParameterLayout, Scope, Texture};

#[test]
fn textures_and_luts_are_material_owned_and_keep_sampling_metadata() {
    let source = r#"{"parameters":[
        {"name":"albedo","type":"texture2D","path":"a.png","srgb":true,"mipmaps":true},
        {"name":"curve","type":"floatLut","samples":[0.25,0.5,0.75]}
    ]}"#;
    let layout = ParameterLayout::from_json(source).unwrap();
    assert_eq!(layout.fields(Scope::Material).len(), 0);
    assert_eq!(layout.textures().len(), 2);
    assert!(matches!(
        layout.textures()[0].1,
        Texture::Image {
            srgb: true,
            mipmaps: true,
            ..
        }
    ));
    assert!(matches!(
        layout.textures()[1].1,
        Texture::FloatLut(ref values) if values == &[0.25,0.5,0.75]
    ));
}

#[test]
fn texture_and_lut_instance_scope_or_invalid_samples_are_rejected() {
    for source in [
        r#"{"parameters":[{"name":"tex","scope":"instance","type":"texture2D"}]}"#,
        r#"{"parameters":[{"name":"lut","type":"floatLut","samples":[]}]}"#,
        r#"{"parameters":[{"name":"lut","type":"floatLut","samples":[1,null]}]}"#,
    ] {
        assert!(ParameterLayout::from_json(source).is_err(), "{source}");
    }
}
