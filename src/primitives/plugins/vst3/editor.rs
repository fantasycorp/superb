//! Native editor hosting for VST3 plugins (`IPlugView` + `IPlugFrame`).
//!
//! Creates a plugin's native editor view from its `IEditController`, supplies a
//! real COM `IPlugFrame` so plugin-initiated resizes (`resizeView`) notify the
//! host window, attaches it to a parent handle (`NSView`, `HWND`, or X11
//! window), and tears it down cleanly on `detach` or `Drop`.

use std::ffi::c_void;
use std::ptr;
use std::sync::{Arc, Mutex};

use vst3::Steinberg::Vst::{IEditController, IEditControllerTrait, ViewType};
use vst3::Steinberg::{
    kInvalidArgument, kNotImplemented, kResultOk, kResultTrue, tresult, FIDString, IPlugFrame,
    IPlugFrameTrait, IPlugView, IPlugViewTrait, ViewRect,
};
use vst3::{ComPtr, ComWrapper};

use super::module::{msg, Vst3Module};
use crate::primitives::plugins::{EditorParent, HostedEditor};
use crate::primitives::{Result, SuperbError};

type ResizeCallback = Box<dyn FnMut(u32, u32) + Send>;

/// Host-side `IPlugFrame` passed to a hosted plugin's `IPlugView::setFrame`.
struct PlugFrame {
    on_resize: Mutex<Option<ResizeCallback>>,
}

impl PlugFrame {
    fn new() -> Self {
        Self {
            on_resize: Mutex::new(None),
        }
    }

    fn set_callback(&self, cb: ResizeCallback) {
        if let Ok(mut slot) = self.on_resize.lock() {
            *slot = Some(cb);
        }
    }
}

impl vst3::Class for PlugFrame {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for PlugFrame {
    unsafe fn resizeView(&self, view: *mut IPlugView, new_size: *mut ViewRect) -> tresult {
        if new_size.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `new_size` was checked non-null; caller owns it for the call.
        let rect = unsafe { &*new_size };
        let w = (rect.right - rect.left).max(1) as u32;
        let h = (rect.bottom - rect.top).max(1) as u32;
        if let Ok(mut slot) = self.on_resize.lock() {
            if let Some(cb) = slot.as_mut() {
                cb(w, h);
            }
        }
        if !view.is_null() {
            // SAFETY: caller passed a live `IPlugView` pointer.
            unsafe {
                let vtbl = (*view).vtbl;
                ((*vtbl).onSize)(view, new_size);
            }
        }
        kResultOk
    }
}

fn platform_type_for(parent: EditorParent) -> (*mut c_void, FIDString) {
    match parent {
        EditorParent::NsView(ptr) => (ptr as *mut c_void, c"NSView".as_ptr().cast()),
        EditorParent::Hwnd(ptr) => (ptr as *mut c_void, c"HWND".as_ptr().cast()),
        EditorParent::X11Window(id) => (
            id as usize as *mut c_void,
            c"X11EmbedWindowID".as_ptr().cast(),
        ),
    }
}

/// Probe whether `controller` provides an `"editor"` `IPlugView`.
pub(crate) fn probe_editor(controller: &ComPtr<IEditController>) -> bool {
    // SAFETY: `controller` is a live `IEditController`; `kEditor` is a static C string.
    let raw = unsafe { controller.createView(ViewType::kEditor as FIDString) };
    if raw.is_null() {
        return false;
    }
    // SAFETY: `createView` returned a newly owned COM pointer (refcount 1).
    let _owned = unsafe { ComPtr::from_raw(raw) };
    true
}

/// A live native editor view created from a hosted VST3 plugin's `IEditController`.
pub struct Vst3Editor {
    view: ComPtr<IPlugView>,
    frame: ComWrapper<PlugFrame>,
    attached: bool,
    alive: Arc<Mutex<bool>>,
    name: Arc<str>,
    _module: Arc<Vst3Module>,
}

// SAFETY: VST3 editor views are created, attached, resized, and destroyed on the
// host UI (main) thread; `Send` allows returning `Box<dyn HostedEditor>` across
// session APIs before attaching on the UI thread.
unsafe impl Send for Vst3Editor {}

impl Vst3Editor {
    /// Creates an editor view from `controller`.
    pub(crate) fn create(
        controller: &ComPtr<IEditController>,
        alive: Arc<Mutex<bool>>,
        name: Arc<str>,
        module: Arc<Vst3Module>,
    ) -> Result<Self> {
        // SAFETY: `controller` is live and `kEditor` is a valid C string.
        let raw = unsafe { controller.createView(ViewType::kEditor as FIDString) };
        let Some(view) = (unsafe { ComPtr::from_raw(raw) }) else {
            return Err(SuperbError::Unsupported(format!(
                "{name}: plugin does not provide a native editor"
            )));
        };
        Ok(Self {
            view,
            frame: ComWrapper::new(PlugFrame::new()),
            attached: false,
            alive,
            name,
            _module: module,
        })
    }

    fn is_alive(&self) -> bool {
        self.alive.lock().is_ok_and(|g| *g)
    }
}

impl HostedEditor for Vst3Editor {
    fn size(&self) -> (u32, u32) {
        if !self.is_alive() {
            return (0, 0);
        }
        let mut rect = ViewRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `self.view` is a live `IPlugView`.
        let res = unsafe { self.view.getSize(&mut rect) };
        if res == kResultOk {
            (
                (rect.right - rect.left).max(1) as u32,
                (rect.bottom - rect.top).max(1) as u32,
            )
        } else {
            (400, 300)
        }
    }

    fn can_resize(&self) -> bool {
        if !self.is_alive() {
            return false;
        }
        // SAFETY: `self.view` is a live `IPlugView`.
        unsafe { self.view.canResize() == kResultTrue }
    }

    fn set_resize_callback(&mut self, cb: Box<dyn FnMut(u32, u32) + Send>) {
        self.frame.set_callback(cb);
    }

    fn attach(&mut self, parent: EditorParent) -> Result<()> {
        if !self.is_alive() {
            return Err(SuperbError::InvalidState {
                why: "the plugin instance has been dropped",
            });
        }
        if self.attached {
            self.detach();
        }
        let (parent_ptr, platform) = platform_type_for(parent);
        // SAFETY: `self.view` is live and `platform` is a static null-terminated string.
        let supported = unsafe { self.view.isPlatformTypeSupported(platform) };
        if supported != kResultOk && supported != kNotImplemented {
            return Err(SuperbError::Unsupported(format!(
                "{}: editor does not support this platform window type",
                self.name
            )));
        }
        if let Some(frame_ref) = self.frame.as_com_ref::<IPlugFrame>() {
            // SAFETY: `self.frame` outlives the attachment and is cleared in `detach`.
            unsafe { self.view.setFrame(frame_ref.as_ptr()) };
        }
        // SAFETY: caller guarantees `parent_ptr` is a valid platform view handle.
        let res = unsafe { self.view.attached(parent_ptr, platform) };
        if res != kResultOk {
            // SAFETY: clear frame on failed attach.
            unsafe { self.view.setFrame(ptr::null_mut()) };
            return Err(msg(format!(
                "{}: IPlugView::attached failed ({res})",
                self.name
            )));
        }
        self.attached = true;
        Ok(())
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if !self.is_alive() {
            return Err(SuperbError::InvalidState {
                why: "the plugin instance has been dropped",
            });
        }
        let mut rect = ViewRect {
            left: 0,
            top: 0,
            right: width.max(1) as i32,
            bottom: height.max(1) as i32,
        };
        // SAFETY: `self.view` is live; `checkSizeConstraint` may adjust `rect`.
        unsafe {
            let _ = self.view.checkSizeConstraint(&mut rect);
            let res = self.view.onSize(&mut rect);
            if res != kResultOk && res != kNotImplemented {
                return Err(msg(format!(
                    "{}: IPlugView::onSize failed ({res})",
                    self.name
                )));
            }
        }
        Ok(())
    }

    fn detach(&mut self) {
        if !self.attached {
            return;
        }
        self.attached = false;
        if self.is_alive() {
            // SAFETY: balancing `attached` and `setFrame`.
            unsafe {
                let _ = self.view.removed();
                let _ = self.view.setFrame(ptr::null_mut());
            }
        }
    }
}

impl Drop for Vst3Editor {
    fn drop(&mut self) {
        self.detach();
    }
}
