# bevy-vfx-material

Bevy 0.20 的动态材质宿主适配层。

当前版本负责把 `vfx-dynamic-material` 接入 Bevy 的资产和 ECS 生命周期。它提供：

- `DynamicMaterialAsset`，从 `.vfxmat` 文件加载参数布局
- `DynamicMaterialInstance`，保存独立实例覆盖和当前打包值
- `DynamicMaterialRuntime`，管理材质版本和失败状态
- 基于 `App::update` 的确定性同步系统

当前实现先固定在主世界 CPU seam，尚未接入 Bevy RenderApp 的动态管线和窗口绘制。这样可以先验证资产加载、热更新和实例匹配接口，再把 GPU 资源缓存接入独立的渲染模块。

运行测试：

```powershell
cargo test -p bevy-vfx-material --locked
```

运行无窗口宿主预览：

```powershell
cargo run -p runtime-preview --offline
```
