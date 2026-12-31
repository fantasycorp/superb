//! Format-agnostic plugin model.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::audio::buffers::PlanarBuffer;
use crate::audio::graph::{ProcessContext, ProcessStatus};
use crate::audio::{Result, SampleRate, SuperbError};

/// A plugin API.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginFormat {
    /// CLAP (`.clap` bundles).
    Clap,
    /// VST3 (`.vst3` bundles), hosted with the `vst3` feature; see
    /// [`crate::daw::primitives::plugins::vst3`].
    Vst3,
    /// A processor written with [`crate::plugin`] inside this program and
    /// registered with `plugins::processor`: no bundle, known by its
    /// `Info::id`.
    Processor,
}

impl PluginFormat {
    /// File extension of a bundle of this format (without the dot); empty
    /// for [`PluginFormat::Processor`], which has no bundle.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Clap => "clap",
            Self::Vst3 => "vst3",
            Self::Processor => "",
        }
    }
}

/// What a plugin says about itself before it is instantiated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDescriptor {
    /// Format the plugin was found in.
    pub format: PluginFormat,
    /// Stable, unique ID (e.g. `com.vendor.plugin`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Vendor / author.
    pub vendor: String,
    /// Version string as reported by the plugin.
    pub version: String,
    /// Free-form description.
    pub description: String,
    /// Feature tags (`instrument`, `audio-effect`, `stereo`, ...).
    pub features: Vec<String>,
    /// Bundle the plugin was loaded from.
    pub path: PathBuf,
}

impl PluginDescriptor {
    /// Creates a minimal descriptor (tests, in-process plugins).
    ///
    /// ```
    /// use superb::daw::primitives::plugins::{AudioPortLayout, PluginDescriptor, PluginFormat};
    ///
    /// let mut descriptor = PluginDescriptor::new(PluginFormat::Clap, "a.b", "AB");
    /// assert!(!descriptor.is_instrument());
    /// assert!(!descriptor.is_audio_effect());
    /// descriptor.features = vec!["instrument".into(), "synthesizer".into()];
    /// assert!(descriptor.is_instrument());
    /// descriptor.features.push("audio-effect".into());
    /// assert!(descriptor.is_audio_effect());
    /// assert_eq!(PluginFormat::Clap.extension(), "clap");
    /// assert_eq!(PluginFormat::Vst3.extension(), "vst3");
    /// assert_eq!(
    ///     AudioPortLayout::default(),
    ///     AudioPortLayout {
    ///         inputs: 0,
    ///         outputs: 0
    ///     }
    /// );
    /// ```
    pub fn new(format: PluginFormat, id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            format,
            id: id.into(),
            name: name.into(),
            vendor: String::new(),
            version: String::new(),
            description: String::new(),
            features: Vec::new(),
            path: PathBuf::new(),
        }
    }

    /// `true` if the plugin tags itself as an instrument.
    pub fn is_instrument(&self) -> bool {
        self.features.iter().any(|f| f == "instrument")
    }

    /// `true` if the plugin tags itself as an audio effect.
    pub fn is_audio_effect(&self) -> bool {
        self.features.iter().any(|f| f == "audio-effect")
    }

    /// `true` if the plugin tags itself as a note effect: notes in, notes
    /// out, no sound of its own.
    pub fn is_note_effect(&self) -> bool {
        self.features.iter().any(|f| f == "note-effect")
    }
}

/// A plugin parameter's id: the plugin's own numbering (a CLAP
/// `clap_id`), stable across versions of the plugin and saved with the
/// session. Kept apart from other numbers so a parameter index, a value or
/// an insert id cannot be passed where it belongs. Any `u32` is a valid id;
/// [`ParamInfo::id`] says which ones a plugin has.
///
/// ```
/// use superb::daw::primitives::plugins::PluginParamId;
///
/// let gain = PluginParamId::new(7);
/// assert_eq!(gain.raw(), 7);
/// assert_eq!(PluginParamId::from(7), gain);
/// assert_eq!(gain.to_string(), "7");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PluginParamId(u32);

impl PluginParamId {
    /// The parameter the plugin numbers `id`.
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    /// The plugin's own number for it.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl From<u32> for PluginParamId {
    fn from(id: u32) -> Self {
        Self(id)
    }
}

impl From<PluginParamId> for u32 {
    fn from(id: PluginParamId) -> Self {
        id.0
    }
}

impl std::fmt::Display for PluginParamId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One automatable parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamInfo {
    /// Stable parameter id (the plugin's own numbering).
    pub id: PluginParamId,
    /// Display name.
    pub name: String,
    /// Grouping path (`"Filter/Envelope"`), empty if none.
    pub module: String,
    /// Smallest value.
    pub min: f64,
    /// Largest value.
    pub max: f64,
    /// Value after instantiation.
    pub default: f64,
    /// May be automated by the host.
    pub automatable: bool,
    /// Takes integer steps only.
    pub stepped: bool,
    /// Not meant for the user interface.
    pub hidden: bool,
    /// Cannot be written by the host.
    pub readonly: bool,
    /// This is the plugin's bypass switch.
    pub bypass: bool,
}

/// Channel counts of a plugin's main audio input and output ports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioPortLayout {
    /// Channels on the main input (`0` for instruments / generators).
    pub inputs: usize,
    /// Channels on the main output (`0` for analysers).
    pub outputs: usize,
}

/// A parameter move queued for the audio thread.
///
/// ```
/// use superb::daw::primitives::plugins::ParamChange;
///
/// let now = ParamChange::new(7, 0.5);
/// assert_eq!((now.id.raw(), now.value, now.frame), (7, 0.5, 0));
/// assert_eq!(now.at(32).frame, 32);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamChange {
    /// [`ParamInfo::id`].
    pub id: PluginParamId,
    /// New plain value in `[min, max]`.
    pub value: f64,
    /// Where in the block the change lands: frames after the start of the
    /// block that picks it up. `0` is the start of the block; a frame past
    /// the end of the block lands on its last frame. A format that cannot
    /// place a change inside a block applies it at the start.
    pub frame: u32,
}

impl ParamChange {
    /// A change that lands at the start of the next block.
    pub fn new(id: impl Into<PluginParamId>, value: f64) -> Self {
        Self {
            id: id.into(),
            value,
            frame: 0,
        }
    }

    /// The same change, landing `frame` frames into the block (builder
    /// style).
    pub fn at(mut self, frame: u32) -> Self {
        self.frame = frame;
        self
    }
}

/// Something a plugin did to one of its own parameters: the user turned a
/// control in the plugin's own view, or the plugin moved it itself. The
/// host hears of it after the block it happened in
/// ([`PluginInstance::drain_changes`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PluginChange {
    /// The parameter now has this plain value.
    Value {
        /// [`ParamInfo::id`].
        id: PluginParamId,
        /// The value the plugin gave it.
        value: f64,
    },
    /// The user took hold of the parameter's control. Values follow until
    /// [`Released`](Self::Released).
    Touched {
        /// [`ParamInfo::id`].
        id: PluginParamId,
    },
    /// The user let go of the parameter's control.
    Released {
        /// [`ParamInfo::id`].
        id: PluginParamId,
    },
}

/// A hosted plugin, whatever its format.
///
/// Threading contract (mirrors CLAP's): `activate`, `deactivate`,
/// `param_value`, `save_state`, `load_state` and `params` are main-thread
/// calls; `process`, `reset`, `drain_changes`, `set_param` and
/// `set_param_at` (which only queue) are audio-thread safe once active and
/// must not allocate.
/// Native parent window handle passed when embedding a hosted plugin's editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorParent {
    /// macOS `NSView *` address.
    NsView(usize),
    /// Windows `HWND` address.
    Hwnd(usize),
    /// Linux X11 window ID.
    X11Window(u32),
}

impl EditorParent {
    /// Wraps a macOS `NSView *`.
    pub fn ns_view(ptr: *mut core::ffi::c_void) -> Self {
        Self::NsView(ptr as usize)
    }
    /// Wraps a Windows `HWND`.
    pub fn hwnd(ptr: *mut core::ffi::c_void) -> Self {
        Self::Hwnd(ptr as usize)
    }
}

/// A hosted plugin's own window content (VST3 `IPlugView`, CLAP `gui`), to
/// put inside a window of the application's.
///
/// Every call is made on the application's UI thread. Call
/// [`attach`](Self::attach) with a platform parent window handle, and
/// [`detach`](Self::detach) (or drop the handle) before destroying the parent.
/// Sizes are in the platform's own window units: points on macOS, pixels on
/// Windows and X11.
///
/// While it is open, call `plugins::service` on the UI's timer (or
/// [`PluginControl::service`] without a session): some plugins draw and
/// answer the mouse only then. When the plugin is removed or loaded again
/// the content goes with it, and `attach` and `resize` fail.
pub trait HostedEditor: Send {
    /// The size the plugin wants to be, `(width, height)`.
    fn size(&self) -> (u32, u32);
    /// Whether the plugin editor supports resizing.
    fn can_resize(&self) -> bool {
        false
    }
    /// Registers a callback for when the plugin asks for a new size (VST3
    /// `IPlugFrame::resizeView`, CLAP `request_resize`): make the window
    /// around it that size. Set it before [`attach`](Self::attach).
    fn set_resize_callback(&mut self, cb: Box<dyn FnMut(u32, u32) + Send>) {
        let _ = cb;
    }
    /// Attaches the plugin's native view inside `parent`.
    fn attach(&mut self, parent: EditorParent) -> Result<()>;
    /// Tells the plugin the window around it is now `(width, height)`. It
    /// may settle on another size: read [`size`](Self::size) after.
    fn resize(&mut self, width: u32, height: u32) -> Result<()>;
    /// Detaches the plugin's native view from its parent.
    fn detach(&mut self);
}

/// A hosted plugin instance (CLAP or VST3).
pub trait PluginInstance: Send {
    /// Static description.
    fn descriptor(&self) -> &PluginDescriptor;

    /// Main audio port channel counts.
    fn ports(&self) -> AudioPortLayout;

    /// All parameters, in the plugin's order.
    fn params(&self) -> &[ParamInfo];

    /// Current plain value of a parameter.
    fn param_value(&self, id: u32) -> Result<f64>;

    /// Queues a parameter change for the next `process` call (or applies it
    /// immediately while inactive). Fails for unknown IDs or a full queue.
    fn set_param(&mut self, id: u32, value: f64) -> Result<()>;

    /// As [`set_param`](Self::set_param), landing `frame` frames into the
    /// next block ([`ParamChange::frame`]). The default applies the change
    /// at the start of the block: a format that can place a change inside
    /// a block overrides it.
    fn set_param_at(&mut self, id: u32, value: f64, frame: u32) -> Result<()> {
        let _ = frame;
        self.set_param(id, value)
    }

    /// Hands `sink` every change the plugin made to its own parameters
    /// since the last call, in order ([`PluginChange`]). Audio-thread
    /// safe and must not allocate. The default has nothing to hand over.
    fn drain_changes(&mut self, sink: &mut dyn FnMut(PluginChange)) {
        let _ = sink;
    }

    /// Prepares for processing at `sample_rate` with blocks of at most
    /// `max_frames`. May allocate.
    fn activate(&mut self, sample_rate: SampleRate, max_frames: usize) -> Result<()>;

    /// Releases processing resources.
    fn deactivate(&mut self);

    /// `true` between a successful `activate` and `deactivate`.
    fn is_active(&self) -> bool;

    /// Clears internal state (voices, delay lines) without reallocating.
    fn reset(&mut self);

    /// Renders one block. `input`/`output` follow [`ports`](Self::ports).
    fn process(
        &mut self,
        ctx: &ProcessContext<'_>,
        input: &PlanarBuffer,
        output: &mut PlanarBuffer,
    ) -> ProcessStatus;

    /// Processing latency once active.
    fn latency_frames(&self) -> usize;

    /// Serialises the plugin's full state.
    fn save_state(&mut self) -> Result<Vec<u8>>;

    /// Restores state produced by [`save_state`](Self::save_state).
    fn load_state(&mut self, bytes: &[u8]) -> Result<()>;

    /// The main-thread side of this instance, for a caller that has handed
    /// the instance itself to the audio thread and still has to read its
    /// parameters or save its state. `None` when the format gives no way
    /// to do that beside `process`; the default.
    fn control(&self) -> Option<Box<dyn PluginControl>> {
        None
    }

    /// Whether this plugin provides a native editor view.
    fn has_editor(&self) -> bool {
        false
    }

    /// Creates a native editor view for this plugin.
    fn create_editor(&self) -> Result<Box<dyn HostedEditor>> {
        Err(SuperbError::Unsupported(
            "plugin has no native editor".into(),
        ))
    }
}

/// The main-thread side of a plugin whose instance runs on the audio
/// thread: what a host may ask of a plugin while it processes.
///
/// A [`PluginInstance`] is owned by whoever processes it, so once it sits
/// in a running graph the control thread cannot reach it. This handle,
/// taken with [`PluginInstance::control`] before the instance is handed
/// over, is how the control thread still reads a parameter and saves or
/// restores the state. Every call fails cleanly once the instance has been
/// dropped.
pub trait PluginControl: Send {
    /// Current plain value of a parameter.
    fn param_value(&self, id: u32) -> Result<f64>;

    /// Serialises the plugin's full state.
    fn save_state(&self) -> Result<Vec<u8>>;

    /// Restores state produced by `save_state`.
    fn load_state(&self, bytes: &[u8]) -> Result<()>;

    /// What the plugin has asked of its host since this was last called
    /// (each request is handed out once). The default asks for nothing:
    /// a format that cannot ask keeps it.
    fn take_requests(&self) -> PluginRequests {
        PluginRequests::default()
    }

    /// Gives the plugin the main-thread time it has asked for: its timers,
    /// and a call back it wanted (CLAP `timer-support` and
    /// `request_callback`). Call it regularly on the UI thread, about 30
    /// times a second while the plugin's window is open; `plugins::service`
    /// does it for every plugin of a session. The default has nothing to do.
    fn service(&self) {}

    /// Whether this plugin provides a native editor view.
    fn has_editor(&self) -> bool {
        false
    }

    /// Creates a native editor view for this plugin.
    fn create_editor(&self) -> Result<Box<dyn HostedEditor>> {
        Err(SuperbError::Unsupported(
            "plugin has no native editor".into(),
        ))
    }
}

/// What a running plugin asked its host for, in terms common to every
/// format; `plugins::service` acts on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PluginRequests {
    /// Load it again from its saved state: its channels, latency or
    /// parameter list changed (VST3 `restartComponent` with
    /// `kReloadComponent`, `kIoChanged`, `kLatencyChanged`,
    /// `kParamTitlesChanged` or `kParamIDMappingChanged`; CLAP
    /// `request_restart` or `params.rescan` with `INFO`, `TEXT` or `ALL`).
    pub reload: bool,
    /// Read its parameter values again: it moved them itself, a preset
    /// loaded in its own view for example (VST3 `kParamValuesChanged`, CLAP
    /// `params.rescan` with `VALUES`).
    pub values: bool,
}

impl PluginRequests {
    /// Whether anything was asked.
    pub fn any(self) -> bool {
        self.reload || self.values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_helpers() {
        let mut d = PluginDescriptor::new(PluginFormat::Clap, "a.b", "AB");
        assert!(!d.is_instrument() && !d.is_audio_effect());
        d.features = vec!["instrument".into(), "synthesizer".into()];
        assert!(d.is_instrument());
        d.features.push("audio-effect".into());
        assert!(d.is_audio_effect());
        assert_eq!(PluginFormat::Clap.extension(), "clap");
        assert_eq!(PluginFormat::Vst3.extension(), "vst3");
        assert_eq!(
            AudioPortLayout::default(),
            AudioPortLayout {
                inputs: 0,
                outputs: 0
            }
        );
    }
}
