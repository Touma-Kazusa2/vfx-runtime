//! 动态材质的版本切换和逐实例绘制准备。
//!
//! 宿主负责编译着色器和创建渲染资源。将已可用的程序句柄和对应的布局一起
//! 交给 [`Material::finish_reload`]。同一材质的每个网格分别调用
//! [`MaterialInstance::sync`]，网格不兼容只影响本次绘制。

#[cfg(feature = "gpu")]
mod gpu;
mod instance;
#[cfg(feature = "gpu")]
pub use gpu::{GpuBindings, ImageRequest};
#[cfg(feature = "json")]
mod json;
mod parameters;
#[cfg(feature = "wgsl")]
mod shader;
#[cfg(feature = "wgsl")]
pub use shader::{Binding, BindingKind, FieldLayout, InstanceBuffer, ShaderLayout};

pub use instance::{Draw, MaterialInstance, SkipReason, VertexAttributes};
pub use parameters::{
    NumericType, Parameter, ParameterError, ParameterLayout, Scope, Texture, Value,
};

use std::sync::atomic::{AtomicU64, Ordering};

/// 一次加载请求的标识。跨材质唯一，只在当前进程内有效。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Revision(u64);

impl Revision {
    fn next() -> Self {
        // Only ticket uniqueness matters. Committing a version requires &mut Material.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(
            NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .expect("material revision space exhausted"),
        )
    }
}

/// 最新加载请求的状态。准备中或失败时，旧版本仍可用于绘制。
#[derive(Debug, Default, PartialEq, Eq)]
pub enum ReloadState {
    #[default]
    Idle,
    Pending(Revision),
    Failed(String),
}

/// 一个完整的可绘制版本。`P` 由宿主提供，例如已就绪的管线句柄。
#[derive(Debug)]
pub struct PreparedMaterial<P> {
    pub program: P,
    pub required: VertexAttributes,
    pub parameters: ParameterLayout,
}

/// 共享材质。生效版本和最新加载请求各自独立。
#[derive(Debug)]
pub struct Material<P> {
    active: Option<(Revision, PreparedMaterial<P>)>,
    reload: ReloadState,
}

impl<P> Default for Material<P> {
    fn default() -> Self {
        Self {
            active: None,
            reload: ReloadState::Idle,
        }
    }
}

impl<P> Material<P> {
    /// 发起首次加载或热更新。所有更早的请求立即失效。
    #[must_use]
    pub fn begin_reload(&mut self) -> Revision {
        let revision = Revision::next();
        self.reload = ReloadState::Pending(revision);
        revision
    }

    /// 仅接收最新且仍在等待中的结果。返回值表示是否接收，包括编译失败。
    /// 失败只更新诊断。过期、重复或属于其他材质的结果直接丢弃。
    pub fn finish_reload(
        &mut self,
        revision: Revision,
        result: Result<PreparedMaterial<P>, String>,
    ) -> bool {
        if self.reload != ReloadState::Pending(revision) {
            return false;
        }
        self.reload = match result {
            Ok(prepared) => {
                self.active = Some((revision, prepared));
                ReloadState::Idle
            }
            Err(error) => ReloadState::Failed(error),
        };
        true
    }

    pub fn active(&self) -> Option<&PreparedMaterial<P>> {
        self.active.as_ref().map(|(_, prepared)| prepared)
    }

    pub fn active_revision(&self) -> Option<Revision> {
        self.active.as_ref().map(|(revision, _)| *revision)
    }

    pub fn reload_state(&self) -> &ReloadState {
        &self.reload
    }
}
