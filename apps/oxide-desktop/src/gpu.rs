//! GPU device setup and drawing egui output into a texture.

#[derive(Debug)]
pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Creates a device able to present to `surface`, if one is given.
    pub fn new(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self, String> {
        pollster::block_on(async {
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    compatible_surface: surface,
                    ..Default::default()
                })
                .await
                .map_err(|e| format!("no usable graphics adapter: {e}"))?;
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("oxide"),
                    required_limits: wgpu::Limits::downlevel_defaults()
                        .using_resolution(adapter.limits()),
                    ..Default::default()
                })
                .await
                .map_err(|e| format!("could not open the graphics device: {e}"))?;
            let info = adapter.get_info();
            tracing::info!(name = %info.name, backend = ?info.backend, "graphics adapter");
            Ok(Self {
                adapter,
                device,
                queue,
            })
        })
    }
}

/// Where a frame is drawn.
pub struct Target<'a> {
    pub view: &'a wgpu::TextureView,
    pub size_px: [u32; 2],
}

/// Tessellates one egui frame and draws it over a cleared target.
pub fn paint_ui(
    gpu: &Gpu,
    renderer: &mut egui_wgpu::Renderer,
    ctx: &egui::Context,
    output: egui::FullOutput,
    target: &Target<'_>,
    clear: egui::Color32,
) {
    let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: target.size_px,
        pixels_per_point: output.pixels_per_point,
    };
    for (id, delta) in &output.textures_delta.set {
        renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
    }
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let extra = renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
    {
        let [r, g, b, _] = clear.to_array().map(|c| f64::from(c) / 255.0);
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, &jobs, &screen);
    }
    gpu.queue
        .submit(extra.into_iter().chain(Some(encoder.finish())));
    for id in &output.textures_delta.free {
        renderer.free_texture(id);
    }
}
