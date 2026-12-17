use std::fmt;
use std::sync::Arc;

/// 共享参数由材质版本持有。实例参数允许每个绘制对象独立覆盖。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "json",
    derive(serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum Scope {
    Material,
    Instance,
}

/// 数值类型属于布局，字段的具体值不参与类型匹配。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NumericType {
    Float,
    Vec2,
    Vec3,
    Vec4,
    LinearRgba,
}

/// 图片由宿主按名称或相对路径解析。LUT 为一行不可过滤的 R32Float 数据。
#[derive(Clone, Debug, PartialEq)]
pub enum Texture {
    Image {
        path: String,
        srgb: bool,
        mipmaps: bool,
    },
    FloatLut(Vec<f32>),
}

/// 数值参数。颜色使用线性 RGBA，支持超过 1 的 HDR 数值。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    LinearRgba([f32; 4]),
}

impl Value {
    pub fn kind(self) -> NumericType {
        match self {
            Self::Float(_) => NumericType::Float,
            Self::Vec2(_) => NumericType::Vec2,
            Self::Vec3(_) => NumericType::Vec3,
            Self::Vec4(_) => NumericType::Vec4,
            Self::LinearRgba(_) => NumericType::LinearRgba,
        }
    }

    /// 编码成 CPU 参数缓冲中的四浮点槽。
    pub fn slot(self) -> [f32; 4] {
        match self {
            Self::Float(x) => [x, 0., 0., 0.],
            Self::Vec2([x, y]) => [x, y, 0., 0.],
            Self::Vec3([x, y, z]) => [x, y, z, 0.],
            Self::Vec4(v) | Self::LinearRgba(v) => v,
        }
    }

    fn validate(self) -> Result<(), ParameterError> {
        if self.slot().into_iter().all(f32::is_finite) {
            Ok(())
        } else {
            Err(ParameterError::NonFinite)
        }
    }
}

/// 由布局声明生成的句柄。名称、作用域和类型相同的字段在重排后仍然匹配。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Parameter {
    name: Arc<str>,
    scope: Scope,
    kind: NumericType,
}

impl Parameter {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn kind(&self) -> NumericType {
        self.kind
    }

    pub(super) fn validate_override(&self, value: Value) -> Result<(), ParameterError> {
        if self.scope != Scope::Instance {
            return Err(ParameterError::MaterialScope);
        }
        if value.kind() != self.kind {
            return Err(ParameterError::TypeMismatch);
        }
        value.validate()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterError {
    EmptyName,
    EmptyLut,
    DuplicateName,
    MaterialScope,
    TypeMismatch,
    NonFinite,
}

impl fmt::Display for ParameterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyName => "parameter name cannot be empty",
            Self::EmptyLut => "floatLut requires at least one sample",
            Self::DuplicateName => "parameter name already exists in this layout",
            Self::MaterialScope => "a shared material field cannot be overridden by an instance",
            Self::TypeMismatch => "value does not match the declared parameter type",
            Self::NonFinite => "parameter values must be finite",
        })
    }
}

impl std::error::Error for ParameterError {}

/// 运行时声明的字段。每个作用域分别按声明顺序排列，字段名称在同一材质内唯一。
#[derive(Clone, Debug, Default)]
pub struct ParameterLayout {
    material: Vec<(Parameter, Value)>,
    instance: Vec<(Parameter, Value)>,
    textures: Vec<(String, Texture)>,
}

impl ParameterLayout {
    /// 声明一个字段。返回的实例字段句柄可直接缓存，用于每帧写入。
    pub fn define(
        &mut self,
        name: &str,
        scope: Scope,
        default: Value,
    ) -> Result<Parameter, ParameterError> {
        self.check_name(name)?;
        default.validate()?;
        let key = Parameter {
            name: name.into(),
            scope,
            kind: default.kind(),
        };
        let fields = match scope {
            Scope::Material => &mut self.material,
            Scope::Instance => &mut self.instance,
        };
        fields.push((key.clone(), default));
        Ok(key)
    }

    fn check_name(&self, name: &str) -> Result<(), ParameterError> {
        if name.trim().is_empty() {
            return Err(ParameterError::EmptyName);
        }
        if self.get(name).is_some() || self.textures.iter().any(|(n, _)| n == name) {
            return Err(ParameterError::DuplicateName);
        }
        Ok(())
    }

    /// 纹理和查找表在同一材质的所有实例间共享，与数值字段共用名称空间。
    pub fn define_texture(&mut self, name: &str, texture: Texture) -> Result<(), ParameterError> {
        self.check_name(name)?;
        if let Texture::FloatLut(samples) = &texture {
            if samples.is_empty() {
                return Err(ParameterError::EmptyLut);
            }
            if !samples.iter().all(|x| x.is_finite()) {
                return Err(ParameterError::NonFinite);
            }
        }
        self.textures.push((name.into(), texture));
        Ok(())
    }

    pub fn textures(&self) -> &[(String, Texture)] {
        &self.textures
    }

    /// 按名称取得数值字段。纹理声明可用 [`Self::textures`] 查询。
    pub fn get(&self, name: &str) -> Option<&Parameter> {
        self.instance
            .iter()
            .chain(&self.material)
            .map(|(key, _)| key)
            .find(|key| key.name() == name)
    }

    /// 按槽位顺序提供字段和默认值，供宿主生成相匹配的程序。
    pub fn fields(&self, scope: Scope) -> &[(Parameter, Value)] {
        match scope {
            Scope::Material => &self.material,
            Scope::Instance => &self.instance,
        }
    }
}
