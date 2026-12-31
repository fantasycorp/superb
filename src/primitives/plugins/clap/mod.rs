//! CLAP host (feature `clap`).
//!
//! [`ClapBundle`] wraps a loaded `.clap` shared library (or an in-process
//! [`clap_plugin_entry`]) and its plugin factory; [`ClapPlugin`] is one
//! instance created from it, implementing [`PluginInstance`].
//!
//! The host follows the CLAP threading model: `ClapBundle::load`,
//! `instantiate`, `activate`, `deactivate`, `save_state`, `load_state` and
//! `param_value` are main-thread calls; `process` is the audio-thread call
//! and never allocates (event lists, channel pointer tables and the
//! transport event are pre-allocated in `activate`). Input events reach
//! the plugin in time order, each at its frame inside the block; the
//! parameter values and gestures the plugin sends back are kept for
//! `drain_changes`. `start_processing` is
//! issued lazily from the first `process` call and `stop_processing` from
//! `deactivate`, so both happen on the thread that drives audio in an
//! offline render and on the callback thread of a live stream.
//!
//! Every unsafe block names the invariant it relies on; the plugin-side
//! contract is the CLAP ABI itself.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::Instant;

use crate::primitives::buffers::PlanarBuffer;
use crate::primitives::graph::{ProcessContext, ProcessStatus};
use crate::primitives::midi::{MidiEvent, MidiMessage};
use crate::primitives::plugins::{HostedEditor, PluginControl, PluginRequests};
use crate::primitives::{Result, SampleRate, SuperbError};
use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::{
    clap_event_header, clap_event_midi, clap_event_note, clap_event_param_gesture,
    clap_event_param_value, clap_event_transport, clap_input_events, clap_output_events,
    CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_MIDI, CLAP_EVENT_NOTE_OFF, CLAP_EVENT_NOTE_ON,
    CLAP_EVENT_PARAM_GESTURE_BEGIN, CLAP_EVENT_PARAM_GESTURE_END, CLAP_EVENT_PARAM_VALUE,
    CLAP_EVENT_TRANSPORT, CLAP_TRANSPORT_HAS_BEATS_TIMELINE, CLAP_TRANSPORT_HAS_SECONDS_TIMELINE,
    CLAP_TRANSPORT_HAS_TEMPO, CLAP_TRANSPORT_IS_PLAYING,
};
use clap_sys::ext::audio_ports::{
    clap_audio_port_info, clap_plugin_audio_ports, CLAP_EXT_AUDIO_PORTS,
};
use clap_sys::ext::gui::{clap_host_gui, clap_plugin_gui, CLAP_EXT_GUI};
use clap_sys::ext::latency::{clap_plugin_latency, CLAP_EXT_LATENCY};
use clap_sys::ext::params::{
    clap_host_params, clap_param_clear_flags, clap_param_info, clap_param_rescan_flags,
    clap_plugin_params, CLAP_EXT_PARAMS, CLAP_PARAM_IS_AUTOMATABLE, CLAP_PARAM_IS_BYPASS,
    CLAP_PARAM_IS_HIDDEN, CLAP_PARAM_IS_READONLY, CLAP_PARAM_IS_STEPPED, CLAP_PARAM_RESCAN_ALL,
    CLAP_PARAM_RESCAN_INFO, CLAP_PARAM_RESCAN_TEXT, CLAP_PARAM_RESCAN_VALUES,
};
use clap_sys::ext::state::{clap_plugin_state, CLAP_EXT_STATE};
use clap_sys::ext::timer_support::{
    clap_host_timer_support, clap_plugin_timer_support, CLAP_EXT_TIMER_SUPPORT,
};
use clap_sys::factory::plugin_factory::{clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID};
use clap_sys::fixedpoint::{CLAP_BEATTIME_FACTOR, CLAP_SECTIME_FACTOR};
use clap_sys::host::clap_host;
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::{clap_process, CLAP_PROCESS_ERROR, CLAP_PROCESS_SLEEP};
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::{clap_version_is_compatible, CLAP_VERSION};

use crate::primitives::plugins::{
    AudioPortLayout, ParamInfo, PluginChange, PluginDescriptor, PluginFormat, PluginInstance,
};

mod editor;
#[cfg(test)]
pub(crate) mod test_plugin;

pub use editor::ClapEditor;

/// Events the host can queue for one block (parameter changes + MIDI).
pub const EVENT_CAPACITY: usize = 1024;
/// Largest channel count the host tables are sized for.
const MAX_CHANNELS: usize = 64;

const HOST_NAME: &CStr = c"Superb SDK";
const HOST_VENDOR: &CStr = c"Superb";
const HOST_URL: &CStr = c"https://github.com/fantasycorp/superb";
const HOST_VERSION: &CStr =
    match CStr::from_bytes_with_nul(concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes()) {
        Ok(v) => v,
        Err(_) => panic!("the crate version has no NUL"),
    };

fn msg(text: impl Into<String>) -> SuperbError {
    SuperbError::Message(text.into())
}

/// Copies a C string into a `String` (empty for null).
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string that outlives the call.
unsafe fn c_to_string(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: guaranteed by the caller.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// Converts a NUL-padded fixed array into a `String`.
fn fixed_to_string(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Builds a [`PluginDescriptor`] from a CLAP descriptor.
///
/// # Safety
/// `desc` must be a valid descriptor whose strings outlive the call.
unsafe fn descriptor_from(desc: &clap_plugin_descriptor, path: &Path) -> PluginDescriptor {
    let mut features = Vec::new();
    if !desc.features.is_null() {
        let mut p = desc.features;
        // SAFETY: `features` is a null-terminated array of C strings per the CLAP ABI.
        while !unsafe { *p }.is_null() {
            features.push(unsafe { c_to_string(*p) });
            p = unsafe { p.add(1) };
        }
    }
    // SAFETY: descriptor strings are static per the CLAP ABI.
    unsafe {
        PluginDescriptor {
            format: PluginFormat::Clap,
            id: c_to_string(desc.id),
            name: c_to_string(desc.name),
            vendor: c_to_string(desc.vendor),
            version: c_to_string(desc.version),
            description: c_to_string(desc.description),
            features,
            path: path.to_path_buf(),
        }
    }
}

// ---------------------------------------------------------------------------
// Bundle
// ---------------------------------------------------------------------------

/// A loaded CLAP bundle: entry point + plugin factory.
///
/// Shared by every instance created from it (`Arc`), so the library stays
/// mapped and `deinit` runs only after the last plugin is destroyed.
///
/// ```
/// use superb::primitives::plugins::clap::{ClapBundle, EVENT_CAPACITY};
///
/// assert_eq!(EVENT_CAPACITY, 1024);
/// let missing = std::path::Path::new("/tmp/superb-doc-no-such-plugin.clap");
/// let err = ClapBundle::load(missing).unwrap_err();
/// assert!(err.to_string().contains("not found"));
/// ```
pub struct ClapBundle {
    path: PathBuf,
    entry: *const clap_plugin_entry,
    factory: *const clap_plugin_factory,
    /// Kept alive as long as any pointer into the library exists. Dropped
    /// after `deinit` (field order).
    _library: Option<libloading::Library>,
}

// SAFETY: the CLAP factory is documented as thread-safe for enumeration; the
// raw pointers are never dereferenced after the bundle is dropped, and
// `create_plugin`/`deinit` are only issued from a single thread at a time by
// this host. Sharing the bundle between threads (via `Arc`) is therefore
// sound as far as this host uses it.
unsafe impl Send for ClapBundle {}
unsafe impl Sync for ClapBundle {}

impl ClapBundle {
    /// Loads a `.clap` shared library (on macOS, a `.clap` bundle directory)
    /// and initialises its entry point.
    pub fn load(path: impl AsRef<Path>) -> Result<Arc<Self>> {
        let path = path.as_ref().to_path_buf();
        let binary = resolve_binary(&path)?;
        // SAFETY: loading a plugin library runs its constructors — inherent
        // to hosting; the caller chose the file.
        let library = unsafe { libloading::Library::new(&binary) }
            .map_err(|e| msg(format!("load {}: {e}", binary.display())))?;
        let entry: *const clap_plugin_entry = {
            // SAFETY: `clap_entry` is the exported `clap_plugin_entry` every
            // CLAP bundle defines. A data symbol's value is its address, so
            // it is asked for as a pointer to the entry (asking for the
            // struct itself is refused: it is not pointer-sized).
            let symbol = unsafe { library.get::<*const clap_plugin_entry>(b"clap_entry\0") }
                .map_err(|e| msg(format!("{}: no clap_entry symbol: {e}", binary.display())))?;
            *symbol
        };
        // SAFETY: `entry` points into `library`, which the bundle keeps alive.
        let bundle = unsafe { Self::init(entry, path, Some(library)) }?;
        Ok(Arc::new(bundle))
    }

    /// Wraps an entry point that is already linked into the process
    /// (statically linked plugins, tests). `path` is what the plugin is told
    /// as its bundle path.
    pub fn from_entry(
        entry: &'static clap_plugin_entry,
        path: impl Into<PathBuf>,
    ) -> Result<Arc<Self>> {
        // SAFETY: a `'static` reference is valid for the whole program.
        let bundle = unsafe { Self::init(entry, path.into(), None) }?;
        Ok(Arc::new(bundle))
    }

    /// # Safety
    /// `entry` must stay valid for as long as the returned bundle lives.
    unsafe fn init(
        entry: *const clap_plugin_entry,
        path: PathBuf,
        library: Option<libloading::Library>,
    ) -> Result<Self> {
        // SAFETY: guaranteed by the caller.
        let e = unsafe { &*entry };
        if !clap_version_is_compatible(e.clap_version) {
            return Err(msg(format!(
                "{}: CLAP version {}.{}.{} is not compatible",
                path.display(),
                e.clap_version.major,
                e.clap_version.minor,
                e.clap_version.revision
            )));
        }
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| msg("bundle path contains NUL"))?;
        let init = e.init.ok_or_else(|| msg("clap_entry.init is missing"))?;
        // SAFETY: calling the entry's init with a valid path string, once.
        if !unsafe { init(c_path.as_ptr()) } {
            return Err(msg(format!("{}: clap_entry.init failed", path.display())));
        }
        let get_factory = e
            .get_factory
            .ok_or_else(|| msg("clap_entry.get_factory is missing"))?;
        // SAFETY: the entry is initialised; the factory ID is the standard one.
        let factory =
            unsafe { get_factory(CLAP_PLUGIN_FACTORY_ID.as_ptr()) } as *const clap_plugin_factory;
        if factory.is_null() {
            if let Some(deinit) = e.deinit {
                // SAFETY: balancing the successful init above.
                unsafe { deinit() };
            }
            return Err(msg(format!("{}: no plugin factory", path.display())));
        }
        Ok(Self {
            path,
            entry,
            factory,
            _library: library,
        })
    }

    /// Path the bundle was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Every plugin the bundle's factory offers.
    pub fn descriptors(&self) -> Vec<PluginDescriptor> {
        // SAFETY: `factory` is valid while `self` lives (see `init`).
        let f = unsafe { &*self.factory };
        let (Some(count), Some(get)) = (f.get_plugin_count, f.get_plugin_descriptor) else {
            return Vec::new();
        };
        // SAFETY: standard factory calls with our own valid factory pointer.
        let n = unsafe { count(self.factory) };
        (0..n)
            .filter_map(|i| {
                // SAFETY: index within `count`; descriptors are static per the ABI.
                let d = unsafe { get(self.factory, i) };
                if d.is_null() {
                    None
                } else {
                    Some(unsafe { descriptor_from(&*d, &self.path) })
                }
            })
            .collect()
    }

    /// Creates and initialises a plugin instance by ID. Main thread.
    pub fn instantiate(self: &Arc<Self>, plugin_id: &str) -> Result<ClapPlugin> {
        let descriptor = self
            .descriptors()
            .into_iter()
            .find(|d| d.id == plugin_id)
            .ok_or_else(|| {
                msg(format!(
                    "{}: no plugin with id '{plugin_id}'",
                    self.path.display()
                ))
            })?;
        let host_data = Arc::new(HostData::default());
        let host = Box::new(clap_host {
            clap_version: CLAP_VERSION,
            host_data: Arc::as_ptr(&host_data) as *mut c_void,
            name: HOST_NAME.as_ptr(),
            vendor: HOST_VENDOR.as_ptr(),
            url: HOST_URL.as_ptr(),
            version: HOST_VERSION.as_ptr(),
            get_extension: Some(host_get_extension),
            request_restart: Some(host_request_restart),
            request_process: Some(host_request_process),
            request_callback: Some(host_request_callback),
        });
        let c_id = CString::new(plugin_id).map_err(|_| msg("plugin id contains NUL"))?;
        // SAFETY: `factory` is valid while the bundle lives.
        let f = unsafe { &*self.factory };
        let create = f
            .create_plugin
            .ok_or_else(|| msg("factory.create_plugin is missing"))?;
        // SAFETY: the host struct lives in a `Box` owned by the returned
        // instance, so its address stays valid for the plugin's lifetime.
        let plugin = unsafe { create(self.factory, &*host, c_id.as_ptr()) };
        if plugin.is_null() {
            return Err(msg(format!(
                "{}: create_plugin('{plugin_id}') returned null",
                self.path.display()
            )));
        }
        // SAFETY: non-null plugin returned by the factory.
        let p = unsafe { &*plugin };
        let init = p.init.ok_or_else(|| msg("plugin.init is missing"))?;
        // SAFETY: init is called exactly once, right after creation.
        if !unsafe { init(plugin) } {
            if let Some(destroy) = p.destroy {
                // SAFETY: destroying a plugin whose init failed, as the ABI requires.
                unsafe { destroy(plugin) };
            }
            return Err(msg(format!(
                "{}: plugin '{plugin_id}' failed to init",
                self.path.display()
            )));
        }
        let ext = |id: &CStr| -> *const c_void {
            match p.get_extension {
                // SAFETY: get_extension after init is the documented way to query extensions.
                Some(get) => unsafe { get(plugin, id.as_ptr()) },
                None => ptr::null(),
            }
        };
        let mut instance = ClapPlugin {
            plugin,
            host,
            host_data,
            bundle: Arc::clone(self),
            descriptor,
            ext_params: ext(CLAP_EXT_PARAMS) as *const clap_plugin_params,
            ext_state: ext(CLAP_EXT_STATE) as *const clap_plugin_state,
            ext_latency: ext(CLAP_EXT_LATENCY) as *const clap_plugin_latency,
            ext_audio_ports: ext(CLAP_EXT_AUDIO_PORTS) as *const clap_plugin_audio_ports,
            ext_gui: ext(CLAP_EXT_GUI) as *const clap_plugin_gui,
            ext_timers: ext(CLAP_EXT_TIMER_SUPPORT) as *const clap_plugin_timer_support,
            params: Vec::new(),
            cookies: Vec::new(),
            ports: AudioPortLayout::default(),
            active: false,
            processing: bool::default(),
            sample_rate: SampleRate::default(),
            latency: 0,
            events: Vec::with_capacity(EVENT_CAPACITY),
            changes: Vec::with_capacity(EVENT_CAPACITY),
            in_ptrs: Vec::with_capacity(MAX_CHANNELS),
            out_ptrs: Vec::with_capacity(MAX_CHANNELS),
            steady_time: 0,
            last_status: 0,
            process_errors: 0,
            gate: Arc::new(Gate::default()),
        };
        instance.refresh_params();
        instance.refresh_ports();
        Ok(instance)
    }
}

impl Drop for ClapBundle {
    fn drop(&mut self) {
        // SAFETY: `entry` is valid until `_library` drops (after this), and
        // every plugin holds an `Arc` to the bundle, so none is alive here.
        if let Some(deinit) = unsafe { (*self.entry).deinit } {
            unsafe { deinit() };
        }
    }
}

impl core::fmt::Debug for ClapBundle {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ClapBundle")
            .field("path", &self.path)
            .finish()
    }
}

/// On macOS a `.clap` is a bundle directory; the loadable object is inside.
fn resolve_binary(path: &Path) -> Result<PathBuf> {
    if path.is_dir() {
        let stem = path
            .file_stem()
            .map(|s| s.to_os_string())
            .ok_or_else(|| msg("bundle path has no name"))?;
        let inner = path.join("Contents/MacOS").join(stem);
        if inner.is_file() {
            return Ok(inner);
        }
        return Err(msg(format!(
            "{}: bundle directory has no Contents/MacOS binary",
            path.display()
        )));
    }
    if !path.is_file() {
        return Err(msg(format!("{}: not found", path.display())));
    }
    Ok(path.to_path_buf())
}

// ---------------------------------------------------------------------------
// Host callbacks
// ---------------------------------------------------------------------------

/// What a plugin asks for through the host interface.
#[derive(Default)]
struct HostData {
    restart: AtomicBool,
    process: AtomicBool,
    callback: AtomicBool,
    /// `params.rescan` flags raised and not yet handed out.
    rescan: AtomicU32,
    /// The timers it has registered.
    timers: Mutex<editor::Timers>,
    /// Its window while one is open: where the sizes it asks for go.
    window: Mutex<Option<Arc<editor::Resizer>>>,
}

impl HostData {
    /// What the session acts on (`PluginControl::take_requests`):
    /// `request_restart` and a rescan of anything but values reload the
    /// plugin; a rescan of values reads them again.
    fn take_requests(&self) -> PluginRequests {
        let rescan = self.rescan.swap(0, Ordering::AcqRel);
        let infos = CLAP_PARAM_RESCAN_INFO | CLAP_PARAM_RESCAN_TEXT | CLAP_PARAM_RESCAN_ALL;
        PluginRequests {
            reload: self.restart.swap(false, Ordering::AcqRel) || rescan & infos != 0,
            values: rescan & CLAP_PARAM_RESCAN_VALUES != 0,
        }
    }
}

/// The host's `params` extension: rescans are recorded for
/// `PluginControl::take_requests`; `clear` and `request_flush` need nothing
/// (the host keeps no per-parameter references, and flushes at the next
/// block).
static HOST_PARAMS: clap_host_params = clap_host_params {
    rescan: Some(host_params_rescan),
    clear: Some(host_params_clear),
    request_flush: Some(host_params_request_flush),
};

unsafe extern "C" fn host_params_rescan(host: *const clap_host, flags: clap_param_rescan_flags) {
    // SAFETY: plugins only receive host pointers we created.
    if let Some(d) = unsafe { host_data(host) } {
        d.rescan.fetch_or(flags, Ordering::AcqRel);
    }
}

unsafe extern "C" fn host_params_clear(
    _host: *const clap_host,
    _param: clap_sys::id::clap_id,
    _flags: clap_param_clear_flags,
) {
}

unsafe extern "C" fn host_params_request_flush(_host: *const clap_host) {}

/// What the plugin asked the host for since the last
/// [`ClapPlugin::take_requests`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostRequests {
    /// `request_restart`: deactivate + activate again (e.g. latency changed).
    pub restart: bool,
    /// `request_process`: wake up processing.
    pub process: bool,
    /// `request_callback`: call `on_main_thread` soon.
    pub callback: bool,
}

/// # Safety
/// `host` must be a `clap_host` created by [`ClapBundle::instantiate`].
unsafe fn host_data<'a>(host: *const clap_host) -> Option<&'a HostData> {
    if host.is_null() {
        return None;
    }
    // SAFETY: guaranteed by the caller; `host_data` points at the boxed HostData.
    unsafe { ((*host).host_data as *const HostData).as_ref() }
}

unsafe extern "C" fn host_get_extension(
    _host: *const clap_host,
    id: *const c_char,
) -> *const c_void {
    if id.is_null() {
        return ptr::null();
    }
    // SAFETY: a plugin passes a NUL-terminated extension id.
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_PARAMS {
        return &HOST_PARAMS as *const clap_host_params as *const c_void;
    }
    if id == CLAP_EXT_GUI {
        return &editor::HOST_GUI as *const clap_host_gui as *const c_void;
    }
    if id == CLAP_EXT_TIMER_SUPPORT {
        return &editor::HOST_TIMERS as *const clap_host_timer_support as *const c_void;
    }
    ptr::null()
}

unsafe extern "C" fn host_request_restart(host: *const clap_host) {
    // SAFETY: plugins only receive host pointers we created.
    if let Some(d) = unsafe { host_data(host) } {
        d.restart.store(true, Ordering::Release);
    }
}

unsafe extern "C" fn host_request_process(host: *const clap_host) {
    // SAFETY: as above.
    if let Some(d) = unsafe { host_data(host) } {
        d.process.store(true, Ordering::Release);
    }
}

unsafe extern "C" fn host_request_callback(host: *const clap_host) {
    // SAFETY: as above.
    if let Some(d) = unsafe { host_data(host) } {
        d.callback.store(true, Ordering::Release);
    }
}

// ---------------------------------------------------------------------------
// Event lists and streams
// ---------------------------------------------------------------------------

/// One queued input event; every variant starts with a `clap_event_header`.
enum ClapEvent {
    Param(clap_event_param_value),
    Note(clap_event_note),
    Midi(clap_event_midi),
}

impl ClapEvent {
    fn header(&self) -> *const clap_event_header {
        match self {
            ClapEvent::Param(e) => &e.header,
            ClapEvent::Note(e) => &e.header,
            ClapEvent::Midi(e) => &e.header,
        }
    }

    fn header_mut(&mut self) -> &mut clap_event_header {
        match self {
            ClapEvent::Param(e) => &mut e.header,
            ClapEvent::Note(e) => &mut e.header,
            ClapEvent::Midi(e) => &mut e.header,
        }
    }

    /// The frame inside the block the event lands on.
    fn time(&self) -> u32 {
        match self {
            ClapEvent::Param(e) => e.header.time,
            ClapEvent::Note(e) => e.header.time,
            ClapEvent::Midi(e) => e.header.time,
        }
    }
}

/// Puts `event` in the list behind every event at or before its time, so
/// the list stays in time order (CLAP requires it) and events at the same
/// time keep the order they were queued in. Never grows the list: `false`
/// when it is full.
fn queue_event(events: &mut Vec<ClapEvent>, event: ClapEvent) -> bool {
    if events.len() >= events.capacity() {
        return false;
    }
    let at = events
        .iter()
        .rposition(|queued| queued.time() <= event.time())
        .map_or(0, |last| last + 1);
    events.insert(at, event);
    true
}

fn header(size: usize, time: u32, type_: u16) -> clap_event_header {
    clap_event_header {
        size: size as u32,
        time,
        space_id: CLAP_CORE_EVENT_SPACE_ID,
        type_,
        flags: 0,
    }
}

fn event_from_midi(ev: &MidiEvent) -> ClapEvent {
    match ev.message {
        MidiMessage::NoteOn {
            channel,
            note,
            velocity,
        } => ClapEvent::Note(clap_event_note {
            header: header(size_of::<clap_event_note>(), ev.frame, CLAP_EVENT_NOTE_ON),
            note_id: -1,
            port_index: 0,
            channel: channel.index() as i16,
            key: note as i16,
            velocity: velocity as f64 / 127.0,
        }),
        MidiMessage::NoteOff {
            channel,
            note,
            velocity,
        } => ClapEvent::Note(clap_event_note {
            header: header(size_of::<clap_event_note>(), ev.frame, CLAP_EVENT_NOTE_OFF),
            note_id: -1,
            port_index: 0,
            channel: channel.index() as i16,
            key: note as i16,
            velocity: velocity as f64 / 127.0,
        }),
        ref other => {
            let mut data = [0u8; 3];
            other.to_bytes(&mut data);
            ClapEvent::Midi(clap_event_midi {
                header: header(size_of::<clap_event_midi>(), ev.frame, CLAP_EVENT_MIDI),
                port_index: 0,
                data,
            })
        }
    }
}

unsafe extern "C" fn in_events_size(list: *const clap_input_events) -> u32 {
    // SAFETY: `ctx` is the `Vec<ClapEvent>` set by `ClapPlugin::process` for this call.
    let events = unsafe { &*((*list).ctx as *const Vec<ClapEvent>) };
    events.len() as u32
}

unsafe extern "C" fn in_events_get(
    list: *const clap_input_events,
    index: u32,
) -> *const clap_event_header {
    // SAFETY: as in `in_events_size`.
    let events = unsafe { &*((*list).ctx as *const Vec<ClapEvent>) };
    events
        .get(index as usize)
        .map_or(ptr::null(), ClapEvent::header)
}

unsafe extern "C" fn out_events_try_push(
    list: *const clap_output_events,
    event: *const clap_event_header,
) -> bool {
    if list.is_null() || event.is_null() {
        return false;
    }
    // SAFETY: `ctx` is the `Vec<PluginChange>` set by `ClapPlugin::process`
    // or `flush_params` for this call, and nothing else touches it until
    // the call returns.
    let changes = unsafe { &mut *((*list).ctx as *mut Vec<PluginChange>) };
    // SAFETY: the plugin hands us a valid event, which starts with a header.
    let hdr = unsafe { &*event };
    if hdr.space_id != CLAP_CORE_EVENT_SPACE_ID {
        return true;
    }
    let size = hdr.size as usize;
    let change = match hdr.type_ {
        CLAP_EVENT_PARAM_VALUE if size >= size_of::<clap_event_param_value>() => {
            // SAFETY: the type and the size say this is a parameter value.
            let e = unsafe { &*(event as *const clap_event_param_value) };
            PluginChange::Value {
                id: e.param_id.into(),
                value: e.value,
            }
        }
        CLAP_EVENT_PARAM_GESTURE_BEGIN | CLAP_EVENT_PARAM_GESTURE_END
            if size >= size_of::<clap_event_param_gesture>() =>
        {
            // SAFETY: the type and the size say this is a parameter gesture.
            let e = unsafe { &*(event as *const clap_event_param_gesture) };
            if hdr.type_ == CLAP_EVENT_PARAM_GESTURE_BEGIN {
                PluginChange::Touched {
                    id: e.param_id.into(),
                }
            } else {
                PluginChange::Released {
                    id: e.param_id.into(),
                }
            }
        }
        // Anything else (note ends) is accepted and dropped.
        _ => return true,
    };
    if changes.len() >= changes.capacity() {
        // Never grown on the audio thread: the plugin is told it did not fit.
        return false;
    }
    changes.push(change);
    true
}

unsafe extern "C" fn ostream_write(
    stream: *const clap_ostream,
    buffer: *const c_void,
    size: u64,
) -> i64 {
    // SAFETY: `ctx` is the `Vec<u8>` set by `save_state`; the plugin hands
    // us `size` readable bytes.
    let out = unsafe { &mut *((*stream).ctx as *mut Vec<u8>) };
    let bytes = unsafe { std::slice::from_raw_parts(buffer as *const u8, size as usize) };
    out.extend_from_slice(bytes);
    size as i64
}

struct ReadCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

unsafe extern "C" fn istream_read(
    stream: *const clap_istream,
    buffer: *mut c_void,
    size: u64,
) -> i64 {
    // SAFETY: `ctx` is the `ReadCursor` set by `load_state`; the plugin hands
    // us `size` writable bytes.
    let cursor = unsafe { &mut *((*stream).ctx as *mut ReadCursor<'_>) };
    let n = (size as usize).min(cursor.data.len() - cursor.pos);
    let dst = unsafe { std::slice::from_raw_parts_mut(buffer as *mut u8, n) };
    dst.copy_from_slice(&cursor.data[cursor.pos..cursor.pos + n]);
    cursor.pos += n;
    n as i64
}

fn transport_event(ctx: &ProcessContext<'_>) -> clap_event_transport {
    let mut flags = CLAP_TRANSPORT_HAS_TEMPO
        | CLAP_TRANSPORT_HAS_BEATS_TIMELINE
        | CLAP_TRANSPORT_HAS_SECONDS_TIMELINE;
    if ctx.time.rolling {
        flags |= CLAP_TRANSPORT_IS_PLAYING;
    }
    let seconds = ctx.time.start.samples() as f64 / ctx.sample_rate.as_f64();
    clap_event_transport {
        header: header(size_of::<clap_event_transport>(), 0, CLAP_EVENT_TRANSPORT),
        flags,
        song_pos_beats: (ctx.time.beat_start.beats() * CLAP_BEATTIME_FACTOR as f64) as i64,
        song_pos_seconds: (seconds * CLAP_SECTIME_FACTOR as f64) as i64,
        tempo: ctx.time.bpm,
        tempo_inc: 0.0,
        loop_start_beats: 0,
        loop_end_beats: 0,
        loop_start_seconds: 0,
        loop_end_seconds: 0,
        bar_start: 0,
        bar_number: 0,
        tsig_num: 4,
        tsig_denom: 4,
    }
}

// ---------------------------------------------------------------------------
// Instance
// ---------------------------------------------------------------------------

/// A CLAP plugin instance. Created by [`ClapBundle::instantiate`].
pub struct ClapPlugin {
    // Field order matters for `Drop`: the plugin is destroyed in `drop`
    // before `host`/`host_data` (which it may still reference) and before
    // `bundle` (whose library must stay mapped until then).
    plugin: *const clap_plugin,
    /// Never read by the host itself: the plugin keeps the pointer we handed
    /// to `create_plugin`, so the box must live exactly as long as the plugin.
    #[allow(dead_code)]
    host: Box<clap_host>,
    /// Shared with the instance's `ClapControl`, which reads the requests.
    host_data: Arc<HostData>,
    bundle: Arc<ClapBundle>,
    descriptor: PluginDescriptor,
    ext_params: *const clap_plugin_params,
    ext_state: *const clap_plugin_state,
    ext_latency: *const clap_plugin_latency,
    ext_audio_ports: *const clap_plugin_audio_ports,
    ext_gui: *const clap_plugin_gui,
    ext_timers: *const clap_plugin_timer_support,
    params: Vec<ParamInfo>,
    cookies: Vec<*mut c_void>,
    ports: AudioPortLayout,
    active: bool,
    processing: bool,
    sample_rate: SampleRate,
    latency: usize,
    events: Vec<ClapEvent>,
    /// What the plugin sent back through its output events, until drained.
    changes: Vec<PluginChange>,
    in_ptrs: Vec<*mut f32>,
    out_ptrs: Vec<*mut f32>,
    steady_time: i64,
    last_status: i32,
    process_errors: usize,
    /// Shared with every [`ClapControl`] and [`ClapEditor`], which go
    /// through it for each call, so `drop` cannot destroy the plugin under
    /// one.
    gate: Arc<Gate>,
}

// SAFETY: a CLAP instance is designed to be driven from one main thread plus
// one audio thread; `ClapPlugin` is moved whole (never shared) between the
// control thread that creates it and the audio thread that processes it,
// which is the ownership model `Node: Send` expresses.
unsafe impl Send for ClapPlugin {}

impl ClapPlugin {
    /// The bundle this instance came from.
    pub fn bundle(&self) -> &Arc<ClapBundle> {
        &self.bundle
    }

    /// Flags the plugin raised through the host interface, cleared on read.
    pub fn take_requests(&self) -> HostRequests {
        HostRequests {
            restart: self.host_data.restart.swap(false, Ordering::AcqRel),
            process: self.host_data.process.swap(false, Ordering::AcqRel),
            callback: self.host_data.callback.swap(false, Ordering::AcqRel),
        }
    }

    /// Runs the plugin's `on_main_thread` callback (call when
    /// [`HostRequests::callback`] was raised).
    pub fn on_main_thread(&mut self) {
        // SAFETY: `plugin` is valid until `drop`.
        if let Some(cb) = unsafe { (*self.plugin).on_main_thread } {
            unsafe { cb(self.plugin) };
        }
    }

    /// Status of the last `process` call (a `CLAP_PROCESS_*` constant).
    pub fn last_process_status(&self) -> i32 {
        self.last_status
    }

    /// Number of `process` calls that returned `CLAP_PROCESS_ERROR`.
    pub fn process_errors(&self) -> usize {
        self.process_errors
    }

    /// `true` if the plugin implements the `clap.state` extension.
    pub fn supports_state(&self) -> bool {
        !self.ext_state.is_null()
    }

    /// Re-reads parameter infos (call after a `params.rescan` request).
    pub fn refresh_params(&mut self) {
        self.params.clear();
        self.cookies.clear();
        if self.ext_params.is_null() {
            return;
        }
        // SAFETY: the extension pointer came from the plugin and lives as long as it.
        let ext = unsafe { &*self.ext_params };
        let (Some(count), Some(get_info)) = (ext.count, ext.get_info) else {
            return;
        };
        // SAFETY: standard extension calls on our valid plugin pointer.
        let n = unsafe { count(self.plugin) };
        for i in 0..n {
            // SAFETY: `info` is a fully initialised out-parameter (zeroed
            // POD) that the plugin fills in.
            let mut info: clap_param_info = unsafe { std::mem::zeroed() };
            if !unsafe { get_info(self.plugin, i, &mut info) } {
                continue;
            }
            self.params.push(ParamInfo {
                id: info.id.into(),
                name: fixed_to_string(&info.name),
                module: fixed_to_string(&info.module),
                min: info.min_value,
                max: info.max_value,
                default: info.default_value,
                automatable: info.flags & CLAP_PARAM_IS_AUTOMATABLE != 0,
                stepped: info.flags & CLAP_PARAM_IS_STEPPED != 0,
                hidden: info.flags & CLAP_PARAM_IS_HIDDEN != 0,
                readonly: info.flags & CLAP_PARAM_IS_READONLY != 0,
                bypass: info.flags & CLAP_PARAM_IS_BYPASS != 0,
            });
            self.cookies.push(info.cookie);
        }
    }

    fn refresh_ports(&mut self) {
        // Without the extension CLAP mandates nothing; assume a stereo effect.
        self.ports = AudioPortLayout {
            inputs: 2,
            outputs: 2,
        };
        if self.ext_audio_ports.is_null() {
            return;
        }
        // SAFETY: extension pointer from the plugin, valid for its lifetime.
        let ext = unsafe { &*self.ext_audio_ports };
        let (Some(count), Some(get)) = (ext.count, ext.get) else {
            return;
        };
        let channels = |is_input: bool| -> usize {
            // SAFETY: standard extension calls; `info` is a zeroed POD out-parameter.
            if unsafe { count(self.plugin, is_input) } == 0 {
                return 0;
            }
            let mut info: clap_audio_port_info = unsafe { std::mem::zeroed() };
            if unsafe { get(self.plugin, 0, is_input, &mut info) } {
                (info.channel_count as usize).min(MAX_CHANNELS)
            } else {
                0
            }
        };
        self.ports = AudioPortLayout {
            inputs: channels(true),
            outputs: channels(false),
        };
    }

    fn refresh_latency(&mut self) {
        self.latency = 0;
        if self.ext_latency.is_null() {
            return;
        }
        // SAFETY: extension pointer from the plugin; `get` is valid once activated.
        if let Some(get) = unsafe { (*self.ext_latency).get } {
            self.latency = unsafe { get(self.plugin) } as usize;
        }
    }

    /// Delivers queued parameter events through `params.flush` (used while
    /// inactive, when no `process` call will pick them up).
    fn flush_params(&mut self) {
        if self.events.is_empty() || self.ext_params.is_null() {
            self.events.clear();
            return;
        }
        // SAFETY: extension pointer from the plugin.
        if let Some(flush) = unsafe { (*self.ext_params).flush } {
            let in_list = clap_input_events {
                ctx: &mut self.events as *mut Vec<ClapEvent> as *mut c_void,
                size: Some(in_events_size),
                get: Some(in_events_get),
            };
            let out_list = clap_output_events {
                ctx: &mut self.changes as *mut Vec<PluginChange> as *mut c_void,
                try_push: Some(out_events_try_push),
            };
            // SAFETY: both lists point at stack data that outlives the call.
            unsafe { flush(self.plugin, &in_list, &out_list) };
        }
        self.events.clear();
    }

    fn stop_processing(&mut self) {
        if self.processing {
            // SAFETY: `plugin` is valid; balancing start_processing.
            if let Some(stop) = unsafe { (*self.plugin).stop_processing } {
                unsafe { stop(self.plugin) };
            }
            self.processing = false;
        }
    }
}

impl PluginInstance for ClapPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.descriptor
    }

    fn ports(&self) -> AudioPortLayout {
        self.ports
    }

    fn params(&self) -> &[ParamInfo] {
        &self.params
    }

    fn param_value(&self, id: u32) -> Result<f64> {
        // SAFETY: `plugin` and its extension pointers are valid while
        // `self` lives.
        unsafe { param_value(self.plugin, self.ext_params, id) }
    }

    fn set_param(&mut self, id: u32, value: f64) -> Result<()> {
        self.set_param_at(id, value, 0)
    }

    fn drain_changes(&mut self, sink: &mut dyn FnMut(PluginChange)) {
        for change in self.changes.drain(..) {
            sink(change);
        }
    }

    fn set_param_at(&mut self, id: u32, value: f64, frame: u32) -> Result<()> {
        let index =
            self.params
                .iter()
                .position(|p| p.id.raw() == id)
                .ok_or(SuperbError::NotFound {
                    kind: "param",
                    id: id as u64,
                })?;
        let event = ClapEvent::Param(clap_event_param_value {
            header: header(
                size_of::<clap_event_param_value>(),
                // Nothing is inside a block while inactive.
                if self.active { frame } else { 0 },
                CLAP_EVENT_PARAM_VALUE,
            ),
            param_id: id,
            cookie: self.cookies[index],
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value,
        });
        if !queue_event(&mut self.events, event) {
            return Err(SuperbError::CapacityExceeded {
                what: "plugin event queue",
                capacity: self.events.capacity(),
            });
        }
        if !self.active {
            self.flush_params();
        }
        Ok(())
    }

    fn activate(&mut self, sample_rate: SampleRate, max_frames: usize) -> Result<()> {
        if self.active {
            self.deactivate();
        }
        if max_frames == 0 || max_frames > u32::MAX as usize {
            return Err(SuperbError::InvalidArgument { what: "max_frames" });
        }
        // SAFETY: `plugin` is valid until `drop`.
        let activate =
            unsafe { (*self.plugin).activate }.ok_or_else(|| msg("plugin.activate is missing"))?;
        // SAFETY: activate on an inactive plugin, main thread.
        if !unsafe { activate(self.plugin, sample_rate.as_f64(), 1, max_frames as u32) } {
            return Err(msg(format!("{}: activate failed", self.descriptor.name)));
        }
        self.active = true;
        self.sample_rate = sample_rate;
        self.steady_time = 0;
        self.refresh_latency();
        Ok(())
    }

    fn deactivate(&mut self) {
        if !self.active {
            return;
        }
        self.stop_processing();
        // SAFETY: balancing a successful activate.
        if let Some(deactivate) = unsafe { (*self.plugin).deactivate } {
            unsafe { deactivate(self.plugin) };
        }
        self.active = false;
        self.events.clear();
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn reset(&mut self) {
        if !self.active {
            return;
        }
        // SAFETY: reset is an audio-thread call on an active plugin.
        if let Some(reset) = unsafe { (*self.plugin).reset } {
            unsafe { reset(self.plugin) };
        }
    }

    fn process(
        &mut self,
        ctx: &ProcessContext<'_>,
        input: &PlanarBuffer,
        output: &mut PlanarBuffer,
    ) -> ProcessStatus {
        if !self.active {
            return ProcessStatus::Silent;
        }
        // SAFETY: `plugin` is valid until `drop`; the calls below are the
        // documented audio-thread sequence on an active plugin.
        let p = unsafe { &*self.plugin };
        if !self.processing {
            match p.start_processing {
                Some(start) if unsafe { start(self.plugin) } => self.processing = true,
                _ => {
                    self.process_errors += 1;
                    return ProcessStatus::Silent;
                }
            }
        }
        let Some(process) = p.process else {
            return ProcessStatus::Silent;
        };

        // MIDI goes in among the parameter events by frame; at the same
        // frame a parameter event comes first.
        for ev in ctx.midi.iter() {
            if !queue_event(&mut self.events, event_from_midi(ev)) {
                break;
            }
        }
        // No event may lie past the block: one that does lands on its last
        // frame. The order is kept, the list being in time order already.
        let last_frame = (ctx.frames as u32).saturating_sub(1);
        for event in &mut self.events {
            let header = event.header_mut();
            header.time = header.time.min(last_frame);
        }

        self.in_ptrs.clear();
        for ch in 0..input.channels().min(self.ports.inputs).min(MAX_CHANNELS) {
            self.in_ptrs.push(input.channel(ch).as_ptr() as *mut f32);
        }
        self.out_ptrs.clear();
        for plane in output
            .planes_mut()
            .take(self.ports.outputs.min(MAX_CHANNELS))
        {
            self.out_ptrs.push(plane.as_mut_ptr());
        }
        let in_channels = self.in_ptrs.len();
        let constant_mask = if ctx.input_is_silent && in_channels > 0 {
            u64::MAX >> (64 - in_channels)
        } else {
            0
        };
        let in_buf = clap_audio_buffer {
            data32: self.in_ptrs.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: in_channels as u32,
            latency: 0,
            constant_mask,
        };
        let mut out_buf = clap_audio_buffer {
            data32: self.out_ptrs.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: self.out_ptrs.len() as u32,
            latency: 0,
            constant_mask: 0,
        };
        let transport = transport_event(ctx);
        let in_list = clap_input_events {
            ctx: &mut self.events as *mut Vec<ClapEvent> as *mut c_void,
            size: Some(in_events_size),
            get: Some(in_events_get),
        };
        let out_list = clap_output_events {
            ctx: &mut self.changes as *mut Vec<PluginChange> as *mut c_void,
            try_push: Some(out_events_try_push),
        };
        let proc_desc = clap_process {
            steady_time: self.steady_time,
            frames_count: ctx.frames as u32,
            transport: &transport,
            audio_inputs: &in_buf,
            audio_outputs: &mut out_buf,
            audio_inputs_count: u32::from(in_channels > 0),
            audio_outputs_count: u32::from(!self.out_ptrs.is_empty()),
            in_events: &in_list,
            out_events: &out_list,
        };
        // SAFETY: every pointer in `proc_desc` refers to stack data or to the
        // caller's buffers, all of which outlive this call; the channel
        // pointer tables were sized in `instantiate` and never grow.
        let status = unsafe { process(self.plugin, &proc_desc) };
        self.events.clear();
        self.steady_time += ctx.frames as i64;
        self.last_status = status;
        match status {
            CLAP_PROCESS_ERROR => {
                self.process_errors += 1;
                ProcessStatus::Silent
            }
            CLAP_PROCESS_SLEEP => ProcessStatus::Silent,
            _ => ProcessStatus::Normal,
        }
    }

    fn latency_frames(&self) -> usize {
        self.latency
    }

    fn save_state(&mut self) -> Result<Vec<u8>> {
        // SAFETY: `plugin` and its extension pointers are valid while
        // `self` lives.
        unsafe { save_state(self.plugin, self.ext_state, &self.descriptor.name) }
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<()> {
        // SAFETY: as in `save_state`.
        unsafe { load_state(self.plugin, self.ext_state, &self.descriptor.name, bytes) }
    }

    fn control(&self) -> Option<Box<dyn PluginControl>> {
        Some(Box::new(ClapControl {
            plugin: self.plugin,
            ext_params: self.ext_params,
            ext_state: self.ext_state,
            name: self.descriptor.name.clone(),
            ext_gui: self.ext_gui,
            ext_timers: self.ext_timers,
            host: Arc::clone(&self.host_data),
            gate: Arc::clone(&self.gate),
            bundle: Arc::clone(&self.bundle),
        }))
    }

    fn has_editor(&self) -> bool {
        // SAFETY: `plugin` and its extension pointers are valid while
        // `self` lives.
        unsafe { editor::has_editor(self.plugin, self.ext_gui) }
    }

    fn create_editor(&self) -> Result<Box<dyn HostedEditor>> {
        Ok(Box::new(ClapEditor::create(
            self.plugin,
            self.ext_gui,
            self.descriptor.name.clone(),
            Arc::clone(&self.host_data),
            Arc::clone(&self.gate),
            Arc::clone(&self.bundle),
        )?))
    }
}

/// `params.get_value` for one parameter.
///
/// # Safety
/// `plugin` is a live plugin and `ext_params` is null or the params
/// extension that plugin returned.
unsafe fn param_value(
    plugin: *const clap_plugin,
    ext_params: *const clap_plugin_params,
    id: u32,
) -> Result<f64> {
    if ext_params.is_null() {
        return Err(msg("plugin has no params extension"));
    }
    // SAFETY: extension pointer from the plugin (caller's contract).
    let get_value =
        unsafe { (*ext_params).get_value }.ok_or_else(|| msg("params.get_value is missing"))?;
    let mut value = 0.0;
    // SAFETY: `value` is a valid out-parameter; `plugin` is live.
    if unsafe { get_value(plugin, id, &mut value) } {
        Ok(value)
    } else {
        Err(SuperbError::NotFound {
            kind: "param",
            id: id as u64,
        })
    }
}

/// `state.save` into a fresh buffer.
///
/// # Safety
/// `plugin` is a live plugin and `ext_state` is null or the state
/// extension that plugin returned.
unsafe fn save_state(
    plugin: *const clap_plugin,
    ext_state: *const clap_plugin_state,
    name: &str,
) -> Result<Vec<u8>> {
    if ext_state.is_null() {
        return Err(msg("plugin has no state extension"));
    }
    // SAFETY: extension pointer from the plugin (caller's contract).
    let save = unsafe { (*ext_state).save }.ok_or_else(|| msg("state.save is missing"))?;
    let mut out = Vec::new();
    let stream = clap_ostream {
        ctx: &mut out as *mut Vec<u8> as *mut c_void,
        write: Some(ostream_write),
    };
    // SAFETY: the stream points at `out`, which outlives the call.
    if unsafe { save(plugin, &stream) } {
        Ok(out)
    } else {
        Err(msg(format!("{name}: state.save failed")))
    }
}

/// `state.load` from `bytes`.
///
/// # Safety
/// As [`save_state`].
unsafe fn load_state(
    plugin: *const clap_plugin,
    ext_state: *const clap_plugin_state,
    name: &str,
    bytes: &[u8],
) -> Result<()> {
    if ext_state.is_null() {
        return Err(msg("plugin has no state extension"));
    }
    // SAFETY: extension pointer from the plugin (caller's contract).
    let load = unsafe { (*ext_state).load }.ok_or_else(|| msg("state.load is missing"))?;
    let mut cursor = ReadCursor {
        data: bytes,
        pos: 0,
    };
    let stream = clap_istream {
        ctx: &mut cursor as *mut ReadCursor<'_> as *mut c_void,
        read: Some(istream_read),
    };
    // SAFETY: the stream points at `cursor`, which outlives the call.
    if unsafe { load(plugin, &stream) } {
        Ok(())
    } else {
        Err(msg(format!("{name}: state.load failed")))
    }
}

/// The way to a plugin from the handles that outlive it: each call holds
/// the gate, and `ClapPlugin::drop` shuts it before it destroys the plugin.
#[derive(Default)]
struct Gate {
    /// `true` once the plugin is being destroyed.
    gone: Mutex<bool>,
    /// The thread inside [`enter`](Self::enter), which may enter again: a
    /// plugin asks for a size in the middle of a call, and the application
    /// may use the session to answer.
    inside: Mutex<Option<ThreadId>>,
}

impl Gate {
    fn inside(&self) -> std::sync::MutexGuard<'_, Option<ThreadId>> {
        self.inside.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `call` with the plugin kept alive, or fails if it is gone.
    fn enter<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        let me = thread::current().id();
        if *self.inside() == Some(me) {
            // The call this one is made from keeps the plugin alive.
            return call();
        }
        let gone = self
            .gone
            .lock()
            .map_err(|_| msg("a plugin call panicked earlier"))?;
        if *gone {
            return Err(SuperbError::InvalidState {
                why: "the plugin instance has been dropped",
            });
        }
        /// Leaves the gate, by a panic too.
        struct Leave<'a>(&'a Gate);
        impl Drop for Leave<'_> {
            fn drop(&mut self) {
                *self.0.inside() = None;
            }
        }
        *self.inside() = Some(me);
        let _leave = Leave(self);
        call()
    }
}

/// The main-thread side of a [`ClapPlugin`] that is processing on the
/// audio thread. Made by [`PluginInstance::control`].
///
/// CLAP splits a plugin's functions between a main thread and an audio
/// thread and lets the two run at once: reading a parameter and saving or
/// loading state, the plugin's window, its timers and `on_main_thread` are
/// main-thread functions a host may call while `process` runs. This handle
/// makes exactly those calls.
pub struct ClapControl {
    plugin: *const clap_plugin,
    ext_params: *const clap_plugin_params,
    ext_state: *const clap_plugin_state,
    ext_gui: *const clap_plugin_gui,
    ext_timers: *const clap_plugin_timer_support,
    name: String,
    /// What the plugin asks for through the host.
    host: Arc<HostData>,
    gate: Arc<Gate>,
    /// Keeps the library mapped for as long as the handle exists.
    bundle: Arc<ClapBundle>,
}

// SAFETY: the handle only calls the plugin's main-thread functions
// (`params.get_value`, `state.save`, `state.load`, `gui`, `on_timer`,
// `on_main_thread`), which CLAP allows beside the audio thread's `process`.
// The pointers are dereferenced only inside `Gate::enter`, and
// `ClapPlugin::drop` shuts the gate before it destroys the plugin, so they
// are never used after.
unsafe impl Send for ClapControl {}

impl ClapControl {
    /// Runs `call` with the plugin kept alive, or fails if it is gone.
    fn with_plugin<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        self.gate.enter(call)
    }
}

impl PluginControl for ClapControl {
    fn param_value(&self, id: u32) -> Result<f64> {
        // SAFETY: the plugin is alive for the length of the call.
        self.with_plugin(|| unsafe { param_value(self.plugin, self.ext_params, id) })
    }

    fn save_state(&self) -> Result<Vec<u8>> {
        // SAFETY: as in `param_value`.
        self.with_plugin(|| unsafe { save_state(self.plugin, self.ext_state, &self.name) })
    }

    fn load_state(&self, bytes: &[u8]) -> Result<()> {
        // SAFETY: as in `param_value`.
        self.with_plugin(|| unsafe { load_state(self.plugin, self.ext_state, &self.name, bytes) })
    }

    fn take_requests(&self) -> PluginRequests {
        self.host.take_requests()
    }

    fn service(&self) {
        let _ = self.with_plugin(|| {
            if self.host.callback.swap(false, Ordering::AcqRel) {
                // SAFETY: the plugin is alive for the length of the call.
                unsafe {
                    if let Some(on_main_thread) = (*self.plugin).on_main_thread {
                        on_main_thread(self.plugin);
                    }
                }
            }
            // SAFETY: null, or an extension that lives as long as the plugin.
            let on_timer = unsafe { self.ext_timers.as_ref() }.and_then(|ext| ext.on_timer);
            if let Some(on_timer) = on_timer {
                // The table is not held during a call: a plugin registers and
                // removes timers from inside one.
                let table = || self.host.timers.lock().unwrap_or_else(|e| e.into_inner());
                let due = table().due(Instant::now());
                for id in due {
                    let registered = table().has(id);
                    if registered {
                        // SAFETY: as above, with a timer the plugin registered.
                        unsafe { on_timer(self.plugin, id) };
                    }
                }
            }
            Ok(())
        });
        let window = self
            .host
            .window
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(window) = window {
            window.deliver();
        }
    }

    fn has_editor(&self) -> bool {
        // SAFETY: the plugin is alive for the length of the call.
        self.with_plugin(|| Ok(unsafe { editor::has_editor(self.plugin, self.ext_gui) }))
            .unwrap_or(false)
    }

    fn create_editor(&self) -> Result<Box<dyn HostedEditor>> {
        Ok(Box::new(ClapEditor::create(
            self.plugin,
            self.ext_gui,
            self.name.clone(),
            Arc::clone(&self.host),
            Arc::clone(&self.gate),
            Arc::clone(&self.bundle),
        )?))
    }
}

impl core::fmt::Debug for ClapControl {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ClapControl")
            .field("name", &self.name)
            .finish()
    }
}

impl Drop for ClapPlugin {
    fn drop(&mut self) {
        // Wait out any call a `ClapControl` or `ClapEditor` is in, and stop
        // later ones.
        let gate = Arc::clone(&self.gate);
        let mut gone = gate.gone.lock().unwrap_or_else(|e| e.into_inner());
        *gone = true;
        let window = self
            .host_data
            .window
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if window.is_some() {
            // SAFETY: a window is open, so the extension is there; a plugin's
            // window goes before the plugin does.
            if let Some(destroy) = unsafe { (*self.ext_gui).destroy } {
                unsafe { destroy(self.plugin) };
            }
        }
        self.deactivate();
        // SAFETY: destroy is the last call on a plugin; `plugin` is valid until here.
        if let Some(destroy) = unsafe { (*self.plugin).destroy } {
            unsafe { destroy(self.plugin) };
        }
    }
}

impl core::fmt::Debug for ClapPlugin {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ClapPlugin")
            .field("id", &self.descriptor.id)
            .field("ports", &self.ports)
            .field("params", &self.params.len())
            .field("active", &self.active)
            .field("latency", &self.latency)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::test_plugin::{self, TEST_PLUGIN_ID};
    use super::*;
    use crate::primitives::graph::nodes::ConstantNode;
    use crate::primitives::graph::{AudioGraph, BlockTime, Node};
    use crate::primitives::midi::{MidiChannel, MidiEventBuffer};
    use crate::primitives::plugins::PluginNode;

    const R: SampleRate = SampleRate::HZ_48K;

    use super::test_plugin::serial;

    fn bundle() -> Arc<ClapBundle> {
        ClapBundle::from_entry(&test_plugin::TEST_ENTRY, "/virtual/test.clap").unwrap()
    }

    fn ctx<'a>(midi: &'a MidiEventBuffer, frames: usize, silent: bool) -> ProcessContext<'a> {
        ProcessContext {
            sample_rate: R,
            frames,
            time: BlockTime {
                rolling: true,
                ..BlockTime::free_running()
            },
            midi,
            input_is_silent: silent,
            input: None,
        }
    }

    fn ramp(frames: usize) -> PlanarBuffer {
        let mut b = PlanarBuffer::new(2, frames);
        for ch in 0..2 {
            for (f, s) in b.channel_mut(ch).iter_mut().enumerate() {
                *s = (f as f32 + 1.0) * if ch == 0 { 1.0 } else { -1.0 };
            }
        }
        b
    }

    #[test]
    fn bundle_lists_descriptors_and_rejects_unknown_ids() {
        let _guard = serial();
        let b = bundle();
        assert_eq!(b.path(), Path::new("/virtual/test.clap"));
        let descs = b.descriptors();
        assert_eq!(descs.len(), 1);
        let d = &descs[0];
        assert_eq!(d.id, TEST_PLUGIN_ID);
        assert_eq!(d.name, "Test Gain");
        assert_eq!(d.vendor, "Superb");
        assert_eq!(d.version, "1.0.0");
        assert_eq!(d.features, ["audio-effect", "utility"]);
        assert!(d.is_audio_effect() && !d.is_instrument());
        assert_eq!(d.format, PluginFormat::Clap);
        assert!(b.instantiate("nope").is_err());
        assert!(format!("{b:?}").contains("test.clap"));
        assert_eq!(test_plugin::live_instances(), 0);
    }

    #[test]
    fn instance_exposes_params_ports_and_latency() {
        let _guard = serial();
        let b = bundle();
        let mut p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        assert_eq!(test_plugin::live_instances(), 1);
        assert_eq!(
            p.ports(),
            AudioPortLayout {
                inputs: 2,
                outputs: 2
            }
        );
        assert_eq!(p.params().len(), 2);
        let gain = &p.params()[0];
        assert_eq!(
            (
                gain.id.raw(),
                gain.name.as_str(),
                gain.min,
                gain.max,
                gain.default
            ),
            (7, "Gain", 0.0, 2.0, 1.0)
        );
        assert!(gain.automatable && !gain.readonly && !gain.hidden);
        assert_eq!(p.params()[1].module, "Diagnostics");
        assert!(p.params()[1].readonly && p.params()[1].hidden);
        assert_eq!(p.param_value(7).unwrap(), 1.0);
        assert!(p.param_value(99).is_err());
        assert!(p.set_param(99, 1.0).is_err());
        assert_eq!(p.latency_frames(), 0, "unknown until activated");
        assert!(!p.is_active());
        p.activate(R, 64).unwrap();
        assert!(p.is_active());
        assert_eq!(p.latency_frames(), 16);
        assert!(p.activate(R, 0).is_err());
        assert!(
            !p.is_active(),
            "a failed re-activate leaves the plugin inactive"
        );
        assert!(p.supports_state());
        assert!(format!("{p:?}").contains(TEST_PLUGIN_ID));
        drop(p);
        assert_eq!(test_plugin::live_instances(), 0, "destroyed on drop");
    }

    #[test]
    fn params_are_flushed_while_inactive_and_applied_in_process() {
        let _guard = serial();
        let blocks_before = test_plugin::blocks_processed();
        let b = bundle();
        let mut p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        p.set_param(7, 0.25).unwrap(); // inactive: flushed immediately
        assert_eq!(p.param_value(7).unwrap(), 0.25);

        p.activate(R, 8).unwrap();
        p.set_param(7, 0.5).unwrap(); // active: queued for the next block
        assert_eq!(p.param_value(7).unwrap(), 0.25);
        let midi = MidiEventBuffer::with_capacity(0);
        let input = ramp(8);
        let mut output = PlanarBuffer::new(2, 8);
        assert_eq!(
            p.process(&ctx(&midi, 8, false), &input, &mut output),
            ProcessStatus::Normal
        );
        assert_eq!(p.param_value(7).unwrap(), 0.5);
        assert_eq!(output.channel(0), &[0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0]);
        assert_eq!(output.channel(1)[7], -4.0);
        assert_eq!(
            p.last_process_status(),
            clap_sys::process::CLAP_PROCESS_CONTINUE
        );
        assert_eq!(p.process_errors(), 0);
        assert!(test_plugin::saw_transport_playing());
        assert_eq!(test_plugin::blocks_processed() - blocks_before, 1);

        // Silent input: constant mask set, plugin reports sleep -> Silent.
        assert_eq!(
            p.process(&ctx(&midi, 8, true), &input, &mut output),
            ProcessStatus::Silent
        );
        assert_eq!(p.last_process_status(), CLAP_PROCESS_SLEEP);

        p.reset();
        p.deactivate();
        assert_eq!(
            p.process(&ctx(&midi, 8, false), &input, &mut output),
            ProcessStatus::Silent
        );
        assert_eq!(p.take_requests(), HostRequests::default());
    }

    #[test]
    fn midi_reaches_the_plugin_as_note_and_raw_events() {
        let _guard = serial();
        let raw_before = test_plugin::raw_midi_seen();
        let b = bundle();
        let mut p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        p.activate(R, 16).unwrap();
        let ch = MidiChannel::new(3).unwrap();
        let mut midi = MidiEventBuffer::with_capacity(8);
        midi.push(MidiEvent {
            frame: 2,
            message: MidiMessage::NoteOn {
                channel: ch,
                note: 60,
                velocity: 127,
            },
        })
        .unwrap();
        midi.push(MidiEvent {
            frame: 5,
            message: MidiMessage::NoteOff {
                channel: ch,
                note: 60,
                velocity: 0,
            },
        })
        .unwrap();
        midi.push(MidiEvent {
            frame: 9,
            message: MidiMessage::ControlChange {
                channel: ch,
                controller: 1,
                value: 64,
            },
        })
        .unwrap();
        let input = ramp(16);
        let mut output = PlanarBuffer::new(2, 16);
        p.process(&ctx(&midi, 16, false), &input, &mut output);
        assert_eq!(
            p.param_value(8).unwrap(),
            1.0,
            "one note-on counted (hidden diagnostic param)"
        );
        assert_eq!(test_plugin::last_note(), (3, 60, 2));
        assert_eq!(test_plugin::raw_midi_seen() - raw_before, 1);
        // Requests raised by the plugin surface through the host flags.
        test_plugin::ask_for_restart();
        let req = p.take_requests();
        assert!(req.restart && !req.process && !req.callback);
        assert_eq!(
            p.take_requests(),
            HostRequests::default(),
            "cleared on read"
        );
        p.on_main_thread();
    }

    use crate::primitives::plugins::EditorParent;

    /// The platform's own kind of parent. The test plugin only writes the
    /// number down.
    fn parent(id: u32) -> EditorParent {
        if cfg!(target_os = "macos") {
            EditorParent::NsView(id as usize)
        } else if cfg!(target_os = "windows") {
            EditorParent::Hwnd(id as usize)
        } else {
            EditorParent::X11Window(id)
        }
    }

    const CREATED: &str = if cfg!(target_os = "macos") {
        "create cocoa"
    } else if cfg!(target_os = "windows") {
        "create win32"
    } else {
        "create x11"
    };

    #[test]
    fn a_window_is_made_put_in_a_parent_resized_and_made_again() {
        let _guard = serial();
        let b = bundle();
        let p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        let control = p.control().unwrap();
        test_plugin::take_window_log();
        assert!(p.has_editor() && control.has_editor());
        let mut editor = control.create_editor().unwrap();
        assert_eq!(editor.size(), (320, 200), "known before it is attached");
        assert!(editor.can_resize());
        let second = control.create_editor().err().unwrap();
        assert!(second.to_string().contains("already open"), "{second}");
        assert_eq!(test_plugin::take_window_log(), [CREATED]);

        editor.attach(parent(77)).unwrap();
        assert_eq!(test_plugin::take_window_log(), ["parent 77", "show"]);
        editor.resize(320, 200).unwrap();
        assert!(test_plugin::take_window_log().is_empty(), "already is");
        editor.resize(50, 60).unwrap();
        assert_eq!(editor.size(), (100, 60), "as narrow as it goes");
        assert_eq!(test_plugin::take_window_log(), ["size 100x60"]);

        editor.detach();
        editor.detach();
        assert_eq!(test_plugin::take_window_log(), ["hide", "destroy"]);
        assert_eq!(editor.size(), (100, 60), "what it was");
        assert!(!editor.can_resize() && editor.resize(400, 300).is_err());
        assert!(!test_plugin::ask_for_size(10, 10), "no window to resize");

        // A parent the plugin refuses leaves nothing open.
        assert!(editor.attach(parent(13)).is_err());
        assert_eq!(
            test_plugin::take_window_log(),
            [CREATED, "parent 13", "destroy"]
        );
        // Closed, so another editor may have the window, and the first one
        // going does not take it away.
        let other = control.create_editor().unwrap();
        drop(editor);
        assert_eq!(test_plugin::take_window_log(), [CREATED]);
        drop(other);
        assert_eq!(test_plugin::take_window_log(), ["destroy"]);

        let mut editor = p.create_editor().unwrap();
        let wrong = if cfg!(target_os = "macos") {
            EditorParent::Hwnd(1)
        } else {
            EditorParent::NsView(1)
        };
        assert!(matches!(
            editor.attach(wrong),
            Err(SuperbError::Unsupported(_))
        ));
    }

    #[test]
    fn a_plugin_that_goes_first_takes_its_window_along() {
        let _guard = serial();
        let b = bundle();
        let p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        let control = p.control().unwrap();
        let mut editor = control.create_editor().unwrap();
        editor.attach(parent(5)).unwrap();
        test_plugin::take_window_log();
        drop(p);
        assert_eq!(
            test_plugin::take_window_log(),
            ["destroy", "plugin destroyed"]
        );
        assert!(!editor.can_resize());
        assert!(editor.resize(400, 300).is_err());
        assert!(editor.attach(parent(5)).is_err());
        assert!(!control.has_editor() && control.create_editor().is_err());
        control.service();
        editor.detach();
        drop(editor);
        assert!(test_plugin::take_window_log().is_empty(), "nothing to undo");
    }

    #[test]
    fn a_size_asked_for_reaches_the_application_which_may_use_the_plugin() {
        let _guard = serial();
        let b = bundle();
        let p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        let mut editor = p.create_editor().unwrap();
        assert!(!test_plugin::ask_for_size(640, 480), "nobody listens");
        let heard = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&heard);
        let control = p.control().unwrap();
        editor.set_resize_callback(Box::new(move |w, h| {
            // Asked for in the middle of a call to the plugin, too.
            assert_eq!(control.param_value(7).unwrap(), 1.0);
            log.lock().unwrap().push((w, h));
        }));
        editor.attach(parent(5)).unwrap();
        assert!(test_plugin::ask_for_size(640, 480));
        editor.resize(500, 400).unwrap();
        assert_eq!(*heard.lock().unwrap(), [(640, 480), (500, 401)]);

        // From another thread it waits for `service`.
        std::thread::spawn(|| assert!(test_plugin::ask_for_size(700, 500)))
            .join()
            .unwrap();
        assert_eq!(heard.lock().unwrap().len(), 2);
        p.control().unwrap().service();
        assert_eq!(heard.lock().unwrap()[2], (700, 500));
    }

    #[test]
    fn service_runs_timers_and_the_call_back_a_plugin_asked_for() {
        let _guard = serial();
        let b = bundle();
        let p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        let control = p.control().unwrap();
        test_plugin::take_window_log();
        control.service();
        assert!(test_plugin::take_window_log().is_empty(), "nothing asked");
        test_plugin::ask_for_main_thread();
        let timer = test_plugin::ask_for_timer(1).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        control.service();
        std::thread::sleep(std::time::Duration::from_millis(5));
        control.service();
        assert_eq!(
            test_plugin::take_window_log(),
            ["on_main_thread".to_string(), format!("timer {timer}")],
            "once each: the timer removes itself"
        );
    }

    #[test]
    fn what_the_plugin_asks_reaches_its_control_handle_as_requests() {
        use clap_sys::ext::params::{CLAP_PARAM_RESCAN_INFO, CLAP_PARAM_RESCAN_VALUES};
        let _guard = serial();
        let b = bundle();
        let p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        let control = p.control().unwrap();
        assert!(!control.take_requests().any());
        test_plugin::ask_for_rescan(CLAP_PARAM_RESCAN_VALUES);
        assert_eq!(
            control.take_requests(),
            PluginRequests {
                reload: false,
                values: true
            }
        );
        test_plugin::ask_for_rescan(CLAP_PARAM_RESCAN_INFO);
        assert!(control.take_requests().reload);
        test_plugin::ask_for_restart();
        assert!(control.take_requests().reload);
        assert!(!control.take_requests().any(), "each handed out once");
    }

    #[test]
    fn a_parameter_change_lands_on_its_frame() {
        let _guard = serial();
        let b = bundle();
        let mut p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        p.activate(R, 8).unwrap();
        // Queued out of time order; one lies past the block.
        p.set_param_at(7, 0.0, 6).unwrap();
        p.set_param_at(7, 0.5, 2).unwrap();
        p.set_param_at(7, 2.0, 99).unwrap();
        let midi = MidiEventBuffer::with_capacity(0);
        let input = ramp(8);
        let mut output = PlanarBuffer::new(2, 8);
        assert_eq!(
            p.process(&ctx(&midi, 8, false), &input, &mut output),
            ProcessStatus::Normal
        );
        // Unity for two frames, half from frame 2, silent at frame 6, and
        // the late one on the last frame.
        assert_eq!(
            output.channel(0),
            &[1.0, 2.0, 1.5, 2.0, 2.5, 3.0, 0.0, 16.0]
        );
        // Two changes on one frame keep the order they were queued in.
        p.set_param_at(7, 0.5, 4).unwrap();
        p.set_param_at(7, 1.0, 4).unwrap();
        p.process(&ctx(&midi, 8, false), &input, &mut output);
        assert_eq!(output.channel(0), &[2.0, 4.0, 6.0, 8.0, 5.0, 6.0, 7.0, 8.0]);
    }

    #[test]
    fn what_the_plugin_changes_itself_comes_back_to_the_host() {
        let _guard = serial();
        let b = bundle();
        let mut p = b.instantiate(TEST_PLUGIN_ID).unwrap();
        p.activate(R, 8).unwrap();
        let midi = MidiEventBuffer::with_capacity(0);
        let input = ramp(8);
        let mut output = PlanarBuffer::new(2, 8);
        let mut seen = Vec::new();
        p.set_param(7, 0.5).unwrap();
        p.process(&ctx(&midi, 8, false), &input, &mut output);
        p.drain_changes(&mut |change| seen.push(change));
        assert!(seen.is_empty(), "the host's own change is not echoed");

        test_plugin::turn_gain_inside(0.25);
        p.process(&ctx(&midi, 8, false), &input, &mut output);
        assert_eq!(p.param_value(7).unwrap(), 0.25);
        p.drain_changes(&mut |change| seen.push(change));
        assert_eq!(
            seen,
            [
                PluginChange::Touched { id: 7.into() },
                PluginChange::Value {
                    id: 7.into(),
                    value: 0.25
                },
                PluginChange::Released { id: 7.into() },
            ]
        );
        seen.clear();
        p.drain_changes(&mut |change| seen.push(change));
        assert!(seen.is_empty(), "handed over once");
    }

    #[test]
    fn state_round_trips_between_instances() {
        let _guard = serial();
        let b = bundle();
        let mut a = b.instantiate(TEST_PLUGIN_ID).unwrap();
        a.set_param(7, 1.75).unwrap();
        let state = a.save_state().unwrap();
        assert_eq!(state.len(), 8);
        let mut c = b.instantiate(TEST_PLUGIN_ID).unwrap();
        assert_eq!(c.param_value(7).unwrap(), 1.0);
        c.load_state(&state).unwrap();
        assert_eq!(c.param_value(7).unwrap(), 1.75);
        assert!(
            c.load_state(&state[..3]).is_err(),
            "short stream is rejected by the plugin"
        );
        assert_eq!(test_plugin::live_instances(), 2);
        drop(a);
        drop(c);
        assert_eq!(test_plugin::live_instances(), 0);
    }

    #[test]
    fn the_control_handle_reads_and_saves_beside_the_instance_and_fails_after_it() {
        let _guard = serial();
        let b = bundle();
        let mut a = b.instantiate(TEST_PLUGIN_ID).unwrap();
        let control = a.control().unwrap();
        a.set_param(7, 1.5).unwrap();
        assert_eq!(control.param_value(7).unwrap(), 1.5);
        let state = control.save_state().unwrap();
        // The instance goes to another thread, as it does into a graph; the
        // handle stays here.
        let worker = std::thread::spawn(move || {
            a.set_param(7, 0.5).unwrap();
            a
        });
        let a = worker.join().unwrap();
        assert_eq!(control.param_value(7).unwrap(), 0.5);
        control.load_state(&state).unwrap();
        assert_eq!(a.param_value(7).unwrap(), 1.5);
        drop(a);
        assert_eq!(test_plugin::live_instances(), 0);
        assert!(matches!(
            control.param_value(7),
            Err(SuperbError::InvalidState { .. })
        ));
        assert!(control.save_state().is_err());
        assert!(control.load_state(&state).is_err());
    }

    #[test]
    fn plugin_node_runs_inside_a_graph_with_compensation() {
        let _guard = serial();
        let b = bundle();
        let plugin = b.instantiate(TEST_PLUGIN_ID).unwrap();
        let mut node = PluginNode::new(Box::new(plugin));
        assert_eq!(node.name(), "Test Gain");
        let mut tx = node.take_param_sender().unwrap();
        let mut g = AudioGraph::new();
        let src = g.add_node(Box::new(ConstantNode::new(1.0, 2)));
        let fx = g.add_node(Box::new(node));
        g.connect(src, fx).unwrap();
        g.set_output(fx).unwrap();
        g.prepare(R, 32).unwrap();
        assert_eq!(
            g.latency_frames(),
            16,
            "reported through Node::latency_frames after activation"
        );
        tx.push(crate::primitives::plugins::ParamChange::new(7, 2.0))
            .unwrap();
        g.process(
            BlockTime::free_running(),
            32,
            &MidiEventBuffer::with_capacity(0),
            None,
        )
        .unwrap();
        assert_eq!(g.output().channel(1), &[2.0; 32]);
        // The bundle outlives the graph's instance: dropping our Arc first is fine.
        drop(b);
        g.process(
            BlockTime::free_running(),
            32,
            &MidiEventBuffer::with_capacity(0),
            None,
        )
        .unwrap();
        drop(g);
        assert_eq!(test_plugin::live_instances(), 0);
    }

    #[test]
    fn loading_missing_or_bogus_files_fails_cleanly() {
        assert!(ClapBundle::load("/nonexistent/thing.clap").is_err());
        let dir = std::env::temp_dir().join(format!("superb-clap-bogus-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bogus.clap");
        std::fs::write(&file, b"not a shared object").unwrap();
        assert!(ClapBundle::load(&file).is_err());
        let bundle_dir = dir.join("empty.clap");
        std::fs::create_dir_all(&bundle_dir).unwrap();
        assert!(ClapBundle::load(&bundle_dir)
            .unwrap_err()
            .to_string()
            .contains("Contents/MacOS"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
