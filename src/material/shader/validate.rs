use super::{BindingKind, Block, FieldLayout, Fields, Scope, ShaderLayout};
use naga::{
    Module, TypeInner,
    valid::{Capabilities, ModuleInfo, ValidationFlags, Validator},
};

pub(super) fn name(name: &str) -> Result<(), String> {
    let reserved = [
        "material",
        "instance_rows",
        "instance_at",
        "InstanceRow",
        "Material",
        "Instance",
        "linear_sampler",
    ];
    if name.is_empty()
        || name == "_"
        || name.starts_with("__")
        || reserved.contains(&name)
        || naga::keywords::wgsl::RESERVED.contains(&name)
        || !name
            .bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || i > 0 && b.is_ascii_digit())
    {
        return Err(format!("invalid or reserved WGSL parameter name: {name}"));
    }
    Ok(())
}

fn parse(source: &str) -> Result<Module, String> {
    naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))
}

fn validate(module: &Module, source: &str) -> Result<ModuleInfo, String> {
    Validator::new(ValidationFlags::all(), Capabilities::default())
        .validate(module)
        .map_err(|e| e.emit_to_string(source))
}

pub(super) fn reflect(
    shared: Fields<'_>,
    local: Fields<'_>,
    declarations: &str,
) -> Result<(Block, Block), String> {
    let module = parse(declarations)?;
    validate(&module, declarations)?;
    let mut sizes = naga::proc::Layouter::default();
    sizes.update(module.to_ctx()).map_err(|e| e.to_string())?;

    // Reflect the actual resource type, including WGSL's array stride for storage.
    let block = |scope, fields: Fields<'_>, variable: &str| -> Result<Block, String> {
        if fields.is_empty() {
            return Ok(Block::default());
        }
        let (_, var) = module
            .global_variables
            .iter()
            .find(|(_, v)| v.name.as_deref() == Some(variable))
            .ok_or_else(|| format!("missing generated variable {variable}"))?;
        let (ty, size) = match module.types[var.ty].inner {
            TypeInner::Array { base, stride, .. } if scope == Scope::Instance => (base, stride),
            TypeInner::Struct { span, .. } if scope == Scope::Material => {
                (var.ty, span.next_multiple_of(16))
            }
            _ => return Err(format!("unexpected type for {variable}")),
        };
        let TypeInner::Struct { members, .. } = &module.types[ty].inner else {
            return Err(format!("{variable} needs a structure"));
        };
        if members.len() != fields.len() {
            return Err(format!("field count mismatch in {variable}"));
        }
        let mut reflected = Vec::with_capacity(fields.len());
        for (member, (source_index, key)) in members.iter().zip(fields) {
            if member.name.as_deref() != Some(key.name()) {
                return Err(format!("reflection mismatch at {}", key.name()));
            }
            reflected.push(FieldLayout {
                parameter: (*key).clone(),
                source_index: *source_index,
                offset: member.offset,
                size: sizes[member.ty].size,
            });
        }
        Ok(Block {
            fields: reflected,
            size,
        })
    };
    Ok((
        block(Scope::Material, shared, "material")?,
        block(Scope::Instance, local, "instance_rows")?,
    ))
}

impl ShaderLayout {
    /// 在编译产物前拼接布局声明。传入的宿主 WGSL 需自带入口点。
    /// 此入口用于独立材质着色器，资源只允许来自本布局。
    pub fn shader(&self, body: &str) -> Result<String, String> {
        let source = format!("{}\n{body}", self.declarations());
        let module = parse(&source)?;
        let info = validate(&module, &source)?;
        if module.entry_points.is_empty() {
            return Err("WGSL has no entry point".into());
        }
        // Declarations are prepended above, so no existing slot can be replaced.
        let count = module
            .global_variables
            .iter()
            .filter(|(_, var)| var.binding.is_some())
            .count();
        if count != self.bindings.len() {
            return Err("extra shader bindings are not part of the material layout".into());
        }
        for index in 0..module.entry_points.len() {
            for pair in &info.get_entry_point(index).sampling_set {
                let image = &module.global_variables[pair.image];
                if let Some(slot) = &image.binding
                    && let Some(binding) = self.bindings.get(slot.binding as usize)
                    && let BindingKind::FloatLut(name) = &binding.kind
                {
                    return Err(format!(
                        "{name}: floatLut uses unfilterable R32Float, read it with textureLoad"
                    ));
                }
            }
        }
        Ok(source)
    }
}
