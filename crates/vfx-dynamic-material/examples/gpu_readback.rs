#![cfg(feature = "preview")]
mod support;

use support::Headless;
use vfx_dynamic_material::material::{
    GpuBindings, Material, MaterialInstance, ParameterLayout, PreparedMaterial, Scope, Texture,
    Value, VertexAttributes,
};
use vfx_dynamic_material::preview::block_on;

fn assert_pixel(image: &image::RgbaImage, x: u32, expected: [u8; 4]) {
    assert_eq!(image.get_pixel(x, 0).0, expected, "pixel {x}");
}

fn material(layout: ParameterLayout) -> Material<()> {
    let mut m = Material::default();
    let r = m.begin_reload();
    m.finish_reload(
        r,
        Ok(PreparedMaterial {
            program: (),
            required: VertexAttributes::default(),
            parameters: layout,
        }),
    );
    m
}

fn run(specialized: bool) -> Result<(), String> {
    let gpu = Headless::open()?;
    let mut layout = ParameterLayout::default();
    layout
        .define(
            "base",
            Scope::Material,
            Value::LinearRgba([0.1, 0.2, 0.3, 1.]),
        )
        .unwrap();
    let gain = layout
        .define("gain", Scope::Instance, Value::Float(0.))
        .unwrap();
    layout
        .define("unused", Scope::Instance, Value::Float(0.5))
        .unwrap();
    layout
        .define_texture("curve", Texture::FloatLut(vec![0.25, 0.75]))
        .unwrap();
    layout
        .define_texture(
            "color_map",
            Texture::Image {
                path: "host".into(),
                srgb: false,
                mipmaps: false,
            },
        )
        .unwrap();
    let shader = if specialized {
        layout.compile_for_batch(0, &["gain"]).unwrap()
    } else {
        layout.compile(0).unwrap()
    };
    let mut bindings = block_on(GpuBindings::new(
        &gpu.device,
        &gpu.queue,
        shader,
        &layout,
        2,
        |request| {
            let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 255]));
            if request.name == "color_map" {
                Ok(gpu.image(&image, request.srgb))
            } else {
                Err(format!("unexpected image {}", request.name))
            }
        },
    ))?;
    let material = material(layout);
    let mut first = MaterialInstance::default();
    let mut second = MaterialInstance::default();
    first.set(&gain, Value::Float(0.25)).unwrap();
    second.set(&gain, Value::Float(0.75)).unwrap();
    let d1 = first.sync(&material, Default::default()).unwrap();
    let d2 = second.sync(&material, Default::default()).unwrap();
    bindings.write_instance(0, &d1)?;
    bindings.write_instance(1, &d2)?;
    bindings.flush(&gpu.queue);
    let fragment = if specialized {
        "@fragment fn fragment(input:Quad) -> @location(0) vec4f {
            let p=instance_at(input.index);
            return vec4f(p.gain, p.unused, textureLoad(curve,vec2i(i32(input.uv.x)),0).r, 1.0) * vec4f(textureSample(color_map,linear_sampler,input.uv).rgb, 1.0);
        }"
    } else {
        "@fragment fn fragment(input:Quad) -> @location(0) vec4f {
            let p=instance_rows[input.index];
            return vec4f(p.gain, p.unused, textureLoad(curve,vec2i(i32(input.uv.x)),0).r, 1.0) * vec4f(textureSample(color_map,linear_sampler,input.uv).rgb, 1.0);
        }"
    };
    let pipeline = gpu.pipeline(&bindings, fragment, 2)?;
    let pixels = gpu.pixels(&pipeline, &bindings, 2, 2, 1)?;
    assert_pixel(&pixels, 0, [2, 10, 7, 255]);
    assert_pixel(&pixels, 1, [7, 10, 7, 255]);
    Ok(())
}

fn main() {
    if let Err(error) = run(false).and_then(|_| run(true)) {
        eprintln!("GPU readback skipped or failed: {error}");
        std::process::exit(2);
    }
}
