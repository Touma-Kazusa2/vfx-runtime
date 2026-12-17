//! 从同一张绑定表发射 WGSL 与设备布局。字段偏移取自 Naga 对生成代码的解析结果。
mod rows;
mod validate;
pub use rows::InstanceBuffer;

use super::{NumericType, Parameter, ParameterLayout, Scope, Texture};
use std::{fmt::Write, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingKind {
    Texture2D(String),
    FloatLut(String),
    Sampler,
    Uniform,
    Instances,
}

/// 编号只在编译时分配一次，实际绑定时直接使用该编号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub index: u32,
    pub kind: BindingKind,
}

/// 字段在物理缓冲区内的偏移和长度，单位为字节。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldLayout {
    pub parameter: Parameter,
    /// 在原始声明作用域内的索引，批次专用布局仍保留这个来源。
    pub source_index: usize,
    pub offset: u32,
    pub size: u32,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Block {
    fields: Vec<FieldLayout>,
    size: u32,
}

// Logical instance fields remain visible in WGSL regardless of physical placement.
#[derive(Debug)]
struct InstancePlan {
    row: Block,
    columns: Vec<(Parameter, bool)>,
}

impl InstancePlan {
    fn matches(&self, layout: &ParameterLayout) -> bool {
        self.columns
            .iter()
            .map(|(key, _)| key)
            .eq(layout.fields(Scope::Instance).iter().map(|(key, _)| key))
    }
}

/// 编译后的材质接口。包含结构信息，不保留纹理内容、路径或数值。
#[derive(Debug)]
pub struct ShaderLayout {
    group: u32,
    bindings: Vec<Binding>,
    uniform: Block,
    instances: Arc<InstancePlan>,
    declarations: String,
}

impl NumericType {
    fn wgsl(self) -> &'static str {
        match self {
            Self::Float => "f32",
            Self::Vec2 => "vec2<f32>",
            Self::Vec3 => "vec3<f32>",
            Self::Vec4 | Self::LinearRgba => "vec4<f32>",
        }
    }
}

impl ParameterLayout {
    /// 编译一个材质资源组。独立程序通常用组 0。宿主可指定其他组号。
    pub fn compile(&self, group: u32) -> Result<ShaderLayout, String> {
        self.compile_fields(group, None)
    }

    /// 专用于可变字段集合固定的批次。没有列入 varying 的实例字段使用共享默认值。
    /// 每个批次选择一次，避免每帧重新编译。需要任意覆盖时使用 [`Self::compile`]。
    pub fn compile_for_batch(&self, group: u32, varying: &[&str]) -> Result<ShaderLayout, String> {
        if varying.is_empty() {
            return Err("a specialized batch needs at least one varying instance field".into());
        }
        for name in varying {
            if self.get(name).is_none_or(|k| k.scope() != Scope::Instance) {
                return Err(format!("{name}: expected an instance field"));
            }
        }
        self.compile_fields(group, Some(varying))
    }

    fn compile_fields(&self, group: u32, varying: Option<&[&str]>) -> Result<ShaderLayout, String> {
        let mut bindings = Vec::new();
        let mut add = |kind| {
            bindings.push(Binding {
                index: bindings.len() as u32,
                kind,
            });
        };
        let mut sampler = false;
        for (name, resource) in self.textures() {
            validate::name(name)?;
            match resource {
                Texture::Image { .. } => {
                    sampler = true;
                    add(BindingKind::Texture2D(name.clone()));
                }
                Texture::FloatLut(_) => add(BindingKind::FloatLut(name.clone())),
            }
        }
        if sampler {
            add(BindingKind::Sampler);
        }
        let mut shared: Vec<_> = self
            .fields(Scope::Material)
            .iter()
            .enumerate()
            .map(|(index, (field, _))| (index, field))
            .collect();
        let mut local = Vec::new();
        let mut columns = Vec::new();
        for (index, (field, _)) in self.fields(Scope::Instance).iter().enumerate() {
            let per_row = varying.is_none_or(|names| names.contains(&field.name()));
            columns.push((field.clone(), per_row));
            if per_row {
                local.push((index, field));
            } else {
                shared.push((index, field));
            }
        }
        for (_, field) in shared.iter().chain(&local) {
            validate::name(field.name())?;
        }
        if !shared.is_empty() {
            add(BindingKind::Uniform);
        }
        if !local.is_empty() {
            add(BindingKind::Instances);
        }
        let declarations = emit(group, &bindings, &shared, &local, &columns);
        let (uniform, row) = validate::reflect(&shared, &local, &declarations)?;
        Ok(ShaderLayout {
            group,
            bindings,
            uniform,
            instances: Arc::new(InstancePlan { row, columns }),
            declarations,
        })
    }
}

type Fields<'a> = &'a [(usize, &'a Parameter)];

fn emit(
    group: u32,
    bindings: &[Binding],
    shared: Fields<'_>,
    local: Fields<'_>,
    columns: &[(Parameter, bool)],
) -> String {
    let mut out = String::new();
    let specialized = local.len() < columns.len();
    for Binding { index, kind } in bindings {
        let slot = format!("@group({group}) @binding({index})");
        match kind {
            BindingKind::Texture2D(name) | BindingKind::FloatLut(name) => {
                writeln!(out, "{slot} var {name}: texture_2d<f32>;").unwrap();
            }
            BindingKind::Sampler => writeln!(out, "{slot} var linear_sampler: sampler;").unwrap(),
            BindingKind::Uniform | BindingKind::Instances => {
                let (fields, ty, declaration) = match kind {
                    BindingKind::Uniform => (shared, "Material", "var<uniform> material: Material"),
                    _ if specialized => (
                        local,
                        "InstanceRow",
                        "var<storage, read> instance_rows: array<InstanceRow>",
                    ),
                    _ => (
                        local,
                        "Instance",
                        "var<storage, read> instance_rows: array<Instance>",
                    ),
                };
                writeln!(out, "struct {ty} {{").unwrap();
                for (_, key) in fields {
                    writeln!(out, "    {}: {},", key.name(), key.kind().wgsl()).unwrap();
                }
                writeln!(out, "}}\n{slot} {declaration};").unwrap();
            }
        }
    }
    if specialized {
        out.push_str("struct Instance {\n");
        for (key, _) in columns {
            writeln!(out, "    {}: {},", key.name(), key.kind().wgsl()).unwrap();
        }
        out.push_str("}\nfn instance_at(i: u32) -> Instance {\n    return Instance(\n");
        for (key, per_row) in columns {
            let source = if *per_row {
                "instance_rows[i]"
            } else {
                "material"
            };
            writeln!(out, "        {source}.{},", key.name()).unwrap();
        }
        out.push_str("    );\n}\n");
    } else if !local.is_empty() {
        out.push_str("fn instance_at(i: u32) -> Instance { return instance_rows[i]; }\n");
    }
    out
}

impl ShaderLayout {
    pub fn group(&self) -> u32 {
        self.group
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// 按物理缓冲区枚举字段。批次的共享区可能含有来自实例作用域的默认值。
    pub fn fields(&self, scope: Scope) -> &[FieldLayout] {
        match scope {
            Scope::Material => &self.uniform.fields,
            Scope::Instance => &self.instances.row.fields,
        }
    }

    /// uniform 缓冲区长度，按 16 字节补齐。没有共享字段时为 0。
    pub fn uniform_size(&self) -> u32 {
        self.uniform.size
    }

    /// 一行实例数据的字节数。没有实例字段时为 0。
    pub fn instance_stride(&self) -> u32 {
        self.instances.row.size
    }

    /// 不包含入口点或宿主输入类型的 WGSL 声明，可用于其他渲染路径。
    pub fn declarations(&self) -> &str {
        &self.declarations
    }

    /// 结构相同的布局可以复用程序。值、图片内容和 LUT 宽度不参与比较。
    pub fn matches(&self, layout: &ParameterLayout) -> bool {
        let resources = self.bindings.iter().filter_map(|b| match &b.kind {
            BindingKind::Texture2D(name) => Some((name, false)),
            BindingKind::FloatLut(name) => Some((name, true)),
            _ => None,
        });
        self.uniform
            .fields
            .iter()
            .map(|f| &f.parameter)
            .filter(|key| key.scope() == Scope::Material)
            .eq(layout.fields(Scope::Material).iter().map(|(key, _)| key))
            && self.instances.matches(layout)
            && resources.eq(layout
                .textures()
                .iter()
                .map(|(k, v)| (k, matches!(v, Texture::FloatLut(_)))))
    }

    /// 使用编译时反射得到的偏移编码共享值。填充字节始终为零。
    pub fn pack_uniforms(&self, layout: &ParameterLayout) -> Result<Vec<u8>, String> {
        if !self.matches(layout) {
            return Err("material fields or resource layout changed, recompile the layout".into());
        }
        let mut bytes = vec![0; self.uniform.size as usize];
        for field in &self.uniform.fields {
            let value = layout.fields(field.parameter.scope())[field.source_index].1;
            let start = field.offset as usize;
            let dst = &mut bytes[start..start + field.size as usize];
            for (word, component) in dst.as_chunks_mut::<4>().0.iter_mut().zip(value.slot()) {
                word.copy_from_slice(&component.to_le_bytes());
            }
        }
        Ok(bytes)
    }
}
