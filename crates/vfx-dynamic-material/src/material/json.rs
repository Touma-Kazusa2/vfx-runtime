//! JSON 只在加载时解析，所有字段与代码构建共用相同的布局校验。
use super::{ParameterLayout, Scope, Texture, Value};
use serde::Deserialize;

#[derive(Deserialize)]
struct Document {
    parameters: Vec<Field>,
}

#[derive(Deserialize)]
struct Field {
    name: String,
    #[serde(default = "material_scope")]
    scope: Scope,
    #[serde(flatten)]
    default: Declaration,
}

fn material_scope() -> Scope {
    Scope::Material
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Declaration {
    Float {
        value: f32,
    },
    Vec2 {
        value: [f32; 2],
    },
    Vec3 {
        value: [f32; 3],
    },
    Vec4 {
        value: [f32; 4],
    },
    Color {
        value: [f32; 4],
        space: String,
    },
    #[serde(rename = "texture2D")]
    Image {
        #[serde(default)]
        path: String,
        #[serde(default)]
        srgb: bool,
        #[serde(default)]
        mipmaps: bool,
    },
    #[serde(rename = "floatLut")]
    Lut {
        samples: Vec<f32>,
    },
}

impl ParameterLayout {
    /// 从材质 JSON 的 `parameters` 数组加载布局。缺省作用域为材质共享。
    /// 颜色须显式指定 linear 或 srgb。遇到不支持的参数会拒绝整个候选布局。
    /// 着色器路径及渲染配置由宿主读取。
    pub fn from_json(source: &str) -> Result<Self, String> {
        let doc: Document = serde_json::from_str(source).map_err(|e| e.to_string())?;
        let mut layout = Self::default();
        for field in doc.parameters {
            let name = &field.name;
            let texture = |layout: &mut Self, resource| {
                if field.scope != Scope::Material {
                    return Err(format!("{name}: textures require material scope"));
                }
                layout
                    .define_texture(name, resource)
                    .map_err(|e| format!("{name}: {e}"))
            };
            let value = match field.default {
                Declaration::Float { value } => Value::Float(value),
                Declaration::Vec2 { value } => Value::Vec2(value),
                Declaration::Vec3 { value } => Value::Vec3(value),
                Declaration::Vec4 { value } => Value::Vec4(value),
                Declaration::Color { value, space } if space == "linear" => {
                    Value::LinearRgba(value)
                }
                Declaration::Color { mut value, space } if space == "srgb" => {
                    if !value.iter().all(|n| (0.0..=1.0).contains(n)) {
                        return Err(format!("{name}: sRGB values must be in [0,1]"));
                    }
                    for c in &mut value[..3] {
                        *c = if *c <= 0.04045 {
                            *c / 12.92
                        } else {
                            ((*c + 0.055) / 1.055).powf(2.4)
                        };
                    }
                    Value::LinearRgba(value)
                }
                Declaration::Color { .. } => {
                    return Err(format!("{name}: expected linear or srgb"));
                }
                Declaration::Image {
                    path,
                    srgb,
                    mipmaps,
                } => {
                    texture(
                        &mut layout,
                        Texture::Image {
                            path,
                            srgb,
                            mipmaps,
                        },
                    )?;
                    continue;
                }
                Declaration::Lut { samples } => {
                    texture(&mut layout, Texture::FloatLut(samples))?;
                    continue;
                }
            };
            layout
                .define(&field.name, field.scope, value)
                .map_err(|e| format!("{}: {e}", field.name))?;
        }
        Ok(layout)
    }
}
