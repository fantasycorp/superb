//! A CLAP plugin's own window, and what one needs of its host: the `gui`
//! and `timer-support` host extensions and [`ClapEditor`].
//!
//! CLAP gives an instance one window at a time, made and destroyed by the
//! plugin (`gui.create`, `gui.destroy`). [`ClapEditor`] holds it: made with
//! the editor so its size is known, put in the application's window by
//! `attach`, destroyed by `detach`. If the plugin goes first, its drop
//! destroys the window and the editor's calls fail from then on.

use std::ffi::{c_char, c_ulong, c_void, CStr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use clap_sys::ext::gui::{
    clap_host_gui, clap_plugin_gui, clap_window, clap_window_handle, CLAP_WINDOW_API_COCOA,
    CLAP_WINDOW_API_WIN32, CLAP_WINDOW_API_X11,
};
use clap_sys::ext::timer_support::clap_host_timer_support;
use clap_sys::host::clap_host;
use clap_sys::id::clap_id;
use clap_sys::plugin::clap_plugin;

use super::{host_data, msg, ClapBundle, Gate, HostData};
use crate::primitives::plugins::{EditorParent, HostedEditor};
use crate::primitives::{Result, SuperbError};

type ResizeCallback = Box<dyn FnMut(u32, u32) + Send>;

/// What a window is taken to measure when the plugin does not say.
const UNKNOWN_SIZE: (u32, u32) = (400, 300);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// Timers
// ---------------------------------------------------------------------------

struct Timer {
    id: clap_id,
    period: Duration,
    due: Instant,
}

/// The timers a plugin has registered. They run when the host gives the
/// plugin its main-thread time, so no faster than the host does that.
#[derive(Default)]
pub(super) struct Timers {
    next: clap_id,
    list: Vec<Timer>,
}

impl Timers {
    fn add(&mut self, period_ms: u32, now: Instant) -> clap_id {
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        let period = Duration::from_millis(period_ms.max(1).into());
        self.list.push(Timer {
            id,
            period,
            due: now + period,
        });
        id
    }

    fn remove(&mut self, id: clap_id) -> bool {
        let before = self.list.len();
        self.list.retain(|t| t.id != id);
        self.list.len() != before
    }

    pub(super) fn has(&self, id: clap_id) -> bool {
        self.list.iter().any(|t| t.id == id)
    }

    /// The timers whose time has come, each set to its next one. A timer
    /// that is several periods late runs once.
    pub(super) fn due(&mut self, now: Instant) -> Vec<clap_id> {
        let mut due = Vec::new();
        for timer in &mut self.list {
            if timer.due <= now {
                timer.due = now + timer.period;
                due.push(timer.id);
            }
        }
        due
    }
}

pub(super) static HOST_TIMERS: clap_host_timer_support = clap_host_timer_support {
    register_timer: Some(host_register_timer),
    unregister_timer: Some(host_unregister_timer),
};

unsafe extern "C" fn host_register_timer(
    host: *const clap_host,
    period_ms: u32,
    timer_id: *mut clap_id,
) -> bool {
    // SAFETY: plugins only receive host pointers we created.
    let Some(data) = (unsafe { host_data(host) }) else {
        return false;
    };
    if timer_id.is_null() {
        return false;
    }
    let id = lock(&data.timers).add(period_ms, Instant::now());
    // SAFETY: checked non-null; the plugin owns it for the call.
    unsafe { *timer_id = id };
    true
}

unsafe extern "C" fn host_unregister_timer(host: *const clap_host, timer_id: clap_id) -> bool {
    // SAFETY: plugins only receive host pointers we created.
    unsafe { host_data(host) }.is_some_and(|data| lock(&data.timers).remove(timer_id))
}

// ---------------------------------------------------------------------------
// Sizes the plugin asks for
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Asked {
    callback: Option<ResizeCallback>,
    /// The callback is running, so it is not in `callback`.
    running: bool,
    /// A size asked for and not yet handed to the callback.
    size: Option<(u32, u32)>,
}

/// Hands the sizes a plugin asks for to the application, on the thread the
/// window was made on. A plugin may ask from any thread, and may ask again
/// while the application is resizing: both wait for the next `deliver`.
pub(super) struct Resizer {
    asked: Mutex<Asked>,
    thread: Mutex<ThreadId>,
}

impl Resizer {
    fn new() -> Self {
        Self {
            asked: Mutex::new(Asked::default()),
            thread: Mutex::new(thread::current().id()),
        }
    }

    /// Whether the application will hear of it.
    fn ask(&self, size: (u32, u32)) -> bool {
        {
            let mut asked = lock(&self.asked);
            if asked.callback.is_none() && !asked.running {
                return false;
            }
            asked.size = Some(size);
        }
        self.deliver();
        true
    }

    /// Calls the application with the size asked for last, if there is one
    /// and this is the window's thread. No lock is held during the call.
    pub(super) fn deliver(&self) {
        if *lock(&self.thread) != thread::current().id() {
            return;
        }
        let ((width, height), mut callback) = {
            let mut asked = lock(&self.asked);
            if asked.running {
                return;
            }
            let (Some(size), Some(callback)) = (asked.size.take(), asked.callback.take()) else {
                return;
            };
            asked.running = true;
            (size, callback)
        };
        callback(width, height);
        let mut asked = lock(&self.asked);
        asked.running = false;
        // Unless the application set another one meanwhile.
        asked.callback.get_or_insert(callback);
    }
}

pub(super) static HOST_GUI: clap_host_gui = clap_host_gui {
    resize_hints_changed: Some(host_resize_hints_changed),
    request_resize: Some(host_request_resize),
    request_show: Some(host_request_show_or_hide),
    request_hide: Some(host_request_show_or_hide),
    closed: Some(host_closed),
};

/// Nothing is kept: `can_resize` and `resize` ask the plugin each time.
unsafe extern "C" fn host_resize_hints_changed(_host: *const clap_host) {}

unsafe extern "C" fn host_request_resize(host: *const clap_host, width: u32, height: u32) -> bool {
    // SAFETY: plugins only receive host pointers we created.
    let Some(data) = (unsafe { host_data(host) }) else {
        return false;
    };
    let window = lock(&data.window).clone();
    window.is_some_and(|window| window.ask((width.max(1), height.max(1))))
}

/// The window around the plugin's is the application's to show and hide.
unsafe extern "C" fn host_request_show_or_hide(_host: *const clap_host) -> bool {
    false
}

/// Only a plugin's own floating window closes itself, and none is made.
unsafe extern "C" fn host_closed(_host: *const clap_host, _was_destroyed: bool) {}

// ---------------------------------------------------------------------------
// The editor
// ---------------------------------------------------------------------------

/// The kind of window this platform's plugins are put in.
fn platform_api() -> &'static CStr {
    if cfg!(target_os = "macos") {
        CLAP_WINDOW_API_COCOA
    } else if cfg!(target_os = "windows") {
        CLAP_WINDOW_API_WIN32
    } else {
        CLAP_WINDOW_API_X11
    }
}

// X11 windows are `c_ulong`, 64 bits on most platforms and not all.
#[allow(clippy::unnecessary_cast)]
fn window_of(parent: EditorParent) -> (&'static CStr, clap_window) {
    let (api, specific) = match parent {
        EditorParent::NsView(view) => (
            CLAP_WINDOW_API_COCOA,
            clap_window_handle {
                cocoa: view as *mut c_void,
            },
        ),
        EditorParent::Hwnd(window) => (
            CLAP_WINDOW_API_WIN32,
            clap_window_handle {
                win32: window as *mut c_void,
            },
        ),
        EditorParent::X11Window(id) => (
            CLAP_WINDOW_API_X11,
            clap_window_handle { x11: id as c_ulong },
        ),
    };
    let window = clap_window {
        api: api.as_ptr(),
        specific,
    };
    (api, window)
}

/// Whether the plugin has a window that can go inside the application's.
///
/// # Safety
/// `plugin` is a live plugin and `ext` is null or the gui extension that
/// plugin returned.
pub(super) unsafe fn has_editor(plugin: *const clap_plugin, ext: *const clap_plugin_gui) -> bool {
    // SAFETY: the caller's contract.
    let Some(gui) = (unsafe { ext.as_ref() }) else {
        return false;
    };
    gui.create.is_some()
        && gui.set_parent.is_some()
        && gui.is_api_supported.is_some_and(|supported| {
            // SAFETY: a main-thread call with a static C string.
            unsafe { supported(plugin, platform_api().as_ptr().cast::<c_char>(), false) }
        })
}

/// A hosted CLAP plugin's own window (its `gui` extension).
///
/// An instance has one window: while one editor holds it, creating another
/// fails. [`detach`](HostedEditor::detach) destroys the window and frees it
/// for the next; attaching again makes it anew.
pub struct ClapEditor {
    plugin: *const clap_plugin,
    ext: *const clap_plugin_gui,
    name: String,
    host: Arc<HostData>,
    gate: Arc<Gate>,
    resizer: Arc<Resizer>,
    /// Whether this editor holds the plugin's window.
    open: bool,
    attached: bool,
    /// The size last read from the plugin.
    size: (u32, u32),
    /// Keeps the library mapped for as long as the editor exists.
    _bundle: Arc<ClapBundle>,
}

// SAFETY: a window is created, attached, resized and destroyed on the
// application's UI thread; `Send` lets the editor travel there first. The
// pointers are used only inside `Gate::enter`, which `ClapPlugin::drop`
// waits for and closes before it destroys the plugin.
unsafe impl Send for ClapEditor {}

impl ClapEditor {
    pub(super) fn create(
        plugin: *const clap_plugin,
        ext: *const clap_plugin_gui,
        name: String,
        host: Arc<HostData>,
        gate: Arc<Gate>,
        bundle: Arc<ClapBundle>,
    ) -> Result<Self> {
        let mut editor = Self {
            plugin,
            ext,
            name,
            host,
            gate,
            resizer: Arc::new(Resizer::new()),
            open: false,
            attached: false,
            size: UNKNOWN_SIZE,
            _bundle: bundle,
        };
        editor.open()?;
        Ok(editor)
    }

    /// Makes the plugin's window, not yet inside another.
    fn open(&mut self) -> Result<()> {
        let gate = Arc::clone(&self.gate);
        gate.enter(|| {
            // SAFETY: the plugin is alive for the length of the call.
            if !unsafe { has_editor(self.plugin, self.ext) } {
                return Err(SuperbError::Unsupported(format!(
                    "{}: plugin does not provide a native editor",
                    self.name
                )));
            }
            {
                let mut window = lock(&self.host.window);
                if window.is_some() {
                    return Err(SuperbError::InvalidState {
                        why: "the plugin's window is already open",
                    });
                }
                *lock(&self.resizer.thread) = thread::current().id();
                *window = Some(Arc::clone(&self.resizer));
            }
            // SAFETY: `has_editor` checked the extension and `create`; the
            // plugin has no window, and is alive for the length of the call.
            let created = unsafe {
                (*self.ext)
                    .create
                    .is_some_and(|create| create(self.plugin, platform_api().as_ptr(), false))
            };
            if !created {
                lock(&self.host.window).take();
                return Err(msg(format!("{}: gui.create failed", self.name)));
            }
            self.open = true;
            Ok(())
        })?;
        self.size = self.read_size().unwrap_or(UNKNOWN_SIZE);
        Ok(())
    }

    /// The size the plugin gives its window now.
    fn read_size(&self) -> Option<(u32, u32)> {
        self.with_window(|gui| {
            let (mut width, mut height) = (0, 0);
            // SAFETY: both are valid out-parameters for the call.
            let known = gui
                .get_size
                .is_some_and(|get| unsafe { get(self.plugin, &mut width, &mut height) });
            Ok((known && width > 0 && height > 0).then_some((width, height)))
        })
        .ok()
        .flatten()
    }

    /// Runs `call` with the plugin alive and its window open.
    fn with_window<T>(&self, call: impl FnOnce(&clap_plugin_gui) -> Result<T>) -> Result<T> {
        self.gate.enter(|| {
            if !self.open {
                return Err(SuperbError::InvalidState {
                    why: "the plugin's window is not open",
                });
            }
            // SAFETY: `open` checked the extension, which lives as long as
            // the plugin, and the plugin is alive for the length of the call.
            call(unsafe { &*self.ext })
        })
    }

    /// Destroys the window. If the plugin has gone it took the window along.
    fn close(&mut self) {
        let _ = self.with_window(|gui| {
            // SAFETY: the window is open, and is destroyed once: `open` is
            // cleared below.
            unsafe {
                if let (true, Some(hide)) = (self.attached, gui.hide) {
                    hide(self.plugin);
                }
                if let Some(destroy) = gui.destroy {
                    destroy(self.plugin);
                }
            }
            lock(&self.host.window).take();
            Ok(())
        });
        self.open = false;
        self.attached = false;
    }
}

impl HostedEditor for ClapEditor {
    fn size(&self) -> (u32, u32) {
        self.read_size().unwrap_or(self.size)
    }

    fn can_resize(&self) -> bool {
        self.with_window(|gui| {
            // SAFETY: a main-thread call on a plugin with an open window.
            Ok(gui
                .can_resize
                .is_some_and(|can| unsafe { can(self.plugin) }))
        })
        .unwrap_or(false)
    }

    fn set_resize_callback(&mut self, cb: Box<dyn FnMut(u32, u32) + Send>) {
        lock(&self.resizer.asked).callback = Some(cb);
    }

    fn attach(&mut self, parent: EditorParent) -> Result<()> {
        let (api, window) = window_of(parent);
        if api != platform_api() {
            return Err(SuperbError::Unsupported(format!(
                "{}: editor does not support this platform window type",
                self.name
            )));
        }
        if self.attached {
            self.close();
        }
        if !self.open {
            self.open()?;
        }
        let placed = self.with_window(|gui| {
            // SAFETY: the caller guarantees the parent handle is a live
            // window of the platform; `window` outlives the call.
            let placed = gui
                .set_parent
                .is_some_and(|set_parent| unsafe { set_parent(self.plugin, &window) });
            if !placed {
                return Err(msg(format!("{}: gui.set_parent failed", self.name)));
            }
            // Some plugins show themselves in `set_parent` and say no here.
            // SAFETY: the window has a parent.
            let shown = gui.show.is_some_and(|show| unsafe { show(self.plugin) });
            if !shown {
                log::debug!("{}: gui.show returned false", self.name);
            }
            Ok(())
        });
        if let Err(error) = placed {
            self.close();
            return Err(error);
        }
        self.attached = true;
        self.size = self.read_size().unwrap_or(self.size);
        Ok(())
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let (mut width, mut height) = (width.max(1), height.max(1));
        if self.size() == (width, height) {
            return Ok(());
        }
        if !self.can_resize() {
            // Says so if the plugin or its window has gone.
            self.with_window(|_| Ok(()))?;
            return Err(SuperbError::Unsupported(format!(
                "{}: the plugin's window has one size",
                self.name
            )));
        }
        self.with_window(|gui| {
            if let Some(adjust) = gui.adjust_size {
                let asked = (width, height);
                // SAFETY: both are valid in-out parameters for the call.
                if !unsafe { adjust(self.plugin, &mut width, &mut height) } {
                    (width, height) = asked;
                }
            }
            // SAFETY: a main-thread call on a plugin with an open window.
            if gui
                .set_size
                .is_some_and(|set_size| unsafe { set_size(self.plugin, width, height) })
            {
                Ok(())
            } else {
                Err(msg(format!("{}: gui.set_size failed", self.name)))
            }
        })?;
        self.size = self.read_size().unwrap_or((width, height));
        Ok(())
    }

    fn detach(&mut self) {
        self.close();
    }
}

impl Drop for ClapEditor {
    fn drop(&mut self) {
        self.close();
    }
}

impl core::fmt::Debug for ClapEditor {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ClapEditor")
            .field("name", &self.name)
            .field("open", &self.open)
            .field("attached", &self.attached)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_runs_once_a_period_and_once_when_late() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut timers = Timers::default();
        let fast = timers.add(10, start);
        let slow = timers.add(25, start);
        assert!(timers.due(at(5)).is_empty());
        assert_eq!(timers.due(at(10)), [fast]);
        assert!(timers.due(at(11)).is_empty());
        assert_eq!(timers.due(at(90)), [fast, slow], "late, and once each");
        assert!(timers.due(at(95)).is_empty());
        assert!(timers.remove(fast) && !timers.remove(fast));
        assert!(!timers.has(fast) && timers.has(slow));
        assert_eq!(timers.due(at(200)), [slow]);
        // A period of nothing would never be over.
        let least = timers.add(0, at(200));
        assert!(timers.due(at(200)).is_empty());
        assert_eq!(timers.due(at(201)), [least]);
    }

    #[test]
    fn a_size_asked_for_reaches_the_application_on_the_windows_thread() {
        let resizer = Arc::new(Resizer::new());
        assert!(!resizer.ask((1, 1)), "nobody listens");
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (log, again) = (Arc::clone(&heard), Arc::clone(&resizer));
        lock(&resizer.asked).callback = Some(Box::new(move |w, h| {
            lock(&log).push((w, h));
            // The plugin answers a resize with another request.
            if w == 300 {
                assert!(again.ask((301, 200)));
            }
        }));
        assert!(resizer.ask((300, 200)));
        assert_eq!(*lock(&heard), [(300, 200)], "the second waits");
        resizer.deliver();
        assert_eq!(*lock(&heard), [(300, 200), (301, 200)]);

        let other = Arc::clone(&resizer);
        assert!(thread::spawn(move || other.ask((500, 400))).join().unwrap());
        assert_eq!(lock(&heard).len(), 2, "not on another thread");
        resizer.deliver();
        assert_eq!(lock(&heard)[2], (500, 400));
        resizer.deliver();
        assert_eq!(lock(&heard).len(), 3, "once");
    }
}
