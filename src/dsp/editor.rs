//! Format-agnostic plugin editor host and view traits, shared by VST3
//! (`vst3-export`), Audio Unit v2 (`au-export`) and CLAP (`clap-export`).
//!
//! Core `superb` has zero UI dependencies: an editor implementation lives in a
//! separate module (such as [`crate::ui`]'s plugin editor for `@fantasycorp/superb`, feature `ui`) and
//! implements [`EditorView`] over an [`EditorHost`].

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::shared::SharedParams;
use super::wire::{PluginCommand, PluginParamState, PluginSnapshot};
use super::{Info, Kind, Param, Preset, Processor};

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
/// Implementations live outside this module (for example in `superb::ui`
/// for `@fantasycorp/superb` editors) so the core SDK stays free of UI dependencies.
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
    /// Opens the editor in a window of its own, titled `title`, and returns
    /// when it closes: for designing an editor outside a DAW (`superb
    /// dev`). An editor that cannot says so.
    fn run_standalone(&mut self, title: &str) -> Result<(), String> {
        let _ = title;
        Err("this editor cannot open a window of its own".into())
    }
}

/// The preview thread: runs `P` on a test signal at 48 kHz in 512-frame
/// blocks, about as fast as a device would ask, until the host is gone.
fn preview<P: Processor + Default>(shared: std::sync::Weak<SharedParams>) {
    use super::Event;
    const RATE: f32 = 48_000.0;
    const FRAMES: usize = 512;
    let mut processor = P::default();
    if processor.activate(RATE, FRAMES).is_err() {
        return;
    }
    let effect = processor.info().kind == Kind::Effect;
    let (mut left, mut right) = (vec![0.0f32; FRAMES], vec![0.0f32; FRAMES]);
    let mut events = Vec::with_capacity(64);
    let mut frame: u64 = 0;
    let block = std::time::Duration::from_secs_f32(FRAMES as f32 / RATE);
    let mut note: Option<u8> = None;
    while let Some(shared) = shared.upgrade() {
        events.clear();
        if shared.stale.swap(false, Ordering::Acquire) || frame == 0 {
            for index in 0..shared.params.len() as u32 {
                if let Some(value) = shared.value(index) {
                    events.push(Event::Param {
                        frame: 0,
                        id: index,
                        value,
                    });
                }
            }
        }
        if effect {
            // A 220 Hz tone at -12 dBFS, on for a second, off for half.
            let on = frame % (RATE as u64 * 3 / 2) < RATE as u64;
            for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                let t = (frame + i as u64) as f32 / RATE;
                let s = if on {
                    0.25 * (std::f32::consts::TAU * 220.0 * t).sin()
                } else {
                    0.0
                };
                (*l, *r) = (s, s);
            }
        } else {
            left.fill(0.0);
            right.fill(0.0);
            // A C major arpeggio, a note every quarter second.
            let step = RATE as u64 / 4;
            let at = frame % step;
            if at + FRAMES as u64 > step || frame == 0 {
                let offset = if frame == 0 { 0 } else { (step - at) as u32 };
                if let Some(pitch) = note.take() {
                    events.push(Event::note_off(offset, pitch));
                }
                let pitch = [60, 64, 67, 72][((frame / step) % 4) as usize];
                events.push(Event::note_on(offset, pitch, 0.8));
                note = Some(pitch);
            }
        }
        processor.process(&mut [&mut left[..], &mut right[..]], &events);
        shared.record_peak(0, super::shared::peak_of(&left));
        shared.record_peak(1, super::shared::peak_of(&right));
        shared.publish(&processor);
        drop(shared);
        frame += FRAMES as u64;
        std::thread::sleep(block);
    }
}

/// Constructs an [`EditorView`] for a plugin instance.
pub type EditorFactory = fn(EditorHost) -> Box<dyn EditorView>;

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

    /// A host for `P` that no plugin host is listening to: for an editor
    /// shown in a standalone window while you design it, and for tests.
    /// Edits change the values it holds and go nowhere else.
    pub fn detached<P: Processor + Default>() -> Self {
        let p = P::default();
        Self::new(Arc::new(
            SharedParams::new(p.info(), p.params(), p.presets()).with_meters(p.meters()),
        ))
    }

    /// A host for `P` that plays a test signal through a `P` of its own on
    /// a background thread (a tone through an effect, a slow arpeggio
    /// through an instrument), so an editor designed outside a DAW shows
    /// live meters and its edits are heard by the processor. The thread
    /// stops when the last clone of the host is dropped.
    pub fn preview<P: Processor + Default + 'static>() -> Self {
        let host = Self::detached::<P>();
        let shared = Arc::downgrade(&host.shared);
        let spawned = std::thread::Builder::new()
            .name("superb-preview".into())
            .spawn(move || preview::<P>(shared));
        if let Err(e) = spawned {
            log::warn!("superb: no preview thread: {e}");
        }
        host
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

    /// Formatted display string for parameter `id` at plain value `plain`
    /// ([`Param::display`]).
    pub fn display(&self, id: u32, plain: f32) -> String {
        self.shared
            .param(id)
            .map_or_else(String::new, |param| param.display(plain))
    }

    /// The presets the plugin ships with.
    pub fn presets(&self) -> &'static [Preset] {
        self.shared.presets
    }

    /// The preset last loaded, if any (an edit after it does not clear it).
    pub fn preset(&self) -> Option<usize> {
        self.shared.preset()
    }

    /// Loads preset `index` and tells the host every parameter changed;
    /// false when there is no such preset.
    pub fn load_preset(&self, index: usize) -> bool {
        if !self.shared.load_preset(index) {
            return false;
        }
        if let Some(n) = self.shared.notifier() {
            n.rescan(&self.shared);
        }
        true
    }

    /// Everything an editor shows, at this revision.
    pub fn snapshot(&self) -> PluginSnapshot {
        let info = self.info();
        let values = self.values();
        PluginSnapshot {
            revision: self.revision(),
            name: info.name.into(),
            vendor: info.vendor.into(),
            version: info.version.into(),
            kind: match info.kind {
                Kind::Effect => "effect",
                Kind::Instrument => "instrument",
                Kind::NoteEffect => "note-effect",
            }
            .into(),
            params: (0u32..)
                .zip(self.params())
                .map(|(index, p)| {
                    let value = values.get(index as usize).copied().unwrap_or(p.default);
                    PluginParamState {
                        index,
                        key: p.stable_key().into(),
                        name: p.name.into(),
                        min: p.min,
                        max: p.max,
                        default: p.default,
                        value,
                        normalized: p.to_normalized(value),
                        unit: p.unit.label().into(),
                        steps: p.steps,
                        labels: p.labels.iter().map(|l| l.to_string()).collect(),
                        display: p.display(value),
                    }
                })
                .collect(),
            presets: self.presets().iter().map(|p| p.name.to_string()).collect(),
            preset: self.preset().map(|i| i as u32),
            panicked: self.panicked(),
        }
    }

    /// Carries out an editor's command; true when a value or the preset
    /// changed (a new snapshot is due).
    pub fn apply(&self, command: &PluginCommand) -> bool {
        let before = self.revision();
        match *command {
            PluginCommand::Begin { index } => self.begin_edit(index),
            PluginCommand::Set { index, value } => self.perform_edit(index, value),
            PluginCommand::SetNormalized { index, normalized } => {
                if let Some(param) = self.shared.param(index) {
                    self.perform_edit(index, param.from_normalized(normalized));
                }
            }
            PluginCommand::End { index } => self.end_edit(index),
            PluginCommand::Reset { index } => {
                if let Some(param) = self.shared.param(index) {
                    self.begin_edit(index);
                    self.perform_edit(index, param.default);
                    self.end_edit(index);
                }
            }
            PluginCommand::Preset { index } => {
                self.load_preset(index as usize);
            }
        }
        self.revision() != before
    }

    /// The plugin's code panicked and the instance is silent until the
    /// host reactivates it: an editor can say so.
    pub fn panicked(&self) -> bool {
        self.shared.panicked.load(Ordering::Relaxed)
    }

    /// Monotonic counter incremented whenever any parameter value changes.
    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::Acquire)
    }

    /// The names of the plugin's own meters
    /// ([`Effect::METERS`](super::Effect::METERS)).
    pub fn meters(&self) -> &'static [&'static str] {
        self.shared.meter_names
    }

    /// Meter `index` as of the last block the plugin ran; 0 for one it does
    /// not have.
    pub fn meter(&self, index: usize) -> f32 {
        let value = self.shared.meters.get(index);
        value.map_or(0.0, |v| f32::from_bits(v.load(Ordering::Relaxed)))
    }

    /// Puts meter `index` at `value`, as a block would.
    #[cfg(all(test, feature = "ui"))]
    pub(crate) fn set_meter(&self, index: usize, value: f32) {
        self.shared.meters[index].store(value.to_bits(), Ordering::Relaxed);
    }

    /// Moves on with every block the plugin runs: an editor whose meters
    /// stand still because the host stopped can tell.
    #[cfg(feature = "ui")]
    pub(crate) fn blocks(&self) -> u32 {
        self.shared.blocks.load(Ordering::Relaxed)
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
        if let Some(n) = self.shared.notifier() {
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
        if let Some(n) = self.shared.notifier() {
            n.perform_edit(id, clamped, normalized);
        }
    }

    /// Finishes a user edit gesture for parameter `id`.
    pub fn end_edit(&self, id: u32) {
        if self.shared.param(id).is_none() {
            return;
        }
        if let Some(n) = self.shared.notifier() {
            n.end_edit(id);
        }
    }
}
