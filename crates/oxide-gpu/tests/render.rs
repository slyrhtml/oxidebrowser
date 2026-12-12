//! Draws a small display list and reads the pixels back. Skipped on machines
//! with no graphics adapter, such as most CI runners.

use oxide_gpu::{PageRenderer, PageView, TextEngine};
use oxide_layout::{Font, Rect};
use oxide_paint::{DisplayItem, DisplayList, ScrollOffsets};
use oxide_style::{Color, FontFamily};

const SIZE: u32 = 64;

#[test]
fn draws_boxes_and_text() {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        eprintln!("skipped: no graphics adapter");
        return;
    };
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("a device");

    let format = wgpu::TextureFormat::Rgba8Unorm;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: SIZE,
            height: SIZE,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let red = Color::rgb(255, 0, 0);
    let list = DisplayList {
        canvas: Color::WHITE,
        items: vec![
            DisplayItem::Rect {
                rect: Rect {
                    x: 0.0,
                    y: 100.0,
                    width: 32.0,
                    height: 32.0,
                },
                color: red,
                radius: 0.0,
            },
            DisplayItem::Text {
                x: 2.0,
                baseline: 156.0,
                width: 60.0,
                text: "MMMM".to_owned(),
                font: Font {
                    size: 20.0,
                    weight: 700,
                    italic: false,
                    family: FontFamily::SansSerif,
                },
                color: Color::BLACK,
            },
            DisplayItem::Text {
                x: 2.0,
                baseline: 124.0,
                width: 28.0,
                text: "MM".to_owned(),
                font: Font {
                    size: 14.0,
                    weight: 700,
                    italic: false,
                    family: FontFamily::SansSerif,
                },
                color: Color::BLACK,
            },
            DisplayItem::Rect {
                rect: Rect {
                    x: 0.0,
                    y: 108.0,
                    width: 32.0,
                    height: 20.0,
                },
                color: red,
                radius: 0.0,
            },
        ],
        frames: Vec::new(),
        hits: Vec::new(),
        width: f32::from(SIZE as u8),
        height: 200.0,
    };
    let mut fonts = TextEngine::new();
    let mut renderer = PageRenderer::new(&device, &queue, format);
    let view = PageView {
        origin: [0.0, 0.0],
        size: [SIZE as f32; 2],
        scale: 1.0,
        // The content starts 100px down; scrolling brings it into view.
        scroll: [0.0, 100.0],
    };
    renderer
        .prepare(
            &device,
            &queue,
            &mut fonts,
            &list,
            &ScrollOffsets::new(),
            view,
            [SIZE, SIZE],
        )
        .unwrap();

    let view = texture.create_view(&Default::default());
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(SIZE * SIZE * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations::default(),
            })],
            ..Default::default()
        });
        renderer.render(&mut pass).unwrap();
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE * 4),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    queue.submit(Some(encoder.finish()));
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buffer.get_mapped_range(..);
    let pixel = |x: u32, y: u32| &data[((y * SIZE + x) * 4) as usize..][..3];

    assert_eq!(pixel(8, 4), [255, 0, 0], "inside the box");
    let covered = (10..28).all(|y| (0..32).all(|x| pixel(x, y) == [255, 0, 0]));
    assert!(covered, "a later box must cover earlier text");
    assert_eq!(pixel(48, 8), [255, 255, 255], "canvas beside the box");
    let dark = (36..64)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| pixel(x, y)[0] < 64)
        .count();
    assert!(dark > 40, "expected glyphs, found {dark} dark pixels");
}
