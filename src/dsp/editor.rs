//! Format-agnostic plugin editor host and view traits, shared by VST3
//! (`vst3-export`) and Audio Unit v2 (`au-export`).
//!
//! Core `superb` has zero UI dependencies: an editor implementation lives in a
//! separate crate (such as `superb-native-ui` for `@superb/react`) and
//! implements [`EditorView`] over an [`EditorHost`].

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::{Info, Param, Unit};

const STATE_MAGIC: &[u8; 4] = b"SPB1";

/// A native parent window handle handed to [`EditorView::attach`] by the
/// plugin host.
#[derive(Clone, Copy, Debug)]
pub enum ParentWindow {
    /// macOS `NSView*` (VST3 `kPlatformTypeNSView` or AU CocoaUI `NSView`).
    NsView(*mut c_void),
    /// Windows `HWND` (VST3 `kPlatformTypeHWND`).
    Hwnd(*mut c_void),
    /// Linux X11 window ID (VST3 `kPlatformTypeX11EmbedWindowID`).
    X11(u64),
}

// SAFETY: only constructed and consumed on the host's UI thread.
unsafe impl Send for ParentWindow {}

/// An open plugin editor embedded inside a host window (VST3 `IPlugView` or
/// AU CocoaUI `NSView`).
///
/// Implementations live outside `superb` (for example in `superb-native-ui`
/// for `@superb/react` editors) so the core SDK stays free of UI dependencies.
pub trait EditorView: Send {
    /// Logical size `(width, height)` in pixels.
    fn size(&self) -> (u32, u32);
    /// Whether the editor supports host-driven resizing.
    fn resizable(&self) -> bool {
        false
    }
    /// Minimum and maximum logical size `((min_w, min_h), (max_w, max_h))`.
    fn size_bounds(&self) -> ((u32, u32), (u32, u32)) {
        let s = self.size();
        (s, s)
    }
    /// Attach the editor as a child of `parent`.
    fn attach(&mut self, parent: ParentWindow) -> Result<(), String>;
    /// Detach and release the child view. Called when the host closes the
    /// editor and before drop if still attached.
    fn detach(&mut self);
    /// Resize the attached child view to `(width, height)` logical pixels.
    fn resize(&mut self, width: u32, height: u32);
}

/// Constructs an [`EditorView`] for a plugin instance.
pub type EditorFactory = fn(EditorHost) -> Box<dyn EditorView>;

/// Format-specific host notification sink for user parameter edit gestures.
pub(crate) trait EditNotifier: Send + Sync {
    fn begin_edit(&self, id: u32);
    fn perform_edit(&self, id: u32, plain: f32, normalized: f64);
    fn end_edit(&self, id: u32);
}

/// Shared parameter, revision, and peak-meter state between a plugin's audio
/// thread, controller, and open [`EditorHost`] handles.
pub(crate) struct SharedParams {
    pub info: Info,
    pub params: &'static [Param],
    pub values: Box<[AtomicU32]>,
    pub stale: AtomicBool,
    pub revision: AtomicU64,
    pub peaks: [AtomicU32; 2],
    notifier: Mutex<Option<Arc<dyn EditNotifier>>>,
}

impl SharedParams {
    pub fn new(info: Info, params: &'static [Param]) -> Self {
        let values = params
            .iter()
            .map(|p| AtomicU32::new(p.default.to_bits()))
            .collect();
        Self {
            info,
            params,
            values,
            stale: AtomicBool::new(true),
            revision: AtomicU64::new(0),
            peaks: [
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
            ],
            notifier: Mutex::new(None),
        }
    }

    pub fn set_notifier(&self, notifier: Option<Arc<dyn EditNotifier>>) {
        if let Ok(mut slot) = self.notifier.lock() {
            *slot = notifier;
        }
    }

    pub fn param(&self, id: u32) -> Option<&'static Param> {
        self.params.get(id as usize)
    }

    pub fn value(&self, id: u32) -> Option<f32> {
        self.values
            .get(id as usize)
            .map(|v| f32::from_bits(v.load(Ordering::Relaxed)))
    }

    pub fn store(&self, id: u32, plain: f32) {
        if let (Some(param), Some(cell)) = (self.param(id), self.values.get(id as usize)) {
            let bits = param.clamp(plain).to_bits();
            if cell.swap(bits, Ordering::Relaxed) != bits {
                self.revision.fetch_add(1, Ordering::Release);
            }
        }
    }

    pub fn record_peak(&self, ch: usize, peak: f32) {
        let Some(cell) = self.peaks.get(ch) else {
            return;
        };
        let mut cur = cell.load(Ordering::Relaxed);
        while peak > f32::from_bits(cur) {
            match cell.compare_exchange_weak(
                cur,
                peak.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(next) => cur = next,
            }
        }
    }

    pub fn state_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(8 + self.params.len() * 8);
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&(self.params.len() as u32).to_le_bytes());
        for (id, param) in (0u32..).zip(self.params) {
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes.extend_from_slice(&self.value(id).unwrap_or(param.default).to_le_bytes());
        }
        bytes
    }

    pub fn load_state_bytes(&self, bytes: &[u8]) -> bool {
        let word = |at: usize| -> Option<[u8; 4]> { bytes.get(at..at + 4)?.try_into().ok() };
        if bytes.get(..4) != Some(STATE_MAGIC.as_slice()) {
            return false;
        }
        let Some(count) = word(4).map(u32::from_le_bytes) else {
            return false;
        };
        for i in 0..count as usize {
            let at = 8 + i * 8;
            let (Some(id), Some(value)) = (word(at), word(at + 4)) else {
                return false;
            };
            self.store(u32::from_le_bytes(id), f32::from_le_bytes(value));
        }
        self.stale.store(true, Ordering::Release);
        true
    }
}

/// Peak absolute sample value in a slice.
pub(crate) fn peak_of(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()))
}

/// Formats a parameter's plain value with its unit label.
pub(crate) fn display_param(param: &Param, plain: f32) -> String {
    let unit = param.unit.label();
    let number = match param.unit {
        Unit::Hz | Unit::Ms if plain.abs() >= 100.0 => format!("{plain:.0}"),
        Unit::Hz | Unit::Ms => format!("{plain:.1}"),
        Unit::Db if plain.abs() >= 10.0 => format!("{plain:.1}"),
        _ => format!("{plain:.2}"),
    };
    if unit.is_empty() {
        number
    } else {
        format!("{number} {unit}")
    }
}

/// Handle a plugin editor uses to read parameters and meters and to report
/// user edit gestures (`begin_edit` / `perform_edit` / `end_edit`) to the
/// plugin host (VST3 or Audio Unit).
#[derive(Clone)]
pub struct EditorHost {
    shared: Arc<SharedParams>,
}

impl EditorHost {
    pub(crate) fn new(shared: Arc<SharedParams>) -> Self {
        Self { shared }
    }

    /// Plugin metadata (`name`, `vendor`, `version`, `id`, `kind`).
    pub fn info(&self) -> Info {
        self.shared.info
    }

    /// All parameters declared by the plugin, indexed by parameter id.
    pub fn params(&self) -> &'static [Param] {
        self.shared.params
    }

    /// Current plain value of parameter `id`.
    pub fn value(&self, id: u32) -> Option<f32> {
        self.shared.value(id)
    }

    /// Current plain values of all parameters, in id order.
    pub fn values(&self) -> Vec<f32> {
        self.shared
            .values
            .iter()
            .map(|v| f32::from_bits(v.load(Ordering::Relaxed)))
            .collect()
    }

    /// Formatted display string for parameter `id` at plain value `plain`.
    pub fn display(&self, id: u32, plain: f32) -> String {
        match self.shared.param(id) {
            Some(param) => display_param(param, plain),
            None => String::new(),
        }
    }

    /// Monotonic counter incremented whenever any parameter value changes.
    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::Acquire)
    }

    /// Stereo output peak `[left, right]` accumulated since the previous call,
    /// atomically resetting the accumulator to zero.
    pub fn take_meters(&self) -> [f32; 2] {
        let zero = 0.0f32.to_bits();
        [
            f32::from_bits(self.shared.peaks[0].swap(zero, Ordering::Relaxed)),
            f32::from_bits(self.shared.peaks[1].swap(zero, Ordering::Relaxed)),
        ]
    }

    /// Starts a user edit gesture for parameter `id`.
    pub fn begin_edit(&self, id: u32) {
        if self.shared.param(id).is_none() {
            return;
        }
        let notifier = self.shared.notifier.lock().ok().and_then(|g| g.clone());
        if let Some(n) = notifier {
            n.begin_edit(id);
        }
    }

    /// Updates parameter `id` to plain value `plain` and notifies the host.
    pub fn perform_edit(&self, id: u32, plain: f32) {
        let Some(param) = self.shared.param(id) else {
            return;
        };
        let clamped = param.clamp(plain);
        self.shared.store(id, clamped);
        self.shared.stale.store(true, Ordering::Release);
        let normalized = f64::from(param.to_normalized(clamped));
        let notifier = self.shared.notifier.lock().ok().and_then(|g| g.clone());
        if let Some(n) = notifier {
            n.perform_edit(id, clamped, normalized);
        }
    }

    /// Finishes a user edit gesture for parameter `id`.
    pub fn end_edit(&self, id: u32) {
        if self.shared.param(id).is_none() {
            return;
        }
        let notifier = self.shared.notifier.lock().ok().and_then(|g| g.clone());
        if let Some(n) = notifier {
            n.end_edit(id);
        }
    }
}
