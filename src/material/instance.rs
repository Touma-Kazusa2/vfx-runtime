use super::{Material, Parameter, ParameterError, ParameterLayout, Revision, Scope, Value};
use std::ops::BitOr;

/// 材质需要或网格提供的顶点属性。用 `|` 组合。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VertexAttributes(u8);

impl VertexAttributes {
    pub const POSITION: Self = Self(1 << 0);
    pub const NORMAL: Self = Self(1 << 1);
    pub const UV0: Self = Self(1 << 2);
    pub const UV1: Self = Self(1 << 3);
    pub const TANGENT: Self = Self(1 << 4);
    pub const COLOR: Self = Self(1 << 5);
    pub const ALL: Self = Self(0b11_1111);

    pub fn contains(self, required: Self) -> bool {
        self.0 & required.0 == required.0
    }
}

impl BitOr for VertexAttributes {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// 本次没有可绘制的实例。宿主需要撤下之前的绘制记录。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    Disabled,
    NoMaterial,
    MissingAttributes(VertexAttributes),
}

/// 一次同步得到的完整绘制输入。程序与参数布局来自同一版本。
#[derive(Debug)]
pub struct Draw<'a, P> {
    pub revision: Revision,
    pub program: &'a P,
    /// 当前程序使用的布局。共享参数只存储在材质版本中。
    pub layout: &'a ParameterLayout,
    /// 与 `layout.fields(Scope::Instance)` 逐一对应，未使用的分量为零。
    pub instance_values: &'a [[f32; 4]],
    /// 自上次同步以来，实例重新变为可用、程序切换或参数有更新。
    /// 宿主重建缓冲区时可随时读取完整切片。
    pub updated: bool,
    #[cfg(feature = "wgsl")]
    overrides: &'a [Override],
}

#[cfg(feature = "wgsl")]
impl<P> Draw<'_, P> {
    pub(super) fn overridden_slots(&self) -> impl Iterator<Item = usize> + '_ {
        self.overrides.iter().filter_map(|entry| entry.slot)
    }
}

#[derive(Debug)]
struct Override {
    key: Parameter,
    value: Value,
    // Valid only for the currently bound revision. An absent field can return on reload.
    slot: Option<usize>,
}

/// 一个独立绘制实例。保存稀疏覆盖和本实例的 CPU 参数缓冲。
/// 实例与网格的关联由宿主管理，销毁实例时其缓存随之释放。
#[derive(Debug, Default)]
pub struct MaterialInstance {
    disabled: bool,
    overrides: Vec<Override>,
    bound: Option<Revision>,
    packed: Vec<[f32; 4]>,
    changed: bool,
}

impl MaterialInstance {
    /// 默认启用。禁用保留覆盖值，即使宿主暂停调用同步，重新启用也会完整发布。
    pub fn set_enabled(&mut self, enabled: bool) {
        self.disabled = !enabled;
        if self.disabled {
            self.bound = None;
        }
    }

    /// 返回覆盖值是否改变。相同句柄的重复写入复用原槽位。
    /// 当前版本缺少的字段保留在实例中，直到同名同类型字段再次出现或被重置。
    pub fn set(&mut self, key: &Parameter, value: Value) -> Result<bool, ParameterError> {
        key.validate_override(value)?;
        if let Some(entry) = self.overrides.iter_mut().find(|e| &e.key == key) {
            if entry.value == value {
                return Ok(false);
            }
            entry.value = value;
            if self.bound.is_some()
                && let Some(slot) = entry.slot
            {
                self.packed[slot] = value.slot();
                self.changed = true;
            }
        } else {
            self.overrides.push(Override {
                key: key.clone(),
                value,
                slot: None,
            });
            self.bound = None;
        }
        Ok(true)
    }

    /// 删除指定覆盖，下次同步使用生效版本的默认值。
    pub fn reset(&mut self, key: &Parameter) -> bool {
        let Some(index) = self.overrides.iter().position(|e| &e.key == key) else {
            return false;
        };
        self.overrides.swap_remove(index);
        self.bound = None;
        true
    }

    /// 根据当前网格和已生效的程序准备一次绘制。即使没有变化，也返回完整输入。
    pub fn sync<'a, P>(
        &'a mut self,
        material: &'a Material<P>,
        available: VertexAttributes,
    ) -> Result<Draw<'a, P>, SkipReason> {
        if self.disabled {
            return Err(SkipReason::Disabled);
        }
        let Some((revision, prepared)) = &material.active else {
            self.bound = None;
            return Err(SkipReason::NoMaterial);
        };
        if !available.contains(prepared.required) {
            self.bound = None;
            let missing = VertexAttributes(prepared.required.0 & !available.0);
            return Err(SkipReason::MissingAttributes(missing));
        }
        if self.bound != Some(*revision) {
            self.bind(&prepared.parameters);
            self.bound = Some(*revision);
            self.changed = true;
        }
        Ok(Draw {
            revision: *revision,
            program: &prepared.program,
            layout: &prepared.parameters,
            instance_values: &self.packed,
            updated: std::mem::take(&mut self.changed),
            #[cfg(feature = "wgsl")]
            overrides: &self.overrides,
        })
    }

    fn bind(&mut self, layout: &ParameterLayout) {
        let fields = layout.fields(Scope::Instance);
        self.packed.clear();
        self.packed
            .extend(fields.iter().map(|(_, value)| value.slot()));
        for entry in &mut self.overrides {
            entry.slot = fields.iter().position(|(key, _)| key == &entry.key);
            if let Some(slot) = entry.slot {
                self.packed[slot] = entry.value.slot();
            }
        }
    }
}
