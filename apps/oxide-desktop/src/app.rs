//! The native window and its event loop. Nothing redraws unless input arrives
//! or the interface asks for it.

use std::{sync::Arc, time::Instant};

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::{Window, WindowId},
};

use crate::{
    gpu::{Gpu, Target, paint},
    theme,
    ui::Ui,
};

struct Running {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    input: egui_winit::State,
    renderer: egui_wgpu::Renderer,
    pages: oxide_gpu::PageRenderer,
    /// Set once the first frame is on screen.
    presented: Option<Instant>,
    started: Instant,
}

/// Sent by worker threads so the loop redraws.
struct Wake;

struct App {
    ctx: egui::Context,
    ui: Ui,
    running: Option<Running>,
    repaint_at: Option<Instant>,
    failure: Option<String>,
}

/// Opens the browser window and runs until it is closed. `build` receives the
/// context that workers must use to ask for a redraw.
pub fn run(build: impl FnOnce(egui::Context) -> Ui) -> Result<(), String> {
    let event_loop = EventLoop::<Wake>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let ctx = egui::Context::default();
    wake_on_repaint(&ctx, event_loop.create_proxy());
    let mut app = App {
        ui: build(ctx.clone()),
        ctx,
        running: None,
        repaint_at: None,
        failure: None,
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    app.failure.map_or(Ok(()), Err)
}

fn wake_on_repaint(ctx: &egui::Context, proxy: EventLoopProxy<Wake>) {
    let proxy = std::sync::Mutex::new(proxy);
    ctx.set_request_repaint_callback(move |info| {
        // Delayed repaints are scheduled from the frame's output instead.
        if info.delay.is_zero()
            && let Ok(proxy) = proxy.lock()
        {
            // Fails only once the loop has exited.
            let _ = proxy.send_event(Wake);
        }
    });
}

impl App {
    fn start(&self, event_loop: &ActiveEventLoop) -> Result<Running, String> {
        let started = Instant::now();
        let attributes = Window::default_attributes()
            .with_title("Oxide")
            .with_inner_size(winit::dpi::LogicalSize::new(1200.0, 800.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(420.0, 300.0));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("could not open a window: {e}"))?,
        );
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(
            Box::new(event_loop.owned_display_handle()),
        ));
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("could not create a drawing surface: {e}"))?;
        let gpu = Gpu::new(instance, Some(&surface))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or("the graphics adapter cannot draw to this window")?;
        // egui blends in gamma space, so prefer a format without sRGB conversion.
        if let Some(format) = surface
            .get_capabilities(&gpu.adapter)
            .formats
            .into_iter()
            .find(|f| !f.is_srgb())
        {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);
        let input = egui_winit::State::new(
            self.ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let renderer = egui_wgpu::Renderer::new(&gpu.device, config.format, Default::default());
        let pages = oxide_gpu::PageRenderer::new(&gpu.device, &gpu.queue, config.format);
        Ok(Running {
            window,
            surface,
            config,
            gpu,
            input,
            pages,
            renderer,
            presented: None,
            started,
        })
    }

    fn draw(&mut self, event_loop: &ActiveEventLoop) {
        let Some(running) = &mut self.running else {
            return;
        };
        let size = running.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        use wgpu::CurrentSurfaceTexture as Current;
        let (frame, stale) = match running.surface.get_current_texture() {
            Current::Success(frame) => (frame, false),
            Current::Suboptimal(frame) => (frame, true),
            // Nothing to draw into; the next event will try again.
            Current::Timeout | Current::Occluded => return,
            Current::Outdated | Current::Lost => {
                running
                    .surface
                    .configure(&running.gpu.device, &running.config);
                running.window.request_redraw();
                return;
            }
            Current::Validation => {
                self.failure = Some("the drawing surface failed validation".to_owned());
                event_loop.exit();
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let input = running.input.take_egui_input(&running.window);
        let mut output = self.ui.run(&self.ctx, input);
        running
            .input
            .handle_platform_output(&running.window, std::mem::take(&mut output.platform_output));
        let delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay);
        self.repaint_at = delay.and_then(|d| Instant::now().checked_add(d));

        let target = Target {
            view: &view,
            size_px: [running.config.width, running.config.height],
        };
        let clear = theme::palette(self.ctx.theme()).base;
        let page = self.ui.page_layer(&mut running.pages);
        paint(
            &running.gpu,
            &mut running.renderer,
            &self.ctx,
            output,
            &target,
            clear,
            page,
        );
        running.window.pre_present_notify();
        frame.present();
        if running.presented.is_none() {
            let now = Instant::now();
            running.presented = Some(now);
            tracing::info!(
                after_ms = now.duration_since(running.started).as_millis(),
                "first frame presented"
            );
        }
        if stale {
            running
                .surface
                .configure(&running.gpu.device, &running.config);
        }
    }
}

impl ApplicationHandler<Wake> for App {
    fn user_event(&mut self, _: &ActiveEventLoop, _: Wake) {
        if let Some(running) = &self.running {
            running.window.request_redraw();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_some() {
            return;
        }
        match self.start(event_loop) {
            Ok(running) => {
                running.window.request_redraw();
                self.running = Some(running);
            }
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(running) = &mut self.running else {
            return;
        };
        let response = running.input.on_window_event(&running.window, &event);
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                running.config.width = size.width;
                running.config.height = size.height;
                running
                    .surface
                    .configure(&running.gpu.device, &running.config);
                running.window.request_redraw();
            }
            WindowEvent::Occluded(false) => running.window.request_redraw(),
            WindowEvent::RedrawRequested => self.draw(event_loop),
            _ if response.repaint => running.window.request_redraw(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let flow = match self.repaint_at {
            Some(at) if at <= Instant::now() => {
                self.repaint_at = None;
                if let Some(running) = &self.running {
                    running.window.request_redraw();
                }
                ControlFlow::Wait
            }
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        };
        event_loop.set_control_flow(flow);
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        // Release GPU resources while the window still exists.
        self.running = None;
    }
}
