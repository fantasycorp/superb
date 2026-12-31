//! An in-process CLAP plugin used to test the host without loading any
//! shared library: a stereo gain with one automatable parameter, a hidden
//! diagnostic parameter, 16 frames of reported latency, 8-byte state, and a
//! window that writes down what is done to it.

use std::ffi::{c_char, c_void, CStr};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::{
    clap_event_header, clap_event_note, clap_event_param_gesture, clap_event_param_value,
    clap_input_events, clap_output_events, CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_MIDI,
    CLAP_EVENT_NOTE_ON, CLAP_EVENT_PARAM_GESTURE_BEGIN, CLAP_EVENT_PARAM_GESTURE_END,
    CLAP_EVENT_PARAM_VALUE, CLAP_TRANSPORT_IS_PLAYING,
};
use clap_sys::ext::audio_ports::{
    clap_audio_port_info, clap_plugin_audio_ports, CLAP_AUDIO_PORT_IS_MAIN, CLAP_EXT_AUDIO_PORTS,
    CLAP_PORT_STEREO,
};
use clap_sys::ext::gui::{
    clap_gui_resize_hints, clap_host_gui, clap_plugin_gui, clap_window, CLAP_EXT_GUI,
};
use clap_sys::ext::latency::{clap_plugin_latency, CLAP_EXT_LATENCY};
use clap_sys::ext::params::{
    clap_param_info, clap_plugin_params, CLAP_EXT_PARAMS, CLAP_PARAM_IS_AUTOMATABLE,
    CLAP_PARAM_IS_HIDDEN, CLAP_PARAM_IS_READONLY,
};
use clap_sys::ext::state::{clap_plugin_state, CLAP_EXT_STATE};
use clap_sys::ext::timer_support::{
    clap_host_timer_support, clap_plugin_timer_support, CLAP_EXT_TIMER_SUPPORT,
};
use clap_sys::factory::plugin_factory::{clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID};
use clap_sys::host::clap_host;
use clap_sys::id::{clap_id, CLAP_INVALID_ID};
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::{
    clap_process, clap_process_status, CLAP_PROCESS_CONTINUE, CLAP_PROCESS_SLEEP,
};
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::CLAP_VERSION;

/// ID of the test plugin.
pub const TEST_PLUGIN_ID: &str = "superb.test.gain";
const PARAM_GAIN: u32 = 7;
const PARAM_NOTES: u32 = 8;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static BLOCKS: AtomicUsize = AtomicUsize::new(0);
static RAW_MIDI: AtomicUsize = AtomicUsize::new(0);
static TRANSPORT_PLAYING: AtomicBool = AtomicBool::new(false);
static LAST_NOTE: AtomicU32 = AtomicU32::new(0);
static LAST_HOST: AtomicUsize = AtomicUsize::new(0);
/// A gain the "user" set in the plugin's own view, as `f64` bits, and
/// whether one is waiting for the next block.
static TURNED_TO: AtomicU64 = AtomicU64::new(0);
static TURNED: AtomicBool = AtomicBool::new(false);
/// What the host did to the window, the timer and the main thread, in order.
static WINDOW_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The window's size: width in the high half, height in the low.
static WINDOW_SIZE: AtomicU64 = AtomicU64::new(0);

fn note(what: impl Into<String>) {
    WINDOW_LOG
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(what.into());
}

/// What was done to the window since this was last called.
pub fn take_window_log() -> Vec<String> {
    std::mem::take(
        &mut *WINDOW_LOG
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
}

/// The host of the most recently created instance, and one of its
/// extensions.
fn host_extension<T>(id: &CStr) -> Option<(*const clap_host, &'static T)> {
    let host = LAST_HOST.load(Ordering::SeqCst) as *const clap_host;
    // SAFETY: as in `ask_for_restart`; `T` is what `id` names, a static of
    // the host's.
    unsafe {
        let get = host.as_ref()?.get_extension?;
        Some((host, (get(host, id.as_ptr()) as *const T).as_ref()?))
    }
}

/// Makes the most recently created instance ask for a window size, and
/// says what the host answered.
pub fn ask_for_size(width: u32, height: u32) -> bool {
    host_extension::<clap_host_gui>(CLAP_EXT_GUI).is_some_and(|(host, gui)| {
        // SAFETY: a call the host offers from any thread.
        gui.request_resize
            .is_some_and(|ask| unsafe { ask(host, width, height) })
    })
}

/// Makes the most recently created instance register a timer.
pub fn ask_for_timer(period_ms: u32) -> Option<clap_id> {
    let (host, timers) = host_extension::<clap_host_timer_support>(CLAP_EXT_TIMER_SUPPORT)?;
    let mut id = CLAP_INVALID_ID;
    // SAFETY: `id` is a valid out-parameter.
    unsafe { timers.register_timer?(host, period_ms, &mut id) }.then_some(id)
}

/// Makes the most recently created instance ask for `on_main_thread`.
pub fn ask_for_main_thread() {
    let host = LAST_HOST.load(Ordering::SeqCst) as *const clap_host;
    // SAFETY: as in `ask_for_restart`.
    unsafe {
        if let Some(ask) = host.as_ref().and_then(|h| h.request_callback) {
            ask(host);
        }
    }
}

/// The counters here are global, so every test that creates an instance
/// holds this for as long as it runs: one at a time.
pub fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Instances currently alive (created and not yet destroyed).
pub fn live_instances() -> usize {
    LIVE.load(Ordering::SeqCst)
}
/// Total `process` calls across all instances.
pub fn blocks_processed() -> usize {
    BLOCKS.load(Ordering::SeqCst)
}
/// Raw (non-note) MIDI events seen.
pub fn raw_midi_seen() -> usize {
    RAW_MIDI.load(Ordering::SeqCst)
}
/// `true` if the last processed block's transport said "playing".
pub fn saw_transport_playing() -> bool {
    TRANSPORT_PLAYING.load(Ordering::SeqCst)
}
/// `(channel, key, frame)` of the last note-on.
pub fn last_note() -> (u8, u8, u32) {
    let v = LAST_NOTE.load(Ordering::SeqCst);
    ((v >> 24) as u8, ((v >> 16) & 0xFF) as u8, v & 0xFFFF)
}
/// Turns the gain from inside the plugin, as a user would in its own view:
/// the next block any instance processes takes the value and tells the
/// host with a gesture begin, the value and a gesture end.
pub fn turn_gain_inside(value: f64) {
    TURNED_TO.store(value.to_bits(), Ordering::SeqCst);
    TURNED.store(true, Ordering::SeqCst);
}
/// Makes the most recently created instance call the host's
/// `params.rescan` with `flags`, if the host offers the extension.
pub fn ask_for_rescan(flags: u32) {
    let host = LAST_HOST.load(Ordering::SeqCst) as *const clap_host;
    if host.is_null() {
        return;
    }
    // SAFETY: as in `ask_for_restart`; the extension is the host's static.
    unsafe {
        let Some(get) = (*host).get_extension else {
            return;
        };
        let ext = get(host, clap_sys::ext::params::CLAP_EXT_PARAMS.as_ptr())
            as *const clap_sys::ext::params::clap_host_params;
        if let Some(rescan) = ext.as_ref().and_then(|e| e.rescan) {
            rescan(host, flags);
        }
    }
}

/// Makes the most recently created instance call `host.request_restart`.
pub fn ask_for_restart() {
    let host = LAST_HOST.load(Ordering::SeqCst) as *const clap_host;
    if !host.is_null() {
        // SAFETY: the host pointer was handed to `create` by the host and
        // stays valid while the instance lives (tests keep it alive).
        if let Some(f) = unsafe { (*host).request_restart } {
            unsafe { f(host) };
        }
    }
}

struct SyncPtrs<const N: usize>([*const c_char; N]);
// SAFETY: the pointers refer to string literals, which are immutable.
unsafe impl<const N: usize> Sync for SyncPtrs<N> {}

static FEATURES: SyncPtrs<3> =
    SyncPtrs([c"audio-effect".as_ptr(), c"utility".as_ptr(), ptr::null()]);

static DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: c"superb.test.gain".as_ptr(),
    name: c"Test Gain".as_ptr(),
    vendor: c"Superb".as_ptr(),
    url: c"https://example.invalid".as_ptr(),
    manual_url: c"".as_ptr(),
    support_url: c"".as_ptr(),
    version: c"1.0.0".as_ptr(),
    description: c"Stereo gain used by the superb-plugins host tests".as_ptr(),
    features: FEATURES.0.as_ptr(),
};

#[repr(C)]
struct Gain {
    plugin: clap_plugin,
    gain: f64,
    notes: u32,
    active: bool,
    processing: bool,
}

/// # Safety
/// `p` must be a plugin created by [`create`].
unsafe fn state<'a>(p: *const clap_plugin) -> &'a mut Gain {
    // SAFETY: `plugin_data` was set to the `Gain` allocation in `create`.
    unsafe { &mut *((*p).plugin_data as *mut Gain) }
}

unsafe extern "C" fn count(_f: *const clap_plugin_factory) -> u32 {
    1
}

unsafe extern "C" fn descriptor(
    _f: *const clap_plugin_factory,
    index: u32,
) -> *const clap_plugin_descriptor {
    if index == 0 {
        &DESCRIPTOR
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn create(
    _f: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    // SAFETY: the host passes a NUL-terminated id.
    if unsafe { CStr::from_ptr(id) } != c"superb.test.gain" {
        return ptr::null();
    }
    LAST_HOST.store(host as usize, Ordering::SeqCst);
    let boxed = Box::new(Gain {
        plugin: clap_plugin {
            desc: &DESCRIPTOR,
            plugin_data: ptr::null_mut(),
            init: Some(p_init),
            destroy: Some(p_destroy),
            activate: Some(p_activate),
            deactivate: Some(p_deactivate),
            start_processing: Some(p_start),
            stop_processing: Some(p_stop),
            reset: Some(p_reset),
            process: Some(p_process),
            get_extension: Some(p_get_extension),
            on_main_thread: Some(p_on_main_thread),
        },
        gain: 1.0,
        notes: 0,
        active: false,
        processing: false,
    });
    let raw = Box::into_raw(boxed);
    // SAFETY: `raw` is a live allocation; `plugin` is its first field
    // (`repr(C)`), so a pointer to it is the plugin pointer.
    unsafe {
        (*raw).plugin.plugin_data = raw as *mut c_void;
        LIVE.fetch_add(1, Ordering::SeqCst);
        &(*raw).plugin
    }
}

unsafe extern "C" fn p_init(_p: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn p_destroy(p: *const clap_plugin) {
    note("plugin destroyed");
    // SAFETY: reclaiming the allocation made in `create`, exactly once.
    unsafe { drop(Box::from_raw((*p).plugin_data as *mut Gain)) };
    LIVE.fetch_sub(1, Ordering::SeqCst);
}

unsafe extern "C" fn p_activate(
    p: *const clap_plugin,
    sample_rate: f64,
    _min: u32,
    max: u32,
) -> bool {
    // SAFETY: valid plugin from `create`.
    let g = unsafe { state(p) };
    if sample_rate <= 0.0 || max == 0 {
        return false;
    }
    g.active = true;
    true
}

unsafe extern "C" fn p_deactivate(p: *const clap_plugin) {
    // SAFETY: valid plugin from `create`.
    unsafe { state(p) }.active = false;
}

unsafe extern "C" fn p_start(p: *const clap_plugin) -> bool {
    // SAFETY: valid plugin from `create`.
    let g = unsafe { state(p) };
    g.processing = g.active;
    g.processing
}

unsafe extern "C" fn p_stop(p: *const clap_plugin) {
    // SAFETY: valid plugin from `create`.
    unsafe { state(p) }.processing = false;
}

unsafe extern "C" fn p_reset(_p: *const clap_plugin) {}

unsafe extern "C" fn p_on_main_thread(_p: *const clap_plugin) {
    note("on_main_thread");
}

/// # Safety
/// `list` must be a valid input event list.
unsafe fn apply_events(g: &mut Gain, list: *const clap_input_events) {
    let mut next = 0;
    // SAFETY: guaranteed by the caller.
    unsafe { apply_events_until(g, list, &mut next, u32::MAX) };
}

/// Applies the events from index `*next` on whose time is at or before
/// `time`, and leaves `*next` at the first one that is later.
///
/// # Safety
/// `list` must be a valid input event list.
unsafe fn apply_events_until(
    g: &mut Gain,
    list: *const clap_input_events,
    next: &mut u32,
    time: u32,
) {
    if list.is_null() {
        return;
    }
    // SAFETY: guaranteed by the caller; the host's list callbacks are valid.
    let l = unsafe { &*list };
    let (Some(size), Some(get)) = (l.size, l.get) else {
        return;
    };
    let n = unsafe { size(list) };
    while *next < n {
        let h = unsafe { get(list, *next) };
        if h.is_null() {
            *next += 1;
            continue;
        }
        // SAFETY: every event starts with a header; the type tells us the full struct.
        let hdr = unsafe { &*h };
        if hdr.time > time {
            return;
        }
        *next += 1;
        match hdr.type_ {
            CLAP_EVENT_PARAM_VALUE => {
                let e = unsafe { &*(h as *const clap_event_param_value) };
                if e.param_id == PARAM_GAIN {
                    g.gain = e.value;
                }
            }
            CLAP_EVENT_NOTE_ON => {
                let e = unsafe { &*(h as *const clap_event_note) };
                g.notes += 1;
                LAST_NOTE.store(
                    ((e.channel as u32) << 24) | ((e.key as u32) << 16) | (hdr.time & 0xFFFF),
                    Ordering::SeqCst,
                );
            }
            CLAP_EVENT_MIDI => {
                RAW_MIDI.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}

/// Sends the host a gesture begin, the gain and a gesture end.
///
/// # Safety
/// `out` must be null or a valid output event list.
unsafe fn tell_host_of_gain(gain: f64, out: *const clap_output_events) {
    if out.is_null() {
        return;
    }
    // SAFETY: guaranteed by the caller.
    let Some(push) = (unsafe { (*out).try_push }) else {
        return;
    };
    let header = |size: usize, type_: u16| clap_event_header {
        size: size as u32,
        time: 0,
        space_id: CLAP_CORE_EVENT_SPACE_ID,
        type_,
        flags: 0,
    };
    let gesture = |type_: u16| clap_event_param_gesture {
        header: header(size_of::<clap_event_param_gesture>(), type_),
        param_id: PARAM_GAIN,
    };
    let begin = gesture(CLAP_EVENT_PARAM_GESTURE_BEGIN);
    let value = clap_event_param_value {
        header: header(size_of::<clap_event_param_value>(), CLAP_EVENT_PARAM_VALUE),
        param_id: PARAM_GAIN,
        cookie: ptr::null_mut(),
        note_id: -1,
        port_index: -1,
        channel: -1,
        key: -1,
        value: gain,
    };
    let end = gesture(CLAP_EVENT_PARAM_GESTURE_END);
    // SAFETY: each event is a whole struct on this stack, read during the call.
    unsafe {
        push(out, &begin.header);
        push(out, &value.header);
        push(out, &end.header);
    }
}

unsafe extern "C" fn p_process(
    p: *const clap_plugin,
    process: *const clap_process,
) -> clap_process_status {
    // SAFETY: valid plugin from `create`; `process` is the host's descriptor for this call.
    let g = unsafe { state(p) };
    let pr = unsafe { &*process };
    BLOCKS.fetch_add(1, Ordering::SeqCst);
    if !pr.transport.is_null() {
        TRANSPORT_PLAYING.store(
            unsafe { (*pr.transport).flags } & CLAP_TRANSPORT_IS_PLAYING != 0,
            Ordering::SeqCst,
        );
    }
    if TURNED.swap(false, Ordering::SeqCst) {
        g.gain = f64::from_bits(TURNED_TO.load(Ordering::SeqCst));
        // SAFETY: the host's output list is valid for the call.
        unsafe { tell_host_of_gain(g.gain, pr.out_events) };
    }
    if pr.audio_inputs_count == 0 || pr.audio_outputs_count == 0 {
        unsafe { apply_events(g, pr.in_events) };
        return CLAP_PROCESS_SLEEP;
    }
    let input: &clap_audio_buffer = unsafe { &*pr.audio_inputs };
    let output: &mut clap_audio_buffer = unsafe { &mut *pr.audio_outputs };
    let frames = pr.frames_count as usize;
    let channels = input.channel_count.min(output.channel_count) as usize;
    let all_constant =
        input.channel_count > 0 && input.constant_mask == (u64::MAX >> (64 - input.channel_count));
    // Frame by frame, so an event takes effect on the frame it is timed at.
    let mut next = 0;
    for f in 0..frames {
        unsafe { apply_events_until(g, pr.in_events, &mut next, f as u32) };
        for ch in 0..channels {
            // SAFETY: the host guarantees `channel_count` valid channel
            // pointers of `frames_count` samples each.
            unsafe {
                let src = *input.data32.add(ch);
                let dst = *output.data32.add(ch);
                *dst.add(f) = if all_constant {
                    0.0
                } else {
                    *src.add(f) * g.gain as f32
                };
            }
        }
    }
    // Whatever is left (an empty block, an event past it).
    unsafe { apply_events_until(g, pr.in_events, &mut next, u32::MAX) };
    if all_constant {
        CLAP_PROCESS_SLEEP
    } else {
        CLAP_PROCESS_CONTINUE
    }
}

// --- extensions -------------------------------------------------------------

fn write_fixed(dst: &mut [c_char], text: &str) {
    for (d, s) in dst.iter_mut().zip(text.bytes().chain(std::iter::once(0))) {
        *d = s as c_char;
    }
}

unsafe extern "C" fn params_count(_p: *const clap_plugin) -> u32 {
    2
}

unsafe extern "C" fn params_get_info(
    _p: *const clap_plugin,
    index: u32,
    info: *mut clap_param_info,
) -> bool {
    // SAFETY: the host passes a writable `clap_param_info`.
    let info = unsafe { &mut *info };
    match index {
        0 => {
            info.id = PARAM_GAIN;
            info.flags = CLAP_PARAM_IS_AUTOMATABLE;
            info.cookie = ptr::null_mut();
            write_fixed(&mut info.name, "Gain");
            write_fixed(&mut info.module, "");
            info.min_value = 0.0;
            info.max_value = 2.0;
            info.default_value = 1.0;
            true
        }
        1 => {
            info.id = PARAM_NOTES;
            info.flags = CLAP_PARAM_IS_READONLY | CLAP_PARAM_IS_HIDDEN;
            info.cookie = ptr::null_mut();
            write_fixed(&mut info.name, "Notes seen");
            write_fixed(&mut info.module, "Diagnostics");
            info.min_value = 0.0;
            info.max_value = 1e9;
            info.default_value = 0.0;
            true
        }
        _ => false,
    }
}

unsafe extern "C" fn params_get_value(p: *const clap_plugin, id: u32, out: *mut f64) -> bool {
    // SAFETY: valid plugin; `out` is a writable f64.
    let g = unsafe { state(p) };
    let v = match id {
        PARAM_GAIN => g.gain,
        PARAM_NOTES => g.notes as f64,
        _ => return false,
    };
    unsafe { *out = v };
    true
}

unsafe extern "C" fn params_value_to_text(
    _p: *const clap_plugin,
    _id: u32,
    _v: f64,
    _buf: *mut c_char,
    _cap: u32,
) -> bool {
    false
}

unsafe extern "C" fn params_text_to_value(
    _p: *const clap_plugin,
    _id: u32,
    _text: *const c_char,
    _out: *mut f64,
) -> bool {
    false
}

unsafe extern "C" fn params_flush(
    p: *const clap_plugin,
    input: *const clap_input_events,
    _out: *const clap_output_events,
) {
    // SAFETY: valid plugin; the host's list is valid for the call.
    let g = unsafe { state(p) };
    unsafe { apply_events(g, input) };
}

static PARAMS_EXT: clap_plugin_params = clap_plugin_params {
    count: Some(params_count),
    get_info: Some(params_get_info),
    get_value: Some(params_get_value),
    value_to_text: Some(params_value_to_text),
    text_to_value: Some(params_text_to_value),
    flush: Some(params_flush),
};

unsafe extern "C" fn state_save(p: *const clap_plugin, stream: *const clap_ostream) -> bool {
    // SAFETY: valid plugin; the host's stream is valid for the call.
    let g = unsafe { state(p) };
    let s = unsafe { &*stream };
    let Some(write) = s.write else { return false };
    let bytes = g.gain.to_le_bytes();
    unsafe { write(stream, bytes.as_ptr() as *const c_void, 8) == 8 }
}

unsafe extern "C" fn state_load(p: *const clap_plugin, stream: *const clap_istream) -> bool {
    // SAFETY: valid plugin; the host's stream is valid for the call.
    let g = unsafe { state(p) };
    let s = unsafe { &*stream };
    let Some(read) = s.read else { return false };
    let mut bytes = [0u8; 8];
    if unsafe { read(stream, bytes.as_mut_ptr() as *mut c_void, 8) } != 8 {
        return false;
    }
    g.gain = f64::from_le_bytes(bytes);
    true
}

static STATE_EXT: clap_plugin_state = clap_plugin_state {
    save: Some(state_save),
    load: Some(state_load),
};

unsafe extern "C" fn latency_get(_p: *const clap_plugin) -> u32 {
    16
}

static LATENCY_EXT: clap_plugin_latency = clap_plugin_latency {
    get: Some(latency_get),
};

unsafe extern "C" fn ports_count(_p: *const clap_plugin, _is_input: bool) -> u32 {
    1
}

unsafe extern "C" fn ports_get(
    _p: *const clap_plugin,
    index: u32,
    _is_input: bool,
    info: *mut clap_audio_port_info,
) -> bool {
    if index != 0 {
        return false;
    }
    // SAFETY: the host passes a writable `clap_audio_port_info`.
    let info = unsafe { &mut *info };
    info.id = 0;
    write_fixed(&mut info.name, "main");
    info.flags = CLAP_AUDIO_PORT_IS_MAIN;
    info.channel_count = 2;
    info.port_type = CLAP_PORT_STEREO.as_ptr();
    info.in_place_pair = CLAP_INVALID_ID;
    true
}

static PORTS_EXT: clap_plugin_audio_ports = clap_plugin_audio_ports {
    count: Some(ports_count),
    get: Some(ports_get),
};

unsafe extern "C" fn gui_supported(
    _p: *const clap_plugin,
    _api: *const c_char,
    floating: bool,
) -> bool {
    !floating
}

unsafe extern "C" fn gui_create(
    _p: *const clap_plugin,
    api: *const c_char,
    _floating: bool,
) -> bool {
    // SAFETY: the host passes a NUL-terminated api name.
    note(format!(
        "create {}",
        unsafe { CStr::from_ptr(api) }.to_string_lossy()
    ));
    WINDOW_SIZE.store((320 << 32) | 200, Ordering::SeqCst);
    true
}

unsafe extern "C" fn gui_destroy(_p: *const clap_plugin) {
    note("destroy");
}

unsafe extern "C" fn gui_get_size(_p: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
    let size = WINDOW_SIZE.load(Ordering::SeqCst);
    // SAFETY: the host passes two writable numbers.
    unsafe {
        *w = (size >> 32) as u32;
        *h = size as u32;
    }
    true
}

unsafe extern "C" fn gui_can_resize(_p: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn gui_hints(_p: *const clap_plugin, _h: *mut clap_gui_resize_hints) -> bool {
    false
}

/// No narrower than 100.
unsafe extern "C" fn gui_adjust(_p: *const clap_plugin, w: *mut u32, _h: *mut u32) -> bool {
    // SAFETY: the host passes two writable numbers.
    unsafe { *w = (*w).max(100) };
    true
}

/// Asks for one more pixel of height, from inside the host's call, when it
/// is made 500 wide.
unsafe extern "C" fn gui_set_size(_p: *const clap_plugin, w: u32, h: u32) -> bool {
    note(format!("size {w}x{h}"));
    WINDOW_SIZE.store((u64::from(w) << 32) | u64::from(h), Ordering::SeqCst);
    if w == 500 {
        ask_for_size(w, h + 1);
    }
    true
}

unsafe extern "C" fn gui_set_parent(_p: *const clap_plugin, window: *const clap_window) -> bool {
    // SAFETY: the host's window is valid for the call; every handle in the
    // union is pointer-sized or read as one here.
    let parent = unsafe { (*window).specific.ptr } as usize;
    note(format!("parent {parent}"));
    // A parent the plugin refuses.
    parent != 13
}

unsafe extern "C" fn gui_show(_p: *const clap_plugin) -> bool {
    note("show");
    true
}

unsafe extern "C" fn gui_hide(_p: *const clap_plugin) -> bool {
    note("hide");
    true
}

static GUI_EXT: clap_plugin_gui = clap_plugin_gui {
    is_api_supported: Some(gui_supported),
    get_preferred_api: None,
    create: Some(gui_create),
    destroy: Some(gui_destroy),
    set_scale: None,
    get_size: Some(gui_get_size),
    can_resize: Some(gui_can_resize),
    get_resize_hints: Some(gui_hints),
    adjust_size: Some(gui_adjust),
    set_size: Some(gui_set_size),
    set_parent: Some(gui_set_parent),
    set_transient: None,
    suggest_title: None,
    show: Some(gui_show),
    hide: Some(gui_hide),
};

/// Runs once: the timer is removed from inside its own call.
unsafe extern "C" fn on_timer(_p: *const clap_plugin, id: clap_id) {
    note(format!("timer {id}"));
    if let Some((host, timers)) = host_extension::<clap_host_timer_support>(CLAP_EXT_TIMER_SUPPORT)
    {
        // SAFETY: a main-thread call with an id the host gave out.
        if let Some(unregister) = timers.unregister_timer {
            assert!(unsafe { unregister(host, id) });
        }
    }
}

static TIMER_EXT: clap_plugin_timer_support = clap_plugin_timer_support {
    on_timer: Some(on_timer),
};

unsafe extern "C" fn p_get_extension(_p: *const clap_plugin, id: *const c_char) -> *const c_void {
    // SAFETY: the host passes a NUL-terminated extension id.
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_PARAMS {
        &PARAMS_EXT as *const _ as *const c_void
    } else if id == CLAP_EXT_STATE {
        &STATE_EXT as *const _ as *const c_void
    } else if id == CLAP_EXT_LATENCY {
        &LATENCY_EXT as *const _ as *const c_void
    } else if id == CLAP_EXT_AUDIO_PORTS {
        &PORTS_EXT as *const _ as *const c_void
    } else if id == CLAP_EXT_GUI {
        &GUI_EXT as *const _ as *const c_void
    } else if id == CLAP_EXT_TIMER_SUPPORT {
        &TIMER_EXT as *const _ as *const c_void
    } else {
        ptr::null()
    }
}

// --- entry ------------------------------------------------------------------

static FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(count),
    get_plugin_descriptor: Some(descriptor),
    create_plugin: Some(create),
};

unsafe extern "C" fn entry_init(_path: *const c_char) -> bool {
    true
}

unsafe extern "C" fn entry_deinit() {}

unsafe extern "C" fn entry_get_factory(id: *const c_char) -> *const c_void {
    // SAFETY: the host passes a NUL-terminated factory id.
    if unsafe { CStr::from_ptr(id) } == CLAP_PLUGIN_FACTORY_ID {
        &FACTORY as *const _ as *const c_void
    } else {
        ptr::null()
    }
}

/// The plugin's entry point, as a `.clap` would export it under `clap_entry`.
pub static TEST_ENTRY: clap_plugin_entry = clap_plugin_entry {
    clap_version: CLAP_VERSION,
    init: Some(entry_init),
    deinit: Some(entry_deinit),
    get_factory: Some(entry_get_factory),
};

#[cfg(test)]
mod tests {
    use super::{TEST_ENTRY, TEST_PLUGIN_ID};
    use crate::primitives::buffers::PlanarBuffer;
    use crate::primitives::graph::{BlockTime, ProcessContext, ProcessStatus};
    use crate::primitives::midi::MidiEventBuffer;
    use crate::primitives::plugins::clap::ClapBundle;
    use crate::primitives::plugins::{AudioPortLayout, PluginInstance};
    use crate::primitives::SampleRate;
    use std::path::Path;

    /// The in-process gain: one bundle, gain 0.5 applied on the next block,
    /// 16 frames of latency once activated.
    #[test]
    fn example() {
        let _guard = super::serial();
        let bundle = ClapBundle::from_entry(&TEST_ENTRY, "/virtual/test.clap").unwrap();
        assert_eq!(bundle.path(), Path::new("/virtual/test.clap"));
        let descriptors = bundle.descriptors();
        assert_eq!(descriptors.len(), 1);
        assert_eq!(descriptors[0].id, TEST_PLUGIN_ID);
        assert_eq!(descriptors[0].name, "Test Gain");
        let mut plugin = bundle.instantiate(TEST_PLUGIN_ID).unwrap();
        assert_eq!(
            plugin.ports(),
            AudioPortLayout {
                inputs: 2,
                outputs: 2
            }
        );
        assert_eq!(plugin.param_value(7).unwrap(), 1.0);
        plugin.set_param(7, 0.25).unwrap();
        assert_eq!(plugin.param_value(7).unwrap(), 0.25);
        plugin.activate(SampleRate::HZ_48K, 8).unwrap();
        assert_eq!(plugin.latency_frames(), 16);
        plugin.set_param(7, 0.5).unwrap();
        assert_eq!(plugin.param_value(7).unwrap(), 0.25, "queued until process");
        let midi = MidiEventBuffer::with_capacity(0);
        let mut input = PlanarBuffer::new(2, 8);
        for (frame, sample) in input.channel_mut(0).iter_mut().enumerate() {
            *sample = frame as f32 + 1.0;
        }
        for (frame, sample) in input.channel_mut(1).iter_mut().enumerate() {
            *sample = -(frame as f32 + 1.0);
        }
        let mut output = PlanarBuffer::new(2, 8);
        let ctx = ProcessContext {
            sample_rate: SampleRate::HZ_48K,
            frames: 8,
            time: BlockTime {
                rolling: true,
                ..BlockTime::free_running()
            },
            midi: &midi,
            input_is_silent: false,
            input: None,
        };
        assert_eq!(
            plugin.process(&ctx, &input, &mut output),
            ProcessStatus::Normal
        );
        assert_eq!(plugin.param_value(7).unwrap(), 0.5);
        assert_eq!(output.channel(0), &[0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0]);
        assert_eq!(output.channel(1)[7], -4.0);
    }
}
