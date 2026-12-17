//! wgpu 适配。布局描述、资源创建和绑定均以 ShaderLayout 的绑定表为准。
use super::{BindingKind, Draw, InstanceBuffer, ParameterLayout, ShaderLayout, Texture};
use wgpu::util::DeviceExt;

impl ShaderLayout {
    /// 按设备限制预检单个材质组。其他组占用的预算由宿主在创建管线时检查。
    pub fn check_limits(
        &self,
        limits: &wgpu::Limits,
        layout: &ParameterLayout,
        rows: u32,
    ) -> Result<(), String> {
        if !self.matches(layout) {
            return Err("material layout changed, recompile before binding".into());
        }
        if self.group() >= limits.max_bind_groups
            || self.bindings().len() > limits.max_bindings_per_bind_group as usize
        {
            return Err("material exceeds bind group limits".into());
        }
        if layout.textures().len() > limits.max_sampled_textures_per_shader_stage as usize {
            return Err("material exceeds sampled texture limit".into());
        }
        for (name, texture) in layout.textures() {
            match texture {
                Texture::FloatLut(data)
                    if data.len() > limits.max_texture_dimension_2d as usize =>
                {
                    return Err(format!("{name}: floatLut exceeds maximum texture width"));
                }
                Texture::Image { .. } if limits.max_samplers_per_shader_stage == 0 => {
                    return Err(format!("{name}: device has no sampler slot"));
                }
                _ => {}
            }
        }
        let uniform = u64::from(self.uniform_size());
        if uniform > 0
            && (limits.max_uniform_buffers_per_shader_stage == 0
                || uniform
                    > limits
                        .max_uniform_buffer_binding_size
                        .min(limits.max_buffer_size))
        {
            return Err(format!(
                "uniform buffer of {uniform} bytes exceeds device limits"
            ));
        }
        let storage = u64::from(self.instance_stride()) * u64::from(rows);
        if self.instance_stride() != 0
            && (rows == 0
                || limits.max_storage_buffers_per_shader_stage == 0
                || storage
                    > limits
                        .max_storage_buffer_binding_size
                        .min(limits.max_buffer_size))
        {
            return Err(format!(
                "invalid instance buffer capacity: {rows} rows, {storage} bytes"
            ));
        }
        Ok(())
    }

    /// 为宿主公开原生描述，便于复用 pipeline layout 或按需组合其他资源组。
    pub fn layout_entries(
        &self,
        visibility: wgpu::ShaderStages,
    ) -> Vec<wgpu::BindGroupLayoutEntry> {
        use wgpu::{BindingType, BufferBindingType, BufferSize, TextureSampleType};
        self.bindings()
            .iter()
            .map(|binding| {
                let ty = match &binding.kind {
                    BindingKind::Texture2D(_) | BindingKind::FloatLut(_) => BindingType::Texture {
                        sample_type: TextureSampleType::Float {
                            filterable: matches!(binding.kind, BindingKind::Texture2D(_)),
                        },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    BindingKind::Sampler => {
                        BindingType::Sampler(wgpu::SamplerBindingType::Filtering)
                    }
                    BindingKind::Uniform => BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: BufferSize::new(self.uniform_size().into()),
                    },
                    BindingKind::Instances => BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: BufferSize::new(self.instance_stride().into()),
                    },
                };
                wgpu::BindGroupLayoutEntry {
                    binding: binding.index,
                    ty,
                    visibility,
                    count: None,
                }
            })
            .collect()
    }
}

/// 图片加载交给宿主，允许外部资产缓存、离屏纹理或程序化纹理。
#[derive(Debug, Clone, Copy)]
pub struct ImageRequest<'a> {
    pub name: &'a str,
    pub path: &'a str,
    pub srgb: bool,
    pub mipmaps: bool,
}

struct BoundTexture {
    source: Texture,
    view: wgpu::TextureView,
}

/// 由一个着色器布局准备的资源组。数值、等宽 LUT 与实例行可原地更新。
pub struct GpuBindings {
    shader: ShaderLayout,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    textures: Vec<BoundTexture>,
    uniform: Option<wgpu::Buffer>,
    uniform_bytes: Vec<u8>,
    storage: Option<wgpu::Buffer>,
    rows: InstanceBuffer,
}

fn upload_lut(queue: &wgpu::Queue, texture: &wgpu::Texture, samples: &[f32]) {
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(samples),
        wgpu::TexelCopyBufferLayout::default(),
        texture.size(),
    );
}

impl GpuBindings {
    /// 为顶点和片元阶段准备资源。错误在返回前收集，宿主仅提交成功的候选版本。
    pub async fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shader: ShaderLayout,
        params: &ParameterLayout,
        row_count: u32,
        image: impl FnMut(ImageRequest<'_>) -> Result<wgpu::TextureView, String>,
    ) -> Result<Self, String> {
        shader.check_limits(&device.limits(), params, row_count)?;
        let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let result = Self::prepare(device, queue, shader, params, row_count, image);
        if let Some(err) = errors.pop().await {
            return Err(err.to_string());
        }
        result
    }

    fn prepare(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shader: ShaderLayout,
        params: &ParameterLayout,
        row_count: u32,
        mut image: impl FnMut(ImageRequest<'_>) -> Result<wgpu::TextureView, String>,
    ) -> Result<Self, String> {
        let rows = shader.instance_buffer(row_count)?;
        let uniform_bytes = shader.pack_uniforms(params)?;
        let uniform = (!uniform_bytes.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("VFX material"),
                contents: &uniform_bytes,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        });
        let storage = (!rows.bytes().is_empty()).then(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("VFX instances"),
                size: rows.bytes().len() as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let mut textures = Vec::with_capacity(params.textures().len());
        for (name, source) in params.textures() {
            let view = match source {
                Texture::Image {
                    path,
                    srgb,
                    mipmaps,
                } => image(ImageRequest {
                    name,
                    path,
                    srgb: *srgb,
                    mipmaps: *mipmaps,
                })
                .map_err(|error| format!("{name}: {error}"))?,
                Texture::FloatLut(samples) => {
                    let texture = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(name),
                        size: wgpu::Extent3d {
                            width: samples.len() as u32,
                            height: 1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::R32Float,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    });
                    upload_lut(queue, &texture, samples);
                    texture.create_view(&Default::default())
                }
            };
            textures.push(BoundTexture {
                source: source.clone(),
                view,
            });
        }
        let sampler = shader
            .bindings()
            .iter()
            .any(|b| b.kind == BindingKind::Sampler)
            .then(|| {
                device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("VFX linear"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    mipmap_filter: wgpu::MipmapFilterMode::Linear,
                    ..Default::default()
                })
            });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("VFX material layout"),
            entries: &shader.layout_entries(wgpu::ShaderStages::VERTEX_FRAGMENT),
        });
        // Resource order has already been checked against shader.matches().
        let mut views = textures.iter();
        let entries: Vec<_> = shader
            .bindings()
            .iter()
            .map(|binding| {
                let resource = match &binding.kind {
                    BindingKind::Texture2D(_) | BindingKind::FloatLut(_) => {
                        wgpu::BindingResource::TextureView(
                            &views.next().expect("checked texture").view,
                        )
                    }
                    BindingKind::Sampler => {
                        wgpu::BindingResource::Sampler(sampler.as_ref().unwrap())
                    }
                    BindingKind::Uniform => uniform.as_ref().unwrap().as_entire_binding(),
                    BindingKind::Instances => storage.as_ref().unwrap().as_entire_binding(),
                };
                wgpu::BindGroupEntry {
                    binding: binding.index,
                    resource,
                }
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("VFX material bindings"),
            layout: &layout,
            entries: &entries,
        });
        Ok(Self {
            shader,
            layout,
            group,
            textures,
            uniform,
            uniform_bytes,
            storage,
            rows,
        })
    }

    pub fn shader_layout(&self) -> &ShaderLayout {
        &self.shader
    }
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }
    pub fn group(&self) -> &wgpu::BindGroup {
        &self.group
    }

    /// 检查所有资源后再写入。返回实际提交的共享数据字节数。
    /// 图片来源或 LUT 宽度变化需要重建绑定组。
    pub fn update_shared(
        &mut self,
        queue: &wgpu::Queue,
        params: &ParameterLayout,
    ) -> Result<usize, String> {
        let bytes = self.shader.pack_uniforms(params)?;
        for (old, (name, next)) in self.textures.iter().zip(params.textures()) {
            match (&old.source, next) {
                (Texture::FloatLut(a), Texture::FloatLut(b)) if a.len() == b.len() => {}
                (a, b) if a == b => {}
                _ => return Err(format!("{name}: texture changed, rebuild the bind group")),
            }
        }
        let mut written = 0;
        if bytes != self.uniform_bytes
            && let Some(buffer) = &self.uniform
        {
            queue.write_buffer(buffer, 0, &bytes);
            written += bytes.len();
            self.uniform_bytes = bytes;
        }
        for (old, (_, next)) in self.textures.iter_mut().zip(params.textures()) {
            if let (Texture::FloatLut(a), Texture::FloatLut(b)) = (&mut old.source, next)
                && a != b
            {
                upload_lut(queue, old.view.texture(), b);
                written += size_of_val(b.as_slice());
                a.copy_from_slice(b);
            }
        }
        Ok(written)
    }

    /// 写入 CPU 侧的一行，在绘制前统一调用 flush。
    pub fn write_instance<P>(&mut self, index: u32, draw: &Draw<'_, P>) -> Result<bool, String> {
        self.rows.write(index, draw)
    }

    /// 合并实例脏区并上传。返回实际提交的字节数。
    pub fn flush(&mut self, queue: &wgpu::Queue) -> usize {
        let Some(buffer) = &self.storage else {
            return 0;
        };
        self.rows
            .flush(|offset, bytes| queue.write_buffer(buffer, offset, bytes))
    }
}
