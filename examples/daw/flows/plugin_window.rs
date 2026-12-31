//! `plugin` opens a plugin's own window inside one of yours.
//!
//! ```text
//! plugins::has_editor / create_editor / service / changes
//! ```
//!
//! ```text
//! let mut editor = plugins::create_editor(&mut session, fx)?;
//! editor.attach(parent)?;            // the native handle of your window
//! plugins::service(&mut session)?;    // on your UI's timer
//! ```
//!
//! ```text
//! cargo run --example plugin_window --features daw                      # the first effect with a window
//! cargo run --example plugin_window --features daw -- "Bus Compressor"  # one by name
//! cargo run --example plugin_window --features daw,devices   # and hear it
//! ```
//!
//! The window here comes from winit; any toolkit that gives you its native
//! handle works the same. Turn a control and what the plugin reports is
//! printed.

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use superb::daw::primitives::plugins::{EditorParent, HostedEditor};
use superb::daw::primitives::session::PluginRef;
use superb::daw::primitives::InsertId;
use superb::daw::session::Session;
use superb::daw::*;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize, Size};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

/// How often the plugin gets its time: about 30 times a second.
const TICK: Duration = Duration::from_millis(33);

fn main() -> std::result::Result<(), Box<dyn Error>> {
    let wanted = std::env::args().nth(1);
    let mut session = session::new()?;
    let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
    let tone = PlanarBuffer::sine(220.0, 0.2, SampleRate::HZ_48K, 48_000);
    clip::add(&mut session, vox, tone, TimePosition::ZERO)?;

    // The first effect (or the one asked for) that has a window.
    let mut placed = None;
    for found in plugins::scan(None)? {
        if !found.is_audio_effect() || wanted.as_ref().is_some_and(|name| *name != found.name) {
            continue;
        }
        let Ok(fx) = insert::add(&mut session, vox, Effect::Plugin(PluginRef::from(&found))) else {
            continue;
        };
        if plugins::has_editor(&mut session, fx)? {
            placed = Some((fx, found.name));
            break;
        }
        insert::remove(&mut session, fx)?;
    }
    let Some((fx, name)) = placed else {
        println!("no installed effect has a window of its own");
        return Ok(());
    };

    transport::looping(&mut session, true)?;
    #[cfg(feature = "devices")]
    devices::output(&mut session, None)?;
    transport::start(&mut session)?;

    let mut app = App {
        session,
        fx,
        name,
        editor: None,
        window: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    Ok(())
}

struct App {
    session: Session,
    fx: InsertId,
    name: String,
    // Before `window`, so it is dropped first: the plugin's view goes
    // before the window it is in.
    editor: Option<Box<dyn HostedEditor>>,
    window: Option<Arc<Window>>,
}

impl App {
    /// Makes a window the size the plugin wants and puts the plugin in it.
    fn open(&mut self, event_loop: &ActiveEventLoop) -> std::result::Result<(), Box<dyn Error>> {
        let mut editor = plugins::create_editor(&mut self.session, self.fx)?;
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title(&self.name)
                    .with_inner_size(window_size(editor.size()))
                    .with_resizable(editor.can_resize()),
            )?,
        );
        // When the plugin wants another size, the window follows.
        let follows = Arc::clone(&window);
        editor.set_resize_callback(Box::new(move |width, height| {
            let _ = follows.request_inner_size(window_size((width, height)));
        }));
        editor.attach(parent(&window)?)?;
        println!("{}: {:?}", self.name, editor.size());
        self.editor = Some(editor);
        self.window = Some(window);
        Ok(())
    }

    /// What a UI does on its timer.
    fn tick(&mut self) -> Result<()> {
        // Without a sound card nothing else runs the mixer.
        #[cfg(not(feature = "devices"))]
        session::steps::render_blocks(&mut self.session, 4)?;
        plugins::service(&mut self.session)?;
        for change in plugins::changes(&mut self.session, self.fx)? {
            println!("{change:?}");
        }
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(error) = self.open(event_loop) {
                println!("{error}");
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.editor = None;
                event_loop.exit();
            }
            // The user resized the window: the plugin follows.
            WindowEvent::Resized(size) => {
                if let (Some(editor), Some(window)) = (&mut self.editor, &self.window) {
                    let (width, height) = plugin_size(size, window.scale_factor());
                    if let Err(error) = editor.resize(width, height) {
                        println!("{error}");
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(error) = self.tick() {
            println!("{error}");
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + TICK));
    }
}

/// A plugin measures in points on macOS and in pixels elsewhere.
fn window_size((width, height): (u32, u32)) -> Size {
    if cfg!(target_os = "macos") {
        LogicalSize::new(width, height).into()
    } else {
        PhysicalSize::new(width, height).into()
    }
}

fn plugin_size(size: PhysicalSize<u32>, scale: f64) -> (u32, u32) {
    if cfg!(target_os = "macos") {
        size.to_logical::<u32>(scale).into()
    } else {
        size.into()
    }
}

/// The window's native handle, as the plugin needs it.
// An X11 window id is 64 bits in the handle on most platforms and not all.
#[allow(clippy::unnecessary_cast)]
fn parent(window: &Window) -> std::result::Result<EditorParent, Box<dyn Error>> {
    Ok(match window.window_handle()?.as_raw() {
        RawWindowHandle::AppKit(handle) => EditorParent::ns_view(handle.ns_view.as_ptr()),
        RawWindowHandle::Win32(handle) => EditorParent::Hwnd(handle.hwnd.get() as usize),
        RawWindowHandle::Xlib(handle) => EditorParent::X11Window(handle.window as u32),
        RawWindowHandle::Xcb(handle) => EditorParent::X11Window(handle.window.get()),
        _ => return Err("plugins cannot be put in this kind of window".into()),
    })
}
