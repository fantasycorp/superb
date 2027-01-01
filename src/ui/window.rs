//! A baseview window drawing a [`Screen`] with vello through a wgpu
//! surface: [`standalone`] (an application window) and [`parented`] (a
//! child view inside another window, the way a plugin editor sits inside a
//! DAW's window).
//!
//! Pointer, wheel and keyboard events become [`crate::ui::UiEvent`]s through
//! the screen's input rules and go to the content's [`Handler`], which
//! answers with commits. The window draws only when something changed: a
//! commit, a resize, scrolling, focus, the platform asking (expose), or
//! while the handler says an animation is running. Idle, it does no work
//! beyond a 10 Hz tick that lets the handler poll its sources.

use crate::ui::{HighRate, Mods, Screen, UiEvent};
pub use baseview::dpi::LogicalSize;
pub use baseview::Window;
use baseview::{
    Event, EventStatus, HandlerError, MouseButton, MouseEvent, ScrollDelta, TimerHandle,
    WindowContext, WindowHandler, WindowSettings, WindowSize,
};
use keyboard_types::{KeyState, Modifiers};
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

/// A value made, used and dropped on the thread that runs the window: a
/// plugin editor's (the host's UI thread) or [`standalone`]'s caller. It
/// lets a [`Handler`] hold what cannot move between threads, such as the
/// Hermes engine. (Used by the app runner and the plugin editor.)
#[cfg_attr(
    not(any(
        feature = "bridge",
        feature = "vst3-export",
        feature = "au-export",
        feature = "clap-export"
    )),
    allow(dead_code)
)]
pub(crate) struct UiThread<T>(pub(crate) T);

// SAFETY: baseview calls a window's handler on the thread that runs the
// window, and that is where these values are made and dropped too: the
// host's UI thread for an editor, the calling thread for `standalone`.
unsafe impl<T> Send for UiThread<T> {}

#[cfg_attr(
    not(any(
        feature = "bridge",
        feature = "vst3-export",
        feature = "au-export",
        feature = "clap-export"
    )),
    allow(dead_code)
)]
impl<T> UiThread<T> {
    /// The value.
    pub(crate) fn get(&mut self) -> &mut T {
        &mut self.0
    }
}

/// What the handler is told.
pub enum Input<'a> {
    /// Input events, in order.
    Events(&'a [UiEvent]),
    /// The periodic tick (every 100 ms): poll sources, run timers.
    Tick,
    /// A frame is about to be drawn and an animation asked for it.
    Frame,
}

/// What the handler answers.
#[derive(Default)]
pub struct Reply {
    /// Commits (JSON arrays of ops) to apply before the next frame.
    pub commits: Vec<String>,
    /// Whether to draw another frame soon (an animation is running).
    pub animate: bool,
    /// The high-rate frame (meters, playhead), when the handler has one.
    pub high_rate: Option<HighRate>,
}

/// The content's logic: a React runtime, or a plain function.
pub type Handler = Box<dyn FnMut(Input<'_>) -> Reply + Send>;

/// A screen to show in a window, with an optional handler.
pub struct Content {
    /// The screen.
    pub screen: Screen,
    /// What reacts to input and ticks, if anything.
    pub handler: Option<Handler>,
}

impl From<Screen> for Content {
    fn from(screen: Screen) -> Content {
        Content {
            screen,
            handler: None,
        }
    }
}

/// Draws a screen into one baseview window.
pub struct View {
    ctx: WindowContext,
    screen: RefCell<Screen>,
    gpu: RefCell<Gpu>,
    handler: RefCell<Option<Handler>>,
    animate: Cell<bool>,
    last_high_rate: Cell<Instant>,
    close_at: Option<Instant>,
    closing: Cell<bool>,
    frames: Cell<u32>,
    draws: Cell<u32>,
    occluded: Cell<u32>,
    retry_at: Cell<Instant>,
    label: &'static str,
    _child: Option<Window>,
    _timer: Option<TimerHandle>,
}

fn err(e: impl std::fmt::Display) -> HandlerError {
    HandlerError::from(std::io::Error::other(e.to_string()))
}

fn mods(m: Modifiers) -> Mods {
    Mods {
        shift: m.contains(Modifiers::SHIFT),
        ctrl: m.contains(Modifiers::CONTROL),
        alt: m.contains(Modifiers::ALT),
        meta: m.contains(Modifiers::META),
    }
}

fn button(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        MouseButton::Back => 3,
        MouseButton::Forward => 4,
        MouseButton::Other(n) => n,
        _ => 5,
    }
}

/// A Metal layer filling the window's view, for wgpu to draw into.
///
/// Given the view instead, wgpu makes this layer through a library that
/// registers an Objective-C class under a fixed name. Every plugin carries
/// its own copy of that library and a class name can be taken once per
/// process, so the second Superb plugin in a DAW could not open its editor.
/// A plain `CAMetalLayer` registers nothing.
#[cfg(target_os = "macos")]
fn metal_layer(
    ctx: &WindowContext,
) -> Result<objc2::rc::Retained<objc2_quartz_core::CAMetalLayer>, HandlerError> {
    use objc2_app_kit::NSView;
    use objc2_quartz_core::{CAAutoresizingMask, CAMetalLayer};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = ctx.window_handle().map_err(err)?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err(err("the window is not an AppKit view"));
    };
    // SAFETY: baseview's handle is its own NSView, which outlives `ctx`, and
    // a window is built on the main thread.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.setWantsLayer(true);
    let root = view.layer().ok_or_else(|| err("the view has no layer"))?;
    let layer = CAMetalLayer::new();
    layer.setFrame(root.bounds());
    // It follows the view's size by itself; wgpu sets how many pixels it has.
    layer.setAutoresizingMask(
        CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
    );
    root.addSublayer(&layer);
    Ok(layer)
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
            mut screen,
            handler,
        } = content.into();
        let size = ctx.size();
        let sized = screen.resize(
            size.logical.width as f32,
            size.logical.height as f32,
            size.scale_factor,
        );
        let (pw, ph) = (size.physical.width.max(1), size.physical.height.max(1));
        let mut cx = RenderContext::new();
        #[cfg(target_os = "macos")]
        let layer = metal_layer(&ctx)?;
        #[cfg(target_os = "macos")]
        let target = wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(
            objc2::rc::Retained::as_ptr(&layer).cast_mut().cast(),
        );
        // SAFETY: the surface is dropped with this View, before baseview
        // destroys the window the handles point at.
        #[cfg(not(target_os = "macos"))]
        let target = unsafe { wgpu::SurfaceTargetUnsafe::from_display_and_window(&ctx, &ctx) }
            .map_err(err)?;
        // SAFETY: as above; on macOS `layer` is a live CAMetalLayer, which
        // the surface retains.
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
        ctx.request_redraw();
        let view = View {
            screen: RefCell::new(screen),
            gpu: RefCell::new(Gpu {
                cx,
                surface,
                renderer,
            }),
            handler: RefCell::new(handler),
            animate: Cell::new(false),
            last_high_rate: Cell::new(Instant::now()),
            close_at: close_after.map(|d| Instant::now() + d),
            closing: Cell::new(false),
            frames: Cell::new(0),
            draws: Cell::new(0),
            occluded: Cell::new(0),
            retry_at: Cell::new(Instant::now() + Duration::from_secs(1)),
            label,
            ctx,
            _child: child,
            _timer: timer,
        };
        // The content learns its size before its first frame.
        view.send(sized);
        Ok(view)
    }

    /// Frames presented so far.
    pub fn frames(&self) -> u32 {
        self.frames.get()
    }

    fn call(&self, input: Input<'_>) {
        let reply = match self.handler.borrow_mut().as_mut() {
            Some(h) => h(input),
            None => Reply::default(),
        };
        let mut moving = false;
        {
            let mut screen = self.screen.borrow_mut();
            for c in &reply.commits {
                if let Err(e) = screen.commit(c) {
                    eprintln!("[{}] bad commit: {e}", self.label);
                }
            }
            if let Some(f) = &reply.high_rate {
                let dt = self.last_high_rate.replace(Instant::now()).elapsed();
                moving = screen.high_rate(f, dt.as_secs_f32().min(0.25));
            }
        }
        self.animate.set(reply.animate || moving);
    }

    fn send(&self, events: Vec<UiEvent>) {
        if !events.is_empty() && self.handler.borrow().is_some() {
            self.call(Input::Events(&events));
        }
        self.redraw_if_needed();
    }

    fn redraw_if_needed(&self) {
        if self.animate.get() || self.screen.borrow().needs_redraw() {
            self.ctx.request_redraw();
        }
    }

    /// Brings the screen and the GPU surface to the window's size; the
    /// events are the content's to hear (a `resize` when the size changed).
    #[must_use]
    fn sync_size(&self, size: WindowSize) -> Vec<UiEvent> {
        let (lw, lh) = (size.logical.width as f32, size.logical.height as f32);
        let (pw, ph) = (size.physical.width.max(1), size.physical.height.max(1));
        let sized = self.screen.borrow_mut().resize(lw, lh, size.scale_factor);
        let gpu = &mut *self.gpu.borrow_mut();
        if gpu.surface.config.width != pw || gpu.surface.config.height != ph {
            gpu.cx.resize_surface(&mut gpu.surface, pw, ph);
        }
        sized
    }

    fn render(&self) -> Result<(), HandlerError> {
        // A size the window didn't announce (moved to a display with
        // another scale): the content hears it before this frame paints.
        let sized = self.sync_size(self.ctx.size());
        if !sized.is_empty() {
            self.send(sized);
        }
        let gpu = &mut *self.gpu.borrow_mut();
        // Take the surface texture first: when the window is hidden
        // (occluded, a locked screen) there is none, and painting would be
        // wasted.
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
        let scene = self.screen.borrow_mut().paint();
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

    fn close(&self) {
        if self.closing.replace(true) {
            return;
        }
        eprintln!(
            "[{}] closing: {} frames presented in {} draws, {} found no surface texture",
            self.label,
            self.frames.get(),
            self.draws.get(),
            self.occluded.get()
        );
        self.ctx.request_close();
        wake_app();
    }
}

/// On macOS, closing the last window stops NSApp, but the run loop only
/// notices on its next event: post an empty one so `run_until_closed`
/// returns now instead of at the next mouse move.
#[cfg(target_os = "macos")]
fn wake_app() {
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::NSPoint;
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return;
    };
    let event = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::empty(),
        0.0,
        0,
        None,
        0,
        0,
        0,
    );
    if let Some(event) = event {
        NSApplication::sharedApplication(mtm).postEvent_atStart(&event, true);
    }
}

#[cfg(not(target_os = "macos"))]
fn wake_app() {}

impl WindowHandler for View {
    fn draw(&self) -> Result<(), HandlerError> {
        self.draws.set(self.draws.get() + 1);
        if self.animate.get() {
            self.call(Input::Frame);
        }
        self.render()?;
        if self.animate.get() {
            self.ctx.request_redraw();
        }
        Ok(())
    }

    fn resized(&self, size: WindowSize) -> Result<(), HandlerError> {
        let sized = self.sync_size(size);
        self.ctx.request_redraw();
        self.send(sized);
        Ok(())
    }

    fn on_event(&self, event: Event) -> EventStatus {
        let scale = self.ctx.size().scale_factor.max(0.5);
        let events = match event {
            Event::Mouse(m) => {
                let mut screen = self.screen.borrow_mut();
                match m {
                    MouseEvent::CursorMoved {
                        position,
                        modifiers,
                    } => {
                        screen.set_mods(mods(modifiers));
                        screen
                            .pointer_move((position.x / scale) as f32, (position.y / scale) as f32)
                    }
                    MouseEvent::ButtonPressed {
                        button: b,
                        modifiers,
                    } => {
                        screen.set_mods(mods(modifiers));
                        screen.pointer_down(button(b))
                    }
                    MouseEvent::ButtonReleased {
                        button: b,
                        modifiers,
                    } => {
                        screen.set_mods(mods(modifiers));
                        screen.pointer_up(button(b))
                    }
                    MouseEvent::WheelScrolled { delta, modifiers } => {
                        screen.set_mods(mods(modifiers));
                        let (dx, dy) = match delta {
                            ScrollDelta::Lines { x, y } => (x * 40.0, y * 40.0),
                            ScrollDelta::Pixels { x, y } => (x, y),
                        };
                        screen.wheel(dx, dy)
                    }
                    MouseEvent::CursorLeft => screen.pointer_leave(),
                    _ => return EventStatus::Ignored,
                }
            }
            Event::Keyboard(k) => {
                let mut screen = self.screen.borrow_mut();
                let key = k.key.to_string();
                // Keys nothing here wants go back to the host (a DAW's
                // shortcuts) when no node has focus.
                if screen.focus().is_none() && key != "Tab" {
                    return EventStatus::Ignored;
                }
                let m = mods(k.modifiers);
                screen.set_mods(m);
                let mut evs = screen.key(
                    k.state == KeyState::Down,
                    &key,
                    &k.code.to_string(),
                    k.repeat,
                );
                if k.state == KeyState::Down && (m.meta || m.ctrl) && key.eq_ignore_ascii_case("v")
                {
                    if let Some(clip) = crate::ui::clipboard::read_text() {
                        evs.extend(screen.paste(&clip));
                    }
                }
                evs
            }
            _ => return EventStatus::Ignored,
        };
        self.send(events);
        EventStatus::Captured
    }

    fn on_timer(&self, _timer: &TimerHandle) {
        if self.closing.get() {
            return;
        }
        if self.handler.borrow().is_some() {
            self.call(Input::Tick);
        }
        self.redraw_if_needed();
        if self.frames.get() == 0 && Instant::now() >= self.retry_at.get() {
            // Some sessions (a locked screen, no display link) never ask for
            // a frame: try one ourselves, once a second until one lands.
            self.retry_at.set(Instant::now() + Duration::from_secs(1));
            if let Err(e) = self.draw() {
                eprintln!("draw failed: {e}");
            }
        }
        if self.close_at.is_some_and(|t| Instant::now() >= t) {
            self.close();
        }
    }
}

/// Opens an application window showing `content` (a [`Screen`] or a
/// [`Content`]) and runs until it closes (or `close_after` passes). On
/// macOS the app gets a menu bar, and quitting it (Cmd-Q, the Dock, logging
/// out) closes the window, so this returns and the caller can save.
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
    #[cfg(target_os = "macos")]
    let _menu = menu::MenuBar::install(title);
    window.run_until_closed().map_err(|e| e.to_string())
}

/// What makes a program with a window an app on macOS: a menu bar, and
/// quitting that ends in the caller of [`standalone`] rather than in
/// `exit`.
#[cfg(target_os = "macos")]
mod menu {
    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject, Sel};
    use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSApplicationDelegate, NSApplicationTerminateReply, NSMenu, NSMenuItem,
        NSWindowStyleMask,
    };
    use objc2_foundation::NSString;

    define_class!(
        // SAFETY: NSObject asks nothing of its subclasses, and this one has
        // no fields and no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        struct Quit;

        // SAFETY: NSObjectProtocol has no requirements of its own.
        unsafe impl NSObjectProtocol for Quit {}

        // SAFETY: the method has the signature AppKit declares.
        unsafe impl NSApplicationDelegate for Quit {
            #[unsafe(method(applicationShouldTerminate:))]
            fn should_terminate(&self, app: &NSApplication) -> NSApplicationTerminateReply {
                let mut closing = false;
                for window in app.windows().iter() {
                    let open = window.isVisible() || window.isMiniaturized();
                    if open && window.styleMask().contains(NSWindowStyleMask::Closable) {
                        window.performClose(None);
                        closing = true;
                    }
                }
                if closing {
                    // The window closing ends the run loop, and the program
                    // goes on after `standalone`.
                    super::wake_app();
                    NSApplicationTerminateReply::TerminateCancel
                } else {
                    NSApplicationTerminateReply::TerminateNow
                }
            }
        }
    );

    /// The menu bar, and the delegate NSApplication holds only weakly.
    /// Dropping it takes the delegate away again.
    pub(super) struct MenuBar {
        app: Retained<NSApplication>,
        _quit: Retained<Quit>,
    }

    impl MenuBar {
        /// Gives the application its menus, named after `title`. `None`
        /// when the program has set up its own, or off the main thread.
        pub(super) fn install(title: &str) -> Option<Self> {
            let mtm = MainThreadMarker::new()?;
            let app = NSApplication::sharedApplication(mtm);
            if app.mainMenu().is_some() || app.delegate().is_some() {
                return None;
            }
            let bar = NSMenu::new(mtm);
            // macOS shows the first menu under the app's own name.
            let first = submenu(&bar, title, mtm);
            let about = format!("About {title}");
            item(&first, &about, sel!(orderFrontStandardAboutPanel:), "", mtm);
            first.addItem(&NSMenuItem::separatorItem(mtm));
            item(&first, &format!("Hide {title}"), sel!(hide:), "h", mtm);
            first.addItem(&NSMenuItem::separatorItem(mtm));
            item(&first, &format!("Quit {title}"), sel!(terminate:), "q", mtm);
            let window = submenu(&bar, "Window", mtm);
            item(&window, "Minimize", sel!(performMiniaturize:), "m", mtm);
            item(&window, "Close", sel!(performClose:), "w", mtm);
            app.setMainMenu(Some(&bar));

            // SAFETY: `init` is NSObject's, which takes nothing and returns
            // the object.
            let quit: Retained<Quit> = unsafe { msg_send![Quit::alloc(mtm), init] };
            app.setDelegate(Some(ProtocolObject::from_ref(&*quit)));
            Some(MenuBar { app, _quit: quit })
        }
    }

    impl Drop for MenuBar {
        fn drop(&mut self) {
            self.app.setDelegate(None);
            self.app.setMainMenu(None);
        }
    }

    fn submenu(bar: &NSMenu, title: &str, mtm: MainThreadMarker) -> Retained<NSMenu> {
        let title = NSString::from_str(title);
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
        let holder = NSMenuItem::new(mtm);
        holder.setTitle(&title);
        holder.setSubmenu(Some(&menu));
        bar.addItem(&holder);
        menu
    }

    fn item(menu: &NSMenu, title: &str, action: Sel, key: &str, mtm: MainThreadMarker) {
        // SAFETY: every action passed here is one NSApplication or NSWindow
        // implements and that takes the sender, as a menu item sends it.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            )
        };
        menu.addItem(&item);
    }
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

/// Embeds `content` as a child view inside an existing native parent window
/// (such as a VST3 host's `NSView*` / `HWND` / X11 window) and shows it.
/// Call [`Window::close`] to detach and release the child view.
pub fn embed<P: raw_window_handle::HasWindowHandle>(
    parent: &P,
    width: f64,
    height: f64,
    resizable: bool,
    content: impl Into<Content> + Send + 'static,
) -> Result<Window, String> {
    let settings = WindowSettings::new()
        .with_title("editor")
        .with_size(LogicalSize::new(width, height))
        .with_resizable(resizable)
        .with_parent(parent);
    let window = Window::create(settings, move |ctx| {
        View::new(ctx, content, None, None, "editor")
    })
    .map_err(|e| e.to_string())?;
    window.show().map_err(|e| e.to_string())?;
    Ok(window)
}
