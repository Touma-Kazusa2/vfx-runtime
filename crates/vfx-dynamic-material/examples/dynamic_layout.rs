//! 依次载入外部材质文件，观察同一个实例的参数如何随布局变化。
use std::{env, fs, path::PathBuf, process::ExitCode};
use vfx_dynamic_material::material::{
    Material, MaterialInstance, ParameterLayout, PreparedMaterial, ReloadState, Scope, Value,
    VertexAttributes,
};

fn main() -> ExitCode {
    let mut files: Vec<_> = env::args_os().skip(1).map(PathBuf::from).collect();
    if files.is_empty() {
        let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/data");
        files = vec![data.join("pulse.json"), data.join("flare.json")];
    }

    let mut material = Material::default();
    let mut instance = MaterialInstance::default();
    let mut status = ExitCode::SUCCESS;
    for path in files {
        let first = material.active().is_none();
        let request = material.begin_reload();
        let candidate = fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|source| ParameterLayout::from_json(&source))
            .map(|parameters| PreparedMaterial {
                // This CPU example uses the file name to identify the active program.
                program: path.clone(),
                required: VertexAttributes::default(),
                parameters,
            });
        material.finish_reload(request, candidate);
        if let ReloadState::Failed(error) = material.reload_state() {
            eprintln!("{} rejected: {error}", path.display());
            status = ExitCode::FAILURE;
        }
        let Some(active) = material.active() else {
            continue;
        };
        // Simulate one write by a game. Subsequent versions receive no new writes.
        if first
            && let Some((key, _)) = active
                .parameters
                .fields(Scope::Instance)
                .iter()
                .find(|(_, value)| matches!(value, Value::Float(_)))
        {
            instance.set(key, Value::Float(0.75)).unwrap();
            println!("override once: {} = 0.75", key.name());
        }

        let draw = instance
            .sync(&material, VertexAttributes::default())
            .unwrap();
        println!("active: {}", draw.program.display());
        for (key, value) in draw.layout.fields(Scope::Material) {
            println!("  shared {} = {value:?}", key.name());
        }
        for (slot, ((key, _), value)) in draw
            .layout
            .fields(Scope::Instance)
            .iter()
            .zip(draw.instance_values)
            .enumerate()
        {
            println!("  instance[{slot}] {} = {value:?}", key.name());
        }
    }
    status
}
