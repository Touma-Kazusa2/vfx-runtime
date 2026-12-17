# vfx-dynamic-material

从零实现的特效运行时，供游戏播放和编辑器预览共用。

第一阶段实现动态材质的 CPU 逻辑，包括数值参数布局、实例覆盖、网格兼容性和热更新。核心模块默认无外部依赖。启用 `json` 后可直接读外部材质文件中的数值参数。旧工程不参与构建。

## 运行动态布局示例

```powershell
cargo run --locked --example dynamic_layout --features json
```

示例在同一进程中依次读取 [pulse.json](examples/data/pulse.json) 和 [flare.json](examples/data/flare.json)。只在首次载入后将首个实例浮点字段设为 0.75。第二次载入会删除、增加和重排字段。

| 文件 | 材质共享值 | 实例参数 0 | 实例参数 1 | 实例参数 2 |
| --- | --- | --- | --- | --- |
| pulse.json | intensity = 1.5 | dissolve = 0.75 | uv_offset | — |
| flare.json | intensity = 3 | tint | dissolve = 0.75 | direction |

也可以在命令末尾加 `-- file1.json file2.json`，按顺序加载自己的文件。读取发生在运行时，替换文件内容无需重新编译 Rust。示例用文件名标识当前程序，输出 CPU 数据。某个文件加载失败时会显示错误、沿用上一版并继续处理后续文件，最终返回非零退出码。

## 参数与版本

- [ParameterLayout](src/material/parameters.rs) 可由代码调用 `define` 构建，也可用 [from_json](src/material/json.rs) 从外部声明构建。字段名、数量、类型、顺序、默认值和作用域均在运行时确定。支持 `float`、`vec2`、`vec3`、`vec4` 和明确声明 `"space": "linear"` 的 `color`。缺省作用域为 `material`，只有 `instance` 字段可逐实例覆盖。
- [Material](src/material/mod.rs) 用 `begin_reload` 标记一次请求。宿主应在程序及其布局均已就绪时调用 `finish_reload`。仅最新请求可以提交。编译失败保留原版与诊断，过期或重复结果直接丢弃。
- [MaterialInstance](src/material/instance.rs) 按名称、作用域和类型匹配覆盖值。参数被删除或改型时，旧值暂时保留，只有完全匹配的声明重新出现才会恢复。调用 `reset` 可移除覆盖。实例重新启用后从当前状态完整同步。
- 调用 `sync` 时传入当前网格属性。缺少所需属性时只跳过该实例，宿主应撤下对应绘制。下一次同步会重新检查兼容性。正常返回的 `Draw` 同时借用生效程序、布局和实例数据。每个实例数值字段在 CPU 缓冲中占 4 个浮点数，字段数量和索引由当前布局决定。`updated` 仅表示相对上次同步有更新，宿主可随时读取完整数据重建缓冲。

当前解析 JSON 的 parameters 数组，支持数值、图片、浮点 LUT 和 sRGB/线性色彩。纹理只允许材质共享作用域，LUT 在 WGSL 中只能用 textureLoad。尚未接入 Bevy、文件监听和自动资产缓存。GPU 适配已提供 wgpu 绑定和无窗口读回示例。

## 验证

```powershell
cargo fmt --all --check
cargo test --workspace --locked
cargo test --workspace --locked --all-features
cargo +1.100.0 clippy --workspace --all-targets --all-features --locked -- -D warnings
```

## 相对旧实现的优化

这是新接口，不承担旧库的 API 或数据结构兼容。比较只测材质实例的 CPU 参数处理，不包含 Bevy 排队、着色器编译和整帧渲染。

在同一台 AMD Ryzen 9 9955HX、4096 个实例、48 帧、11 次取中位数的临时对照程序中，旧库的 JSON 查找、字段 ID 分配和整行打包，与本库的参数句柄、类型匹配和脏行合并结果如下：

| 场景 | 旧实现 | 新实现 | CPU 参数处理加速 | 实际上传字节 |
| --- | ---: | ---: | ---: | ---: |
| 只有年龄变化 | 0.522 ms/frame | 0.042 ms/frame | 约 12 倍 | 96 KiB → 16 KiB |
| 年龄和颜色都变化 | 1.148 ms/frame | 0.079 ms/frame | 约 14 倍 | 176 KiB → 128 KiB |
| 所有值不变 | 0.850 ms/frame | 0.045 ms/frame | 约 19 倍 | 0 → 0 |
| 16 个字段只变一个 | 0.543 ms/frame | 0.105 ms/frame | 约 5 倍 | 96 KiB → 256 KiB |
| 16 个字段只变一个，紧凑批次 | 0.560 ms/frame | 0.049 ms/frame | 约 11 倍 | 96 KiB → 16 KiB |

通用布局允许每个实例覆盖任意字段，稀疏材质会为每行保留完整布局。已知变化字段时可用 compile_for_batch，把其余默认值放入共享区。后续可以按材质生命周期自动选择批次，而不是要求游戏逐个指定。

这些数字是本机 debug=0 的 CPU 微基准，用于比较结构性开销。它们不代表 GPU 帧率，也没有把旧库的 Bevy 渲染阶段算进去。基准程序在临时对照目录执行，未加入新工程。

## GPU 预览验证

有 NVIDIA Vulkan 适配器时，可以运行：

    cargo run --locked --offline --example gpu_readback --features preview

示例创建一个 1×1 图片、一个不可过滤的 R32Float LUT 和两个实例，在通用布局与紧凑布局下各绘制一次，再读回像素。它验证了图片采样器、LUT textureLoad、实例行上传和 WGSL 绑定编号。当前机器的 Vulkan loader 有 AMD 驱动清单警告，但 NVIDIA 适配器创建和两种布局的读回均通过。
