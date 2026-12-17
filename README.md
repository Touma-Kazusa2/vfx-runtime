# VFX Runtime Workspace

这是特效运行时工作空间。可发布的动态材质库位于
[`crates/vfx-dynamic-material`](crates/vfx-dynamic-material)。

## 工作空间结构

- `crates/vfx-dynamic-material` 是不依赖 Bevy 的动态材质库。默认 feature 不启用 GPU、JSON 或预览依赖。
- `apps` 预留给运行时预览和编辑器宿主。
- `experiments` 用于实验，不作为发布库的一部分。

动态材质库的使用说明和验证命令见它自己的
[README](crates/vfx-dynamic-material/README.md)。
