//! Renders the interface to a PNG without opening a window.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use crate::{
    gpu::{Gpu, Target, paint},
    theme,
    ui::Ui,
};

pub struct Shot {
    /// Size in points.
    pub size: [u32; 2],
    pub scale: u32,
}

impl Default for Shot {
    fn default() -> Self {
        Self {
            size: [1200, 800],
            scale: 2,
        }
    }
}

/// How long to wait for pages before capturing whatever is there.
const LOAD_TIMEOUT: Duration = Duration::from_secs(45);

pub fn capture(ctx: &egui::Context, ui: &mut Ui, shot: &Shot, path: &Path) -> Result<(), String> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = Gpu::new(instance, None)?;
    let width = shot.size[0].saturating_mul(shot.scale);
    let height = shot.size[1].saturating_mul(shot.scale);
    let limit = gpu.device.limits().max_texture_dimension_2d;
    if width == 0 || height == 0 || width > limit || height > limit {
        return Err(format!(
            "screenshot size must be between 1 and {limit} pixels"
        ));
    }
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let extent = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("screenshot"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());

    let mut renderer = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
    let input = || {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(shot.size[0] as f32, shot.size[1] as f32),
            )),
            // Far enough apart that fade-in animations have finished.
            predicted_dt: 1.0,
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(shot.scale as f32);
        input
    };
    let mut pages = oxide_gpu::PageRenderer::new(&gpu.device, &gpu.queue, format);
    let started = Instant::now();
    // A few passes let egui settle sizes and upload its font texture; more are
    // run while pages are still loading.
    let mut settled = 0;
    while settled < 4 {
        if ui.pages.loading() && started.elapsed() < LOAD_TIMEOUT {
            std::thread::sleep(Duration::from_millis(10));
        } else {
            settled += 1;
        }
        let output = ui.run(ctx, input());
        let target = Target {
            view: &view,
            size_px: [width, height],
        };
        let clear = theme::palette(ctx.theme()).base;
        let page = ui.page_layer(&mut pages);
        paint(&gpu, &mut renderer, ctx, output, &target, clear, page);
    }

    let pixels = read_back(&gpu, &texture, extent)?;
    let file = std::fs::File::create(path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&pixels))
        .map_err(|e| format!("cannot write the PNG: {e}"))
}

fn read_back(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    extent: wgpu::Extent3d,
) -> Result<Vec<u8>, String> {
    let row = extent.width * 4;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(padded) * u64::from(extent.height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: None,
            },
        },
        extent,
    );
    gpu.queue.submit(Some(encoder.finish()));
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        // The receiver outlives this call, so the send cannot fail.
        let _ = sender.send(result);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    receiver
        .recv()
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let data = buffer.get_mapped_range(..);
    let mut pixels = Vec::with_capacity(row as usize * extent.height as usize);
    for chunk in data.chunks(padded as usize) {
        pixels.extend_from_slice(&chunk[..row as usize]);
    }
    Ok(pixels)
}
