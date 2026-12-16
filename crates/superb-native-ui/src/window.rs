//! A baseview window drawing a [`Screen`] with vello through a wgpu
//! surface: [`standalone`] (an application window) and [`parented`] (a
//! child view inside another window, the way a plugin editor sits inside a
//! DAW's window). A left click is hit-tested against the taffy layout and
//! handed to the content's [`PressHandler`].

use crate::Screen;
use baseview::{
    Event, EventStatus, HandlerError, MouseButton, MouseEvent, TimerHandle, Window, WindowContext,
    WindowHandler, WindowSettings, WindowSize,
};
use std::cell::{Cell, RefCell};
use std::num::NonZeroUsize;
use std::time::{Duration, Instant};
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu;
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions};

struct Gpu {
    cx: RenderContext,
    surface: RenderSurface<'static>,
    renderer: Renderer,
}

/// Called with a press at `(x, y)` in logical pixels and the nodes under
/// it, top-most first; returns the commits (JSON arrays of ops) that the
/// press caused, applied to the screen before the next frame.
pub type PressHandler = Box<dyn FnMut(f32, f32, &[u32]) -> Vec<String> + Send>;

/// Called about every 100 ms; returns commits for changes made outside a
/// press (the transport starting, say).
pub type TickHandler = Box<dyn FnMut() -> Vec<String> + Send>;

/// A screen to show in a window, with optional press and tick handlers.
pub struct Content {
    /// The screen.
    pub screen: Screen,
    /// What a left click does, if anything.
    pub on_press: Option<PressHandler>,
    /// What to check periodically, if anything.
    pub on_tick: Option<TickHandler>,
}

impl From<Screen> for Content {
    fn from(screen: Screen) -> Content {
        Content {
            screen,
            on_press: None,
            on_tick: None,
        }
    }
}

/// Draws a screen into one baseview window.
pub struct View {
    ctx: WindowContext,
    screen: RefCell<Screen>,
    gpu: RefCell<Gpu>,
    size: Cell<(f64, f64, f64)>,
    close_at: Option<Instant>,
    frames: Cell<u32>,
    occluded: Cell<u32>,
    cursor: Cell<(f32, f32)>,
    on_press: RefCell<Option<PressHandler>>,
    on_tick: RefCell<Option<TickHandler>>,
    interactive: bool,
    label: &'static str,
    _child: Option<Window>,
    _timer: Option<TimerHandle>,
}

fn err(e: impl std::fmt::Display) -> HandlerError {
    HandlerError::from(std::io::Error::other(e.to_string()))
}

impl View {
    fn new(
        ctx: WindowContext,
        content: impl Into<Content>,
        close_after: Option<Duration>,
        child: Option<Window>,
        label: &'static str,
    ) -> Result<View, HandlerError> {
        let Content {
            screen,
            on_press,
            on_tick,
        } = content.into();
        let size = ctx.size();
        let (pw, ph) = (size.physical.width.max(1), size.physical.height.max(1));
        let mut cx = RenderContext::new();
        // SAFETY: the surface is dropped with this View, before baseview
        // destroys the window the handles point at.
        let target = unsafe { wgpu::SurfaceTargetUnsafe::from_display_and_window(&ctx, &ctx) }
            .map_err(err)?;
        let surface = unsafe { cx.instance.create_surface_unsafe(target) }.map_err(err)?;
        let surface = pollster::block_on(cx.create_render_surface(
            surface,
            pw,
            ph,
            wgpu::PresentMode::AutoVsync,
        ))
        .map_err(err)?;
        let renderer = Renderer::new(
            &cx.devices[surface.dev_id].device,
            RendererOptions {
                use_cpu: false,
                antialiasing_support: AaSupport::area_only(),
                num_init_threads: NonZeroUsize::new(1),
                pipeline_cache: None,
            },
        )
        .map_err(err)?;
        let timer = ctx.create_timer(Duration::from_millis(100)).ok();
        let interactive = on_press.is_some();
        Ok(View {
            screen: RefCell::new(screen),
            gpu: RefCell::new(Gpu {
                cx,
                surface,
                renderer,
            }),
            size: Cell::new((size.logical.width, size.logical.height, size.scale_factor)),
            close_at: close_after.map(|d| Instant::now() + d),
            frames: Cell::new(0),
            occluded: Cell::new(0),
            cursor: Cell::new((-1.0, -1.0)),
            on_press: RefCell::new(on_press),
            on_tick: RefCell::new(on_tick),
            interactive,
            label,
            ctx,
            _child: child,
            _timer: timer,
        })
    }

    /// Frames presented so far.
    pub fn frames(&self) -> u32 {
        self.frames.get()
    }
}

impl WindowHandler for View {
    fn draw(&self) -> Result<(), HandlerError> {
        let (w, h, scale) = self.size.get();
        let scene = self.screen.borrow_mut().scene(w as f32, h as f32, scale);
        let gpu = &mut *self.gpu.borrow_mut();
        let dev = &gpu.cx.devices[gpu.surface.dev_id];
        let (pw, ph) = (gpu.surface.config.width, gpu.surface.config.height);
        gpu.renderer
            .render_to_texture(
                &dev.device,
                &dev.queue,
                &scene,
                &gpu.surface.target_view,
                &RenderParams {
                    base_color: vello::peniko::Color::from_rgba8(20, 22, 28, 255),
                    width: pw,
                    height: ph,
                    antialiasing_method: AaConfig::Area,
                },
            )
            .map_err(err)?;
        let frame = match gpu.surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            other => {
                let n = self.occluded.get() + 1;
                self.occluded.set(n);
                if n == 1 || n.is_multiple_of(50) {
                    eprintln!("[{}] no surface texture ({n}x): {other:?}", self.label);
                }
                return Ok(());
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = dev
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        gpu.surface
            .blitter
            .copy(&dev.device, &mut enc, &gpu.surface.target_view, &view);
        dev.queue.submit([enc.finish()]);
        dev.queue.present(frame);
        let n = self.frames.get() + 1;
        self.frames.set(n);
        if n == 1 || n.is_multiple_of(300) {
            eprintln!("[{}] {n} frames presented ({pw}x{ph} px)", self.label);
        }
        Ok(())
    }

    fn resized(&self, size: WindowSize) -> Result<(), HandlerError> {
        self.size
            .set((size.logical.width, size.logical.height, size.scale_factor));
        let gpu = &mut *self.gpu.borrow_mut();
        let (pw, ph) = (size.physical.width.max(1), size.physical.height.max(1));
        gpu.cx.resize_surface(&mut gpu.surface, pw, ph);
        self.ctx.request_redraw();
        Ok(())
    }

    fn on_event(&self, event: Event) -> EventStatus {
        let (_, _, scale) = self.size.get();
        match event {
            Event::Mouse(MouseEvent::CursorMoved { position, .. }) => {
                self.cursor
                    .set(((position.x / scale) as f32, (position.y / scale) as f32));
            }
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                ..
            }) => {
                let (x, y) = self.cursor.get();
                let (w, h, _) = self.size.get();
                let hits: Vec<u32> = {
                    let Screen { tree, text } = &mut *self.screen.borrow_mut();
                    let laid = crate::layout::layout(tree, text, w as f32, h as f32, scale as f32);
                    laid.boxes
                        .iter()
                        .rev()
                        .filter(|b| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h)
                        .map(|b| b.id)
                        .collect()
                };
                eprintln!(
                    "[{}] press at ({x:.0}, {y:.0}), nodes under it (top-most first): {hits:?}",
                    self.label
                );
                let commits = match self.on_press.borrow_mut().as_mut() {
                    Some(f) => f(x, y, &hits),
                    None => Vec::new(),
                };
                for c in &commits {
                    if let Err(e) = self.screen.borrow_mut().commit(c) {
                        eprintln!("[{}] bad commit: {e}", self.label);
                    }
                }
                self.ctx.request_redraw();
                return EventStatus::Captured;
            }
            _ => {}
        }
        EventStatus::Ignored
    }

    fn poll(&self) {
        // An interactive screen may change between input events (the
        // session's state, a JS timer): redraw each time the window polls.
        if self.interactive {
            self.ctx.request_redraw();
        }
    }

    fn on_timer(&self, _timer: &TimerHandle) {
        let commits = match self.on_tick.borrow_mut().as_mut() {
            Some(f) => f(),
            None => Vec::new(),
        };
        if !commits.is_empty() {
            for c in &commits {
                if let Err(e) = self.screen.borrow_mut().commit(c) {
                    eprintln!("[{}] bad commit: {e}", self.label);
                }
            }
            if let Err(e) = self.draw() {
                eprintln!("draw failed: {e}");
            }
        }
        if self.frames.get() == 0 {
            // Some sessions (a locked screen, no display link) never ask for
            // a frame; draw the first one ourselves.
            if let Err(e) = self.draw() {
                eprintln!("draw failed: {e}");
            }
        }
        if self.interactive {
            self.ctx.request_redraw();
        }
        if self.close_at.is_some_and(|t| Instant::now() >= t) {
            eprintln!(
                "[{}] closing after {} frames presented, {} draws found no surface texture",
                self.label,
                self.frames.get(),
                self.occluded.get()
            );
            self.ctx.request_close();
        }
    }
}

/// Opens an application window showing `content` (a [`Screen`] or a
/// [`Content`]) and runs until it closes (or `close_after` passes).
pub fn standalone(
    title: &str,
    width: f64,
    height: f64,
    content: impl Into<Content> + Send + 'static,
    close_after: Option<Duration>,
) -> Result<(), String> {
    let settings = WindowSettings::new()
        .with_title(title)
        .with_size(baseview::dpi::LogicalSize::new(width, height));
    let window = Window::create(settings, move |ctx| {
        View::new(ctx, content, close_after, None, "window")
    })
    .map_err(|e| e.to_string())?;
    window.run_until_closed().map_err(|e| e.to_string())
}

/// A host window (standing in for a DAW) with the screen opened as a child
/// view parented inside it, the way a plugin editor is embedded.
pub fn parented(
    title: &str,
    width: f64,
    height: f64,
    content: impl Into<Content> + Send + 'static,
    close_after: Option<Duration>,
) -> Result<(), String> {
    let settings = WindowSettings::new()
        .with_title(title)
        .with_size(baseview::dpi::LogicalSize::new(width + 40.0, height + 40.0));
    let window = Window::create(settings, move |host_ctx| {
        let content = content.into();
        let child_settings = WindowSettings::new()
            .with_title("editor")
            .with_size(baseview::dpi::LogicalSize::new(width, height))
            .with_parent(&host_ctx);
        let child = Window::create(child_settings, move |ctx| {
            View::new(ctx, content, None, None, "editor")
        })
        .map_err(err)?;
        child.show().map_err(err)?;
        let host = Screen::default();
        View::new(host_ctx, host, close_after, Some(child), "host")
    })
    .map_err(|e| e.to_string())?;
    window.run_until_closed().map_err(|e| e.to_string())
}
