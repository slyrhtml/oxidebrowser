//! The image pipeline: one textured rectangle per image.

use std::{collections::HashMap, ops::Range};

use oxide_paint::Bitmap;

/// What one image on screen needs, in pixels.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Instance {
    /// Where to draw: left, top, width and height.
    pub rect: [f32; 4],
    /// Where one copy of the image goes.
    pub tile: [f32; 4],
    /// Above zero along an axis that repeats.
    pub repeat: [f32; 2],
    /// For a gradient: its origin in the tile, and positions per pixel.
    pub line: [f32; 4],
    /// For a gradient: where its strip starts, its scale, 0 for no gradient,
    /// 1 for a line or 2 for circles, and above zero if the strip repeats.
    pub along: [f32; 4],
    /// The rectangle whose corners are rounded, and their radius.
    pub round: [f32; 4],
    pub radius: f32,
}

struct Uploaded {
    bindings: wgpu::BindGroup,
    used: bool,
}

pub(crate) struct ImagePainter {
    pipeline: wgpu::RenderPipeline,
    screen: wgpu::Buffer,
    screen_bindings: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    instances: wgpu::Buffer,
    capacity: usize,
    /// Textures by bitmap, kept while they stay on screen.
    textures: HashMap<u64, Uploaded>,
    /// The bitmap of each instance.
    drawn: Vec<u64>,
}

fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("images"),
        size: (capacity * size_of::<Instance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl ImagePainter {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("images.wgsl"));
        let screen = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen size"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("images"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4,
                        1 => Float32x4,
                        2 => Float32x2,
                        3 => Float32x4,
                        4 => Float32x4,
                        5 => Float32x4,
                        6 => Float32,
                    ],
                }],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let screen_bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("images screen"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: screen.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("images"),
            // The shader keeps to the edge along axes that do not repeat.
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let capacity = 16;
        Self {
            pipeline,
            screen,
            screen_bindings,
            sampler,
            instances: instance_buffer(device, capacity),
            capacity,
            textures: HashMap::new(),
            drawn: Vec::new(),
        }
    }

    fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bitmap: &Bitmap,
    ) -> Option<Uploaded> {
        let most = device.limits().max_texture_dimension_2d;
        if bitmap.width == 0 || bitmap.height == 0 || bitmap.width > most || bitmap.height > most {
            return None;
        }
        let size = wgpu::Extent3d {
            width: bitmap.width,
            height: bitmap.height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("image"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // Not sRGB, so that colors come through as stored.
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            &bitmap.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bitmap.width * 4),
                rows_per_image: None,
            },
            size,
        );
        let view = texture.create_view(&Default::default());
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("image"),
            layout: &self.pipeline.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        Some(Uploaded {
            bindings,
            used: true,
        })
    }

    /// Takes the images of a frame, each with where it goes in pixels.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        images: &[(Instance, &Bitmap)],
        target: [u32; 2],
    ) {
        self.drawn.clear();
        for (_, bitmap) in images {
            match self.textures.get_mut(&bitmap.id()) {
                Some(uploaded) => uploaded.used = true,
                None => {
                    if let Some(uploaded) = self.upload(device, queue, bitmap) {
                        self.textures.insert(bitmap.id(), uploaded);
                    }
                }
            }
            self.drawn.push(bitmap.id());
        }
        if images.len() > self.capacity {
            self.capacity = images.len().next_power_of_two();
            self.instances = instance_buffer(device, self.capacity);
        }
        let size = [target[0] as f32, target[1] as f32, 0.0, 0.0];
        queue.write_buffer(&self.screen, 0, bytemuck::cast_slice(&size));
        let instances: Vec<Instance> = images.iter().map(|i| i.0).collect();
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&instances));
    }

    pub(crate) fn render(&self, pass: &mut wgpu::RenderPass<'_>, range: Range<u32>) {
        if range.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.screen_bindings, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        for instance in range {
            let uploaded = self
                .drawn
                .get(instance as usize)
                .and_then(|id| self.textures.get(id));
            if let Some(uploaded) = uploaded {
                pass.set_bind_group(1, &uploaded.bindings, &[]);
                pass.draw(0..4, instance..instance + 1);
            }
        }
    }

    /// Drops textures that the last frame did not use.
    pub(crate) fn trim(&mut self) {
        self.textures
            .retain(|_, uploaded| std::mem::take(&mut uploaded.used));
    }
}
