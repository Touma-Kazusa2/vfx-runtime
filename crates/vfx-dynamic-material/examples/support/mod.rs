//! Minimal offscreen host shared by the preview and the GPU readback tests.
use std::time::Duration;
use vfx_dynamic_material::material::GpuBindings;
use wgpu::*;

pub struct Headless {
    pub device: Device,
    pub queue: Queue,
}

impl Headless {
    pub fn open() -> Result<Self, String> {
        let instance = Instance::new(InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = vfx_dynamic_material::preview::block_on(instance.request_adapter(
            &RequestAdapterOptions {
                power_preference: PowerPreference::HighPerformance,
                ..Default::default()
            },
        ))
        .map_err(|e| e.to_string())?;
        let info = adapter.get_info();
        eprintln!("Adapter: {} ({:?})", info.name, info.backend);
        let (device, queue) = vfx_dynamic_material::preview::block_on(
            adapter.request_device(&DeviceDescriptor::default()),
        )
        .map_err(|e| e.to_string())?;
        Ok(Self { device, queue })
    }

    #[allow(dead_code)]
    pub fn image(&self, rgba: &image::RgbaImage, srgb: bool) -> TextureView {
        let texture = self.device.create_texture(&TextureDescriptor {
            label: Some("Input image"),
            size: Extent3d {
                width: rgba.width(),
                height: rgba.height(),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: if srgb {
                TextureFormat::Rgba8UnormSrgb
            } else {
                TextureFormat::Rgba8Unorm
            },
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            rgba.as_raw(),
            TexelCopyBufferLayout {
                bytes_per_row: Some(4 * rgba.width()),
                ..Default::default()
            },
            texture.size(),
        );
        texture.create_view(&Default::default())
    }

    pub fn pipeline(
        &self,
        bindings: &GpuBindings,
        fragment: &str,
        columns: u32,
    ) -> Result<RenderPipeline, String> {
        let shader = bindings.shader_layout();
        let wgsl = shader.shader(&format!("{}\n{fragment}", include_str!("quad.wgsl")))?;
        let errors = self.device.push_error_scope(ErrorFilter::Validation);
        let module = self.device.create_shader_module(ShaderModuleDescriptor {
            label: Some("VFX preview shader"),
            source: ShaderSource::Wgsl(wgsl.into()),
        });
        let mut groups = vec![None; shader.group() as usize + 1];
        groups[shader.group() as usize] = Some(bindings.layout());
        let layout = self
            .device
            .create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("VFX preview layout"),
                bind_group_layouts: &groups,
                ..Default::default()
            });
        let pipeline = self
            .device
            .create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("VFX preview pipeline"),
                layout: Some(&layout),
                vertex: VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    buffers: &[],
                    compilation_options: PipelineCompilationOptions {
                        constants: &[("columns", f64::from(columns))],
                        ..Default::default()
                    },
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(FragmentState {
                    module: &module,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(TextureFormat::Rgba8Unorm.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
        match vfx_dynamic_material::preview::block_on(errors.pop()) {
            Some(error) => Err(error.to_string()),
            None => Ok(pipeline),
        }
    }

    /// Draw all rows in one instanced draw call, then strip the copy padding.
    pub fn pixels(
        &self,
        pipeline: &RenderPipeline,
        bindings: &GpuBindings,
        rows: u32,
        width: u32,
        height: u32,
    ) -> Result<image::RgbaImage, String> {
        let size = Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&TextureDescriptor {
            label: Some("VFX output"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let row_bytes = (4 * width).next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);
        let staging = self.device.create_buffer(&BufferDescriptor {
            label: Some("VFX readback"),
            size: u64::from(row_bytes) * u64::from(height),
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let view = texture.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(bindings.shader_layout().group(), bindings.group(), &[]);
            pass.draw(0..6, 0..rows);
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &staging,
                layout: TexelCopyBufferLayout {
                    bytes_per_row: Some(row_bytes),
                    ..Default::default()
                },
            },
            size,
        );
        let submission = self.queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        slice.map_async(MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.device
            .poll(PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(25)),
            })
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mut pixels = image::RgbaImage::new(width, height);
        {
            let mapped = slice.get_mapped_range().map_err(|e| e.to_string())?;
            for (dst, src) in pixels
                .as_mut()
                .chunks_exact_mut(4 * width as usize)
                .zip(mapped.chunks_exact(row_bytes as usize))
            {
                dst.copy_from_slice(&src[..dst.len()]);
            }
        }
        staging.unmap();
        Ok(pixels)
    }
}
