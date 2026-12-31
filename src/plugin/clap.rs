//! CLAP export for a [`Processor`]: one stereo effect or instrument, or a
//! note effect, in a `.clap` bundle, loaded by Bitwig, Reaper, FL Studio, Studio One and
//! every other CLAP host.
//!
//! [`export_clap!`](crate::export_clap) writes the `clap_entry` symbol; the
//! plugin speaks the core CLAP API plus the `audio-ports` (a side-chain
//! input for an effect that wants one, none at all for a note effect),
//! `note-ports` (CLAP notes and MIDI: in for an instrument or a note
//! effect, out for a plugin with a
//! [`note_output`](Processor::note_output)), `params` (by [`Param::host_id`](super::Param::host_id), stepped ones as
//! lists), `state` (the same bytes the VST3 and Audio Unit wrappers save),
//! `latency`, `tail` and `gui` extensions. The host's transport reaches
//! [`Processor::transport`], and a panic in the processor or the editor
//! is caught: the plugin goes silent instead of taking the host down.
//!
//! ```ignore
//! superb::export_clap!(superb::plugin::Fx<MyDrive>);
//! superb::export_clap!(MySynth, editor = my_editor);
//! ```
//!
//! `superb bundle --clap` (or `cargo run --example bundle -- --clap`)
//! wraps the dylib in a `.clap` bundle.

// Every `unsafe extern "C" fn` here is a CLAP entry point, and its body runs
// under that call's contract: the host passes the `clap_plugin` this module
// created (whose `plugin_data` is the boxed `Instance`) and pointers valid
// for the call, and follows CLAP's thread rules (`process` on the audio
// thread, one call at a time; the rest on the main thread). So the
// operations inside are not wrapped one by one.
#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;
use std::slice;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use clap_sys::events::{
    clap_event_header, clap_event_midi, clap_event_note, clap_event_note_expression,
    clap_event_param_gesture, clap_event_param_value, clap_event_transport, clap_input_events,
    clap_output_events, CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_MIDI, CLAP_EVENT_NOTE_CHOKE,
    CLAP_EVENT_NOTE_EXPRESSION, CLAP_EVENT_NOTE_OFF, CLAP_EVENT_NOTE_ON,
    CLAP_EVENT_PARAM_GESTURE_BEGIN, CLAP_EVENT_PARAM_GESTURE_END, CLAP_EVENT_PARAM_VALUE,
    CLAP_NOTE_EXPRESSION_PRESSURE, CLAP_TRANSPORT_HAS_BEATS_TIMELINE, CLAP_TRANSPORT_HAS_TEMPO,
    CLAP_TRANSPORT_HAS_TIME_SIGNATURE, CLAP_TRANSPORT_IS_LOOP_ACTIVE, CLAP_TRANSPORT_IS_PLAYING,
    CLAP_TRANSPORT_IS_RECORDING,
};
use clap_sys::ext::audio_ports::{
    clap_audio_port_info, clap_plugin_audio_ports, CLAP_AUDIO_PORT_IS_MAIN, CLAP_EXT_AUDIO_PORTS,
    CLAP_PORT_STEREO,
};
use clap_sys::ext::gui::{
    clap_gui_resize_hints, clap_plugin_gui, clap_window, CLAP_EXT_GUI, CLAP_WINDOW_API_COCOA,
    CLAP_WINDOW_API_WIN32, CLAP_WINDOW_API_X11,
};
use clap_sys::ext::latency::{clap_plugin_latency, CLAP_EXT_LATENCY};
use clap_sys::ext::note_ports::{
    clap_note_port_info, clap_plugin_note_ports, CLAP_EXT_NOTE_PORTS, CLAP_NOTE_DIALECT_CLAP,
    CLAP_NOTE_DIALECT_MIDI,
};
use clap_sys::ext::params::{
    clap_host_params, clap_param_info, clap_plugin_params, CLAP_EXT_PARAMS,
    CLAP_PARAM_IS_AUTOMATABLE, CLAP_PARAM_IS_ENUM, CLAP_PARAM_IS_STEPPED, CLAP_PARAM_RESCAN_VALUES,
};
use clap_sys::ext::state::{clap_plugin_state, CLAP_EXT_STATE};
use clap_sys::ext::tail::{clap_plugin_tail, CLAP_EXT_TAIL};
use clap_sys::factory::plugin_factory::{clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID};
use clap_sys::fixedpoint::CLAP_BEATTIME_FACTOR;
use clap_sys::host::clap_host;
use clap_sys::id::{clap_id, CLAP_INVALID_ID};
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::plugin_features::{
    CLAP_PLUGIN_FEATURE_AUDIO_EFFECT, CLAP_PLUGIN_FEATURE_INSTRUMENT,
    CLAP_PLUGIN_FEATURE_NOTE_EFFECT, CLAP_PLUGIN_FEATURE_STEREO, CLAP_PLUGIN_FEATURE_SYNTHESIZER,
};
use clap_sys::process::{clap_process, clap_process_status, CLAP_PROCESS_CONTINUE};
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::CLAP_VERSION;

use super::editor::{EditorFactory, EditorHost, EditorView, ParentWindow};
use super::param::check;
use super::shared::{peak_of, EditNotifier, SharedParams};
use super::{sort_by_frame, Event, Kind, NoteOutput, Processor, Transport};

/// The bindings `export_clap!` names; not part of Superb's API.
#[doc(hidden)]
pub use clap_sys as sys;

/// Events one block may carry; more are dropped rather than allocated for.
const EVENT_CAPACITY: usize = 1024;
/// Edit gestures queued from the editor between two blocks.
const GESTURE_CAPACITY: usize = 256;

/// What the host learns about the plugin: its descriptor, and how to make
/// one. Built once per dylib by [`export_clap!`](crate::export_clap).
#[doc(hidden)]
#[repr(C)]
pub struct Factory {
    // First, so a `*const clap_plugin_factory` is a `*const Factory`.
    raw: clap_plugin_factory,
    descriptor: clap_plugin_descriptor,
    // The descriptor points into these heap buffers, which stay put when
    // the factory moves.
    _features: Box<[*const c_char]>,
    strings: [CString; 5],
    create: unsafe fn(&Factory, *const clap_host) -> *const clap_plugin,
    editor: Option<EditorFactory>,
}

// SAFETY: every pointer in a Factory points into its own heap buffers or
// at static strings, and none of it changes after `new`.
unsafe impl Send for Factory {}
// SAFETY: as above; the factory is only read.
unsafe impl Sync for Factory {}

impl Factory {
    /// The factory of plugin `P`, with an optional editor. Pin it in a
    /// `static` (as `export_clap!` does): the host keeps pointers into it.
    pub fn new<P: Processor + Default + 'static>(editor: Option<EditorFactory>) -> Self {
        let info = P::default().info();
        let text = |s: &str| CString::new(s.replace('\0', "")).unwrap_or_default();
        let features: Box<[*const c_char]> = match info.kind {
            Kind::Instrument => Box::new([
                CLAP_PLUGIN_FEATURE_INSTRUMENT.as_ptr(),
                CLAP_PLUGIN_FEATURE_SYNTHESIZER.as_ptr(),
                CLAP_PLUGIN_FEATURE_STEREO.as_ptr(),
                ptr::null(),
            ]),
            Kind::Effect => Box::new([
                CLAP_PLUGIN_FEATURE_AUDIO_EFFECT.as_ptr(),
                CLAP_PLUGIN_FEATURE_STEREO.as_ptr(),
                ptr::null(),
            ]),
            Kind::NoteEffect => Box::new([CLAP_PLUGIN_FEATURE_NOTE_EFFECT.as_ptr(), ptr::null()]),
        };
        let strings = [
            text(info.id),
            text(info.name),
            text(info.vendor),
            text(info.version),
            CString::default(),
        ];
        let [id, name, vendor, version, empty] = &strings;
        let descriptor = clap_plugin_descriptor {
            clap_version: CLAP_VERSION,
            id: id.as_ptr(),
            name: name.as_ptr(),
            vendor: vendor.as_ptr(),
            url: empty.as_ptr(),
            manual_url: empty.as_ptr(),
            support_url: empty.as_ptr(),
            version: version.as_ptr(),
            description: empty.as_ptr(),
            features: features.as_ptr(),
        };
        Self {
            raw: clap_plugin_factory {
                get_plugin_count: Some(factory_count),
                get_plugin_descriptor: Some(factory_descriptor),
                create_plugin: Some(factory_create),
            },
            descriptor,
            _features: features,
            strings,
            create: create::<P>,
            editor,
        }
    }

    fn descriptor(&self) -> *const clap_plugin_descriptor {
        &self.descriptor
    }

    /// `clap_entry.get_factory`: this factory for the plugin-factory id.
    ///
    /// # Safety
    ///
    /// `id` is null or a NUL-terminated string, as CLAP promises.
    pub unsafe fn get(&'static self, id: *const c_char) -> *const c_void {
        if id.is_null() {
            return ptr::null();
        }
        if CStr::from_ptr(id) == CLAP_PLUGIN_FACTORY_ID {
            (&self.raw as *const clap_plugin_factory).cast()
        } else {
            ptr::null()
        }
    }
}

/// `clap_entry.init`.
#[doc(hidden)]
pub unsafe extern "C" fn entry_init(_path: *const c_char) -> bool {
    true
}

/// `clap_entry.deinit`.
#[doc(hidden)]
pub unsafe extern "C" fn entry_deinit() {}

unsafe extern "C" fn factory_count(_f: *const clap_plugin_factory) -> u32 {
    1
}

unsafe extern "C" fn factory_descriptor(
    f: *const clap_plugin_factory,
    index: u32,
) -> *const clap_plugin_descriptor {
    let Some(f) = f.cast::<Factory>().as_ref() else {
        return ptr::null();
    };
    if index == 0 {
        f.descriptor()
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn factory_create(
    f: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    let Some(f) = f.cast::<Factory>().as_ref() else {
        return ptr::null();
    };
    if id.is_null() || host.is_null() || CStr::from_ptr(id) != f.strings[0].as_c_str() {
        return ptr::null();
    }
    (f.create)(f, host)
}

/// One gesture from the editor, on its way to the host.
#[derive(Clone, Copy)]
enum Gesture {
    Begin(clap_id),
    Value(clap_id, f64),
    End(clap_id),
}

/// A `*const clap_host` the editor's thread may hold.
#[derive(Clone, Copy)]
struct HostPtr(*const clap_host);
// SAFETY: CLAP hosts are called from the threads CLAP allows; the pointer
// lives as long as the plugin.
unsafe impl Send for HostPtr {}
// SAFETY: as above.
unsafe impl Sync for HostPtr {}

impl HostPtr {
    unsafe fn params(self) -> Option<&'static clap_host_params> {
        let host = self.0.as_ref()?;
        let ext = (host.get_extension?)(self.0, CLAP_EXT_PARAMS.as_ptr());
        ext.cast::<clap_host_params>().as_ref()
    }
}

/// Queues the editor's gestures for the next block or flush.
struct ClapNotifier {
    host: HostPtr,
    gestures: Arc<Mutex<Vec<Gesture>>>,
    ids: Box<[clap_id]>,
}

impl ClapNotifier {
    fn queue(&self, gesture: Gesture) {
        if let Ok(mut queue) = self.gestures.lock() {
            if queue.len() < GESTURE_CAPACITY {
                queue.push(gesture);
            }
        }
        // SAFETY: request_flush may be called from any thread.
        unsafe {
            if let Some(flush) = self.host.params().and_then(|p| p.request_flush) {
                flush(self.host.0);
            }
        }
    }
}

impl EditNotifier for ClapNotifier {
    fn begin_edit(&self, index: u32) {
        if let Some(&id) = self.ids.get(index as usize) {
            self.queue(Gesture::Begin(id));
        }
    }
    fn perform_edit(&self, index: u32, plain: f32, _normalized: f64) {
        if let Some(&id) = self.ids.get(index as usize) {
            self.queue(Gesture::Value(id, f64::from(plain)));
        }
    }
    fn end_edit(&self, index: u32) {
        if let Some(&id) = self.ids.get(index as usize) {
            self.queue(Gesture::End(id));
        }
    }
    fn rescan(&self, _shared: &SharedParams) {
        // A preset: called from the editor, on the main thread.
        // SAFETY: rescan is a main-thread call, and so is this.
        unsafe {
            if let Some(rescan) = self.host.params().and_then(|p| p.rescan) {
                rescan(self.host.0, CLAP_PARAM_RESCAN_VALUES);
            }
        }
    }
}

/// What the audio thread owns.
struct Audio<P> {
    processor: P,
    events: Vec<Event>,
    /// The notes it sends; no room when it sends none.
    notes: NoteOutput,
    /// The plane a plugin that sends notes runs over when the host gives it
    /// no audio output.
    scratch: Vec<f32>,
    side: [Vec<f32>; 2],
    max_frames: usize,
    active: bool,
}

/// One plugin instance; `raw.plugin_data` points back at it.
#[repr(C)]
struct Instance<P> {
    raw: clap_plugin,
    host: HostPtr,
    shared: Arc<SharedParams>,
    kind: Kind,
    sidechain: bool,
    note_output: bool,
    audio: Mutex<Audio<P>>,
    gestures: Arc<Mutex<Vec<Gesture>>>,
    editor: Option<EditorFactory>,
    view: Mutex<Option<Box<dyn EditorView>>>,
}

unsafe fn create<P: Processor + Default + 'static>(
    factory: &Factory,
    host: *const clap_host,
) -> *const clap_plugin {
    let processor = P::default();
    let info = processor.info();
    let params = processor.params();
    if check(params).is_err() {
        return ptr::null();
    }
    let sidechain = info.kind == Kind::Effect && processor.sidechain();
    let note_output = processor.note_output();
    let room = if note_output { EVENT_CAPACITY } else { 0 };
    let shared = Arc::new(
        SharedParams::new(info, params, processor.presets()).with_meters(processor.meters()),
    );
    let gestures = Arc::new(Mutex::new(Vec::with_capacity(GESTURE_CAPACITY)));
    shared.set_notifier(Some(Arc::new(ClapNotifier {
        host: HostPtr(host),
        gestures: Arc::clone(&gestures),
        ids: params.iter().map(|p| p.host_id()).collect(),
    })));
    let instance = Box::new(Instance {
        raw: clap_plugin {
            desc: factory.descriptor(),
            plugin_data: ptr::null_mut(),
            init: Some(plugin_init),
            destroy: Some(plugin_destroy::<P>),
            activate: Some(plugin_activate::<P>),
            deactivate: Some(plugin_deactivate::<P>),
            start_processing: Some(plugin_start),
            stop_processing: Some(plugin_stop),
            reset: Some(plugin_reset::<P>),
            process: Some(plugin_process::<P>),
            get_extension: Some(plugin_extension::<P>),
            on_main_thread: Some(plugin_main_thread),
        },
        host: HostPtr(host),
        shared,
        kind: info.kind,
        sidechain,
        note_output,
        audio: Mutex::new(Audio {
            processor,
            events: Vec::with_capacity(EVENT_CAPACITY),
            notes: NoteOutput::with_capacity(room),
            scratch: Vec::new(),
            side: [Vec::new(), Vec::new()],
            max_frames: 0,
            active: false,
        }),
        gestures,
        editor: factory.editor,
        view: Mutex::new(None),
    });
    let raw = Box::into_raw(instance);
    (*raw).raw.plugin_data = raw.cast();
    &(*raw).raw
}

unsafe fn instance<'a, P>(plugin: *const clap_plugin) -> Option<&'a Instance<P>> {
    plugin
        .as_ref()
        .and_then(|p| p.plugin_data.cast::<Instance<P>>().as_ref())
}

unsafe extern "C" fn plugin_init(_plugin: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn plugin_destroy<P: Processor>(plugin: *const clap_plugin) {
    let Some(inst) = instance::<P>(plugin) else {
        return;
    };
    inst.shared.set_notifier(None);
    if let Ok(mut view) = inst.view.lock() {
        if let Some(mut view) = view.take() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view.detach()));
        }
    }
    drop(Box::from_raw((inst as *const Instance<P>).cast_mut()));
}

unsafe extern "C" fn plugin_activate<P: Processor>(
    plugin: *const clap_plugin,
    rate: f64,
    _min_frames: u32,
    max_frames: u32,
) -> bool {
    let Some(inst) = instance::<P>(plugin) else {
        return false;
    };
    let Ok(mut audio) = inst.audio.lock() else {
        return false;
    };
    let audio = &mut *audio;
    let frames = max_frames.max(1) as usize;
    inst.shared.revive();
    let processor = &mut audio.processor;
    if !inst
        .shared
        .guard(false, || processor.activate(rate as f32, frames).is_ok())
    {
        return false;
    }
    if inst.sidechain {
        audio.side = [vec![0.0; frames], vec![0.0; frames]];
    }
    if inst.note_output {
        audio.scratch = vec![0.0; frames];
        // What was sounding before ends when the first block runs.
        audio.notes.reset();
    }
    audio.max_frames = frames;
    audio.active = true;
    // Hand every value over on the first block.
    inst.shared.stale.store(true, Ordering::Release);
    true
}

unsafe extern "C" fn plugin_deactivate<P: Processor>(plugin: *const clap_plugin) {
    if let Some(inst) = instance::<P>(plugin) {
        if let Ok(mut audio) = inst.audio.lock() {
            audio.active = false;
        }
    }
}

unsafe extern "C" fn plugin_start(_plugin: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn plugin_stop(_plugin: *const clap_plugin) {}

unsafe extern "C" fn plugin_reset<P: Processor>(plugin: *const clap_plugin) {
    if let Some(inst) = instance::<P>(plugin) {
        if let Ok(mut audio) = inst.audio.lock() {
            let processor = &mut audio.processor;
            inst.shared.guard((), || processor.reset());
            audio.events.clear();
            audio.notes.reset();
        }
    }
}

unsafe extern "C" fn plugin_main_thread(_plugin: *const clap_plugin) {}

/// The host's transport, from a block's transport event.
fn transport_of(t: &clap_event_transport) -> Transport {
    let has = |flag: u32| t.flags & flag != 0;
    let beats = |b: i64| b as f64 / CLAP_BEATTIME_FACTOR as f64;
    let mut now = Transport {
        playing: has(CLAP_TRANSPORT_IS_PLAYING),
        recording: has(CLAP_TRANSPORT_IS_RECORDING),
        looping: has(CLAP_TRANSPORT_IS_LOOP_ACTIVE),
        ..Transport::default()
    };
    if has(CLAP_TRANSPORT_HAS_TEMPO) && t.tempo > 0.0 {
        now.tempo = t.tempo;
    }
    if has(CLAP_TRANSPORT_HAS_BEATS_TIMELINE) {
        now.beat = beats(t.song_pos_beats);
        now.bar_start = beats(t.bar_start);
        now.loop_start = beats(t.loop_start_beats);
        now.loop_end = beats(t.loop_end_beats);
    }
    if has(CLAP_TRANSPORT_HAS_TIME_SIGNATURE) && t.tsig_num > 0 && t.tsig_denom > 0 {
        now.numerator = u32::from(t.tsig_num);
        now.denominator = u32::from(t.tsig_denom);
    }
    now
}

/// Reads the host's events into `events` (instrument events only when
/// `notes`), storing parameter values as they pass.
unsafe fn read_events(
    shared: &SharedParams,
    list: *const clap_input_events,
    notes: bool,
    events: &mut Vec<Event>,
) {
    let Some(list) = list.as_ref() else {
        return;
    };
    let (Some(size), Some(get)) = (list.size, list.get) else {
        return;
    };
    for i in 0..size(list) {
        let Some(header) = get(list, i).as_ref() else {
            continue;
        };
        if header.space_id != CLAP_CORE_EVENT_SPACE_ID {
            continue;
        }
        let frame = header.time;
        let header = header as *const clap_event_header;
        let event = match (*header).type_ {
            CLAP_EVENT_PARAM_VALUE => {
                let e = &*header.cast::<clap_event_param_value>();
                let Some(index) = shared.index_of(e.param_id) else {
                    continue;
                };
                let Some(param) = shared.param(index) else {
                    continue;
                };
                let value = param.clamp(e.value as f32);
                shared.store(index, value);
                Event::Param {
                    frame,
                    id: index,
                    value,
                }
            }
            CLAP_EVENT_NOTE_ON if notes => {
                let e = &*header.cast::<clap_event_note>();
                let Ok(pitch) = u8::try_from(e.key) else {
                    continue;
                };
                Event::NoteOn {
                    frame,
                    pitch,
                    velocity: e.velocity as f32,
                    channel: e.channel.clamp(0, 15) as u8,
                }
            }
            CLAP_EVENT_NOTE_OFF | CLAP_EVENT_NOTE_CHOKE if notes => {
                let e = &*header.cast::<clap_event_note>();
                match u8::try_from(e.key) {
                    Ok(pitch) => Event::NoteOff {
                        frame,
                        pitch,
                        channel: e.channel.clamp(0, 15) as u8,
                    },
                    // Key -1: every note.
                    Err(_) => Event::AllNotesOff { frame },
                }
            }
            CLAP_EVENT_NOTE_EXPRESSION if notes => {
                let e = &*header.cast::<clap_event_note_expression>();
                if e.expression_id != CLAP_NOTE_EXPRESSION_PRESSURE {
                    continue;
                }
                Event::Pressure {
                    frame,
                    channel: e.channel.clamp(0, 15) as u8,
                    pitch: u8::try_from(e.key).ok(),
                    value: e.value as f32,
                }
            }
            CLAP_EVENT_MIDI if notes => {
                let e = &*header.cast::<clap_event_midi>();
                let [status, d1, d2] = e.data;
                let Some(event) = Event::from_midi(frame, status, d1 & 0x7F, d2 & 0x7F) else {
                    continue;
                };
                event
            }
            _ => continue,
        };
        if events.len() < EVENT_CAPACITY {
            events.push(event);
        }
    }
}

/// Sends the editor's queued gestures to the host.
unsafe fn write_gestures(gestures: &Mutex<Vec<Gesture>>, out: *const clap_output_events) {
    let Some(out) = out.as_ref() else {
        return;
    };
    let Some(push) = out.try_push else {
        return;
    };
    let Ok(mut queue) = gestures.try_lock() else {
        return;
    };
    for gesture in queue.drain(..) {
        let header = |size: usize, type_: u16| clap_event_header {
            size: size as u32,
            time: 0,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_,
            flags: 0,
        };
        match gesture {
            Gesture::Begin(id) | Gesture::End(id) => {
                let type_ = if matches!(gesture, Gesture::Begin(_)) {
                    CLAP_EVENT_PARAM_GESTURE_BEGIN
                } else {
                    CLAP_EVENT_PARAM_GESTURE_END
                };
                let e = clap_event_param_gesture {
                    header: header(size_of::<clap_event_param_gesture>(), type_),
                    param_id: id,
                };
                push(out, &e.header);
            }
            Gesture::Value(id, value) => {
                let e = clap_event_param_value {
                    header: header(size_of::<clap_event_param_value>(), CLAP_EVENT_PARAM_VALUE),
                    param_id: id,
                    cookie: ptr::null_mut(),
                    note_id: -1,
                    port_index: -1,
                    channel: -1,
                    key: -1,
                    value,
                };
                push(out, &e.header);
            }
        }
    }
}

/// Sends the notes of the block just run, in frame order.
unsafe fn write_notes(notes: &NoteOutput, out: *const clap_output_events) {
    let Some(out) = out.as_ref() else {
        return;
    };
    let Some(push) = out.try_push else {
        return;
    };
    for event in notes.events() {
        let header = |size: usize, type_: u16| clap_event_header {
            size: size as u32,
            time: event.frame(),
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_,
            flags: 0,
        };
        let note = |type_: u16, pitch: u8, channel: u8, velocity: f32| clap_event_note {
            header: header(size_of::<clap_event_note>(), type_),
            note_id: -1,
            port_index: 0,
            channel: i16::from(channel),
            key: i16::from(pitch),
            velocity: f64::from(velocity),
        };
        match *event {
            Event::NoteOn {
                pitch,
                velocity,
                channel,
                ..
            } => {
                push(
                    out,
                    &note(CLAP_EVENT_NOTE_ON, pitch, channel, velocity).header,
                );
            }
            Event::NoteOff { pitch, channel, .. } => {
                push(out, &note(CLAP_EVENT_NOTE_OFF, pitch, channel, 0.0).header);
            }
            _ => {
                if let Some(data) = event.to_midi() {
                    let midi = clap_event_midi {
                        header: header(size_of::<clap_event_midi>(), CLAP_EVENT_MIDI),
                        port_index: 0,
                        data,
                    };
                    push(out, &midi.header);
                }
            }
        }
    }
}

unsafe extern "C" fn plugin_process<P: Processor>(
    plugin: *const clap_plugin,
    process: *const clap_process,
) -> clap_process_status {
    let (Some(inst), Some(process)) = (instance::<P>(plugin), process.as_ref()) else {
        return CLAP_PROCESS_CONTINUE;
    };
    let Ok(mut audio) = inst.audio.try_lock() else {
        return CLAP_PROCESS_CONTINUE;
    };
    let audio = &mut *audio;
    let frames = process.frames_count as usize;
    write_gestures(&inst.gestures, process.out_events);

    // The output planes: the first port's first two channels.
    let out = process
        .audio_outputs
        .as_ref()
        .filter(|_| process.audio_outputs_count > 0);
    let mut planes: [*mut f32; 2] = match out {
        Some(port) if !port.data32.is_null() && port.channel_count > 0 => {
            let l = *port.data32;
            let r = if port.channel_count > 1 {
                *port.data32.add(1)
            } else {
                ptr::null_mut()
            };
            [l, r]
        }
        _ => [ptr::null_mut(); 2],
    };

    audio.events.clear();
    if inst.shared.stale.swap(false, Ordering::Acquire) {
        for index in 0..inst.shared.params.len() as u32 {
            if let Some(value) = inst.shared.value(index) {
                audio.events.push(Event::Param {
                    frame: 0,
                    id: index,
                    value,
                });
            }
        }
    }
    read_events(
        &inst.shared,
        process.in_events,
        inst.kind != Kind::Effect,
        &mut audio.events,
    );
    sort_by_frame(&mut audio.events);
    if let Some(t) = process.transport.as_ref() {
        audio.processor.transport(transport_of(t));
    }
    if !audio.active || frames > audio.max_frames {
        return CLAP_PROCESS_CONTINUE;
    }
    if planes[0].is_null() {
        if !inst.note_output {
            return CLAP_PROCESS_CONTINUE;
        }
        // A note effect has no audio port; time still passes.
        planes = [audio.scratch.as_mut_ptr(), ptr::null_mut()];
    }

    // An effect reads its main input into the output planes first.
    let inputs = if process.audio_inputs.is_null() {
        &[][..]
    } else {
        slice::from_raw_parts(process.audio_inputs, process.audio_inputs_count as usize)
    };
    for (c, plane) in planes.iter().enumerate() {
        if plane.is_null() {
            continue;
        }
        let source = inputs
            .first()
            .filter(|_| inst.kind == Kind::Effect)
            .filter(|port| !port.data32.is_null() && port.channel_count > 0)
            .map(|port| *port.data32.add(c.min(port.channel_count as usize - 1)));
        match source {
            Some(source) if source != *plane => ptr::copy_nonoverlapping(source, *plane, frames),
            Some(_) => {}
            None => slice::from_raw_parts_mut(*plane, frames).fill(0.0),
        }
    }
    if inst.sidechain {
        let side = inputs
            .get(1)
            .filter(|port| !port.data32.is_null() && port.channel_count > 0);
        for (c, side_plane) in audio.side.iter_mut().enumerate() {
            let plane = &mut side_plane[..frames];
            match side {
                Some(port) => plane.copy_from_slice(slice::from_raw_parts(
                    *port.data32.add(c.min(port.channel_count as usize - 1)),
                    frames,
                )),
                None => plane.fill(0.0),
            }
        }
        let side: [&[f32]; 2] = [&audio.side[0][..frames], &audio.side[1][..frames]];
        audio.processor.side_input(&side);
    }

    let left = slice::from_raw_parts_mut(planes[0], frames);
    let processor = &mut audio.processor;
    let events = &audio.events;
    let notes = &mut audio.notes;
    notes.start(frames);
    let ran = if planes[1].is_null() {
        inst.shared.guard(false, || {
            processor.process_notes(&mut [&mut *left], events, notes);
            true
        })
    } else {
        let right = slice::from_raw_parts_mut(planes[1], frames);
        let ran = inst.shared.guard(false, || {
            processor.process_notes(&mut [&mut *left, &mut *right], events, notes);
            true
        });
        if !ran {
            right.fill(0.0);
        }
        inst.shared.record_peak(1, peak_of(right));
        ran
    };
    if !ran {
        left.fill(0.0);
        notes.release_all(0);
    }
    write_notes(notes, process.out_events);
    let peak = peak_of(left);
    inst.shared.record_peak(0, peak);
    if planes[1].is_null() {
        inst.shared.record_peak(1, peak);
    }
    inst.shared.publish(&audio.processor);
    CLAP_PROCESS_CONTINUE
}

unsafe extern "C" fn plugin_extension<P: Processor>(
    plugin: *const clap_plugin,
    id: *const c_char,
) -> *const c_void {
    let Some(inst) = instance::<P>(plugin) else {
        return ptr::null();
    };
    if id.is_null() {
        return ptr::null();
    }
    let id = CStr::from_ptr(id);
    if id == CLAP_EXT_AUDIO_PORTS {
        &AudioPorts::<P>::EXT as *const clap_plugin_audio_ports as *const c_void
    } else if id == CLAP_EXT_NOTE_PORTS && (inst.kind != Kind::Effect || inst.note_output) {
        &NotePorts::<P>::EXT as *const clap_plugin_note_ports as *const c_void
    } else if id == CLAP_EXT_PARAMS {
        &Params::<P>::EXT as *const clap_plugin_params as *const c_void
    } else if id == CLAP_EXT_STATE {
        &State::<P>::EXT as *const clap_plugin_state as *const c_void
    } else if id == CLAP_EXT_LATENCY {
        &Latency::<P>::EXT as *const clap_plugin_latency as *const c_void
    } else if id == CLAP_EXT_TAIL {
        &Latency::<P>::TAIL as *const clap_plugin_tail as *const c_void
    } else if id == CLAP_EXT_GUI && inst.editor.is_some() {
        &Gui::<P>::EXT as *const clap_plugin_gui as *const c_void
    } else {
        ptr::null()
    }
}

/// Copies `text` into a C buffer of `capacity` bytes, cut short to fit.
unsafe fn write_text(text: &str, out: *mut c_char, capacity: usize) {
    if out.is_null() || capacity == 0 {
        return;
    }
    let bytes = text.as_bytes();
    let n = bytes.len().min(capacity - 1);
    ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), out, n);
    *out.add(n) = 0;
}

struct AudioPorts<P>(P);
impl<P: Processor> AudioPorts<P> {
    const EXT: clap_plugin_audio_ports = clap_plugin_audio_ports {
        count: Some(Self::count),
        get: Some(Self::get),
    };

    unsafe extern "C" fn count(plugin: *const clap_plugin, is_input: bool) -> u32 {
        let Some(inst) = instance::<P>(plugin) else {
            return 0;
        };
        if is_input {
            u32::from(inst.kind == Kind::Effect) + u32::from(inst.sidechain)
        } else {
            u32::from(inst.kind != Kind::NoteEffect)
        }
    }

    unsafe extern "C" fn get(
        plugin: *const clap_plugin,
        index: u32,
        is_input: bool,
        info: *mut clap_audio_port_info,
    ) -> bool {
        let (Some(_), Some(info)) = (instance::<P>(plugin), info.as_mut()) else {
            return false;
        };
        if index >= Self::count(plugin, is_input) {
            return false;
        }
        let main = index == 0;
        info.id = index;
        write_text(
            if main { "Main" } else { "Side Chain" },
            info.name.as_mut_ptr(),
            info.name.len(),
        );
        info.flags = if main { CLAP_AUDIO_PORT_IS_MAIN } else { 0 };
        info.channel_count = 2;
        info.port_type = CLAP_PORT_STEREO.as_ptr();
        info.in_place_pair = if main { 0 } else { CLAP_INVALID_ID };
        true
    }
}

struct NotePorts<P>(P);
impl<P: Processor> NotePorts<P> {
    const EXT: clap_plugin_note_ports = clap_plugin_note_ports {
        count: Some(Self::count),
        get: Some(Self::get),
    };

    unsafe extern "C" fn count(plugin: *const clap_plugin, is_input: bool) -> u32 {
        instance::<P>(plugin).map_or(0, |inst| {
            u32::from(if is_input {
                inst.kind != Kind::Effect
            } else {
                inst.note_output
            })
        })
    }

    unsafe extern "C" fn get(
        plugin: *const clap_plugin,
        index: u32,
        is_input: bool,
        info: *mut clap_note_port_info,
    ) -> bool {
        let Some(info) = info.as_mut() else {
            return false;
        };
        if index >= Self::count(plugin, is_input) {
            return false;
        }
        info.id = u32::from(!is_input);
        info.supported_dialects = CLAP_NOTE_DIALECT_CLAP | CLAP_NOTE_DIALECT_MIDI;
        info.preferred_dialect = CLAP_NOTE_DIALECT_CLAP;
        write_text(
            if is_input { "Notes" } else { "Notes Out" },
            info.name.as_mut_ptr(),
            info.name.len(),
        );
        true
    }
}

struct Params<P>(P);
impl<P: Processor> Params<P> {
    const EXT: clap_plugin_params = clap_plugin_params {
        count: Some(Self::count),
        get_info: Some(Self::info),
        get_value: Some(Self::value),
        value_to_text: Some(Self::to_text),
        text_to_value: Some(Self::from_text),
        flush: Some(Self::flush),
    };

    unsafe extern "C" fn count(plugin: *const clap_plugin) -> u32 {
        instance::<P>(plugin).map_or(0, |i| i.shared.params.len() as u32)
    }

    unsafe extern "C" fn info(
        plugin: *const clap_plugin,
        index: u32,
        info: *mut clap_param_info,
    ) -> bool {
        let (Some(inst), Some(info)) = (instance::<P>(plugin), info.as_mut()) else {
            return false;
        };
        let Some(param) = inst.shared.param(index) else {
            return false;
        };
        info.id = param.host_id();
        info.flags = CLAP_PARAM_IS_AUTOMATABLE
            | if param.is_stepped() {
                CLAP_PARAM_IS_STEPPED
            } else {
                0
            }
            | if param.labels.len() > 1 {
                CLAP_PARAM_IS_ENUM
            } else {
                0
            };
        info.cookie = ptr::null_mut();
        write_text(param.name, info.name.as_mut_ptr(), info.name.len());
        write_text("", info.module.as_mut_ptr(), info.module.len());
        info.min_value = f64::from(param.min);
        info.max_value = f64::from(param.max);
        info.default_value = f64::from(param.default);
        true
    }

    unsafe extern "C" fn value(plugin: *const clap_plugin, id: clap_id, out: *mut f64) -> bool {
        let Some(inst) = instance::<P>(plugin) else {
            return false;
        };
        match inst.shared.index_of(id).and_then(|i| inst.shared.value(i)) {
            Some(v) if !out.is_null() => {
                *out = f64::from(v);
                true
            }
            _ => false,
        }
    }

    unsafe extern "C" fn to_text(
        plugin: *const clap_plugin,
        id: clap_id,
        value: f64,
        out: *mut c_char,
        capacity: u32,
    ) -> bool {
        let Some(inst) = instance::<P>(plugin) else {
            return false;
        };
        let Some(param) = inst.shared.index_of(id).and_then(|i| inst.shared.param(i)) else {
            return false;
        };
        write_text(&param.display(value as f32), out, capacity as usize);
        true
    }

    unsafe extern "C" fn from_text(
        plugin: *const clap_plugin,
        id: clap_id,
        text: *const c_char,
        out: *mut f64,
    ) -> bool {
        let Some(inst) = instance::<P>(plugin) else {
            return false;
        };
        let Some(param) = inst.shared.index_of(id).and_then(|i| inst.shared.param(i)) else {
            return false;
        };
        if text.is_null() || out.is_null() {
            return false;
        }
        let Ok(text) = CStr::from_ptr(text).to_str() else {
            return false;
        };
        match param.parse(text) {
            Some(v) => {
                *out = f64::from(param.clamp(v));
                true
            }
            None => false,
        }
    }

    /// Parameter changes while the plugin is not processing.
    unsafe extern "C" fn flush(
        plugin: *const clap_plugin,
        input: *const clap_input_events,
        output: *const clap_output_events,
    ) {
        let Some(inst) = instance::<P>(plugin) else {
            return;
        };
        // Values are stored as they are read; the next block hands them over.
        let mut events = Vec::new();
        read_events(&inst.shared, input, false, &mut events);
        if !events.is_empty() {
            inst.shared.stale.store(true, Ordering::Release);
            inst.shared.revision.fetch_add(1, Ordering::Relaxed);
        }
        write_gestures(&inst.gestures, output);
    }
}

struct State<P>(P);
impl<P: Processor> State<P> {
    const EXT: clap_plugin_state = clap_plugin_state {
        save: Some(Self::save),
        load: Some(Self::load),
    };

    unsafe extern "C" fn save(plugin: *const clap_plugin, stream: *const clap_ostream) -> bool {
        let (Some(inst), Some(stream)) = (instance::<P>(plugin), stream.as_ref()) else {
            return false;
        };
        let Some(write) = stream.write else {
            return false;
        };
        let bytes = inst.shared.state_bytes();
        let mut rest = &bytes[..];
        while !rest.is_empty() {
            let n = write(stream, rest.as_ptr().cast(), rest.len() as u64);
            if n <= 0 {
                return false;
            }
            rest = &rest[n as usize..];
        }
        true
    }

    unsafe extern "C" fn load(plugin: *const clap_plugin, stream: *const clap_istream) -> bool {
        let (Some(inst), Some(stream)) = (instance::<P>(plugin), stream.as_ref()) else {
            return false;
        };
        let Some(read) = stream.read else {
            return false;
        };
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = read(stream, chunk.as_mut_ptr().cast(), chunk.len() as u64);
            if n < 0 {
                return false;
            }
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..n as usize]);
        }
        inst.shared.load_state_bytes(&bytes)
    }
}

struct Latency<P>(P);
impl<P: Processor> Latency<P> {
    const EXT: clap_plugin_latency = clap_plugin_latency {
        get: Some(Self::latency),
    };
    const TAIL: clap_plugin_tail = clap_plugin_tail {
        get: Some(Self::tail),
    };

    unsafe extern "C" fn latency(plugin: *const clap_plugin) -> u32 {
        let Some(inst) = instance::<P>(plugin) else {
            return 0;
        };
        let Ok(audio) = inst.audio.lock() else {
            return 0;
        };
        inst.shared.guard(0, || audio.processor.latency())
    }

    unsafe extern "C" fn tail(plugin: *const clap_plugin) -> u32 {
        let Some(inst) = instance::<P>(plugin) else {
            return 0;
        };
        let Ok(audio) = inst.audio.try_lock() else {
            return 0;
        };
        // u32::MAX is CLAP's "infinite" too.
        inst.shared.guard(0, || audio.processor.tail())
    }
}

/// The window system this build embeds its editor in.
fn platform_api() -> &'static CStr {
    if cfg!(target_os = "macos") {
        CLAP_WINDOW_API_COCOA
    } else if cfg!(windows) {
        CLAP_WINDOW_API_WIN32
    } else {
        CLAP_WINDOW_API_X11
    }
}

/// Runs an editor call, catching a panic so it never unwinds into the host.
fn calm<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(fallback)
}

struct Gui<P>(P);
impl<P: Processor> Gui<P> {
    const EXT: clap_plugin_gui = clap_plugin_gui {
        is_api_supported: Some(Self::supported),
        get_preferred_api: Some(Self::preferred),
        create: Some(Self::create),
        destroy: Some(Self::destroy),
        set_scale: Some(Self::scale),
        get_size: Some(Self::size),
        can_resize: Some(Self::can_resize),
        get_resize_hints: Some(Self::hints),
        adjust_size: Some(Self::adjust),
        set_size: Some(Self::set_size),
        set_parent: Some(Self::parent),
        set_transient: Some(Self::transient),
        suggest_title: Some(Self::title),
        show: Some(Self::show),
        hide: Some(Self::show),
    };

    unsafe fn with_view<T>(
        plugin: *const clap_plugin,
        fallback: T,
        f: impl FnOnce(&mut dyn EditorView) -> T,
    ) -> T {
        let Some(inst) = instance::<P>(plugin) else {
            return fallback;
        };
        let Ok(mut view) = inst.view.lock() else {
            return fallback;
        };
        match view.as_mut() {
            Some(view) => {
                let view = &mut **view;
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(view)))
                    .unwrap_or(fallback)
            }
            None => fallback,
        }
    }

    unsafe extern "C" fn supported(
        _plugin: *const clap_plugin,
        api: *const c_char,
        floating: bool,
    ) -> bool {
        !floating && !api.is_null() && CStr::from_ptr(api) == platform_api()
    }

    unsafe extern "C" fn preferred(
        _plugin: *const clap_plugin,
        api: *mut *const c_char,
        floating: *mut bool,
    ) -> bool {
        if api.is_null() || floating.is_null() {
            return false;
        }
        *api = platform_api().as_ptr();
        *floating = false;
        true
    }

    unsafe extern "C" fn create(
        plugin: *const clap_plugin,
        api: *const c_char,
        floating: bool,
    ) -> bool {
        let Some(inst) = instance::<P>(plugin) else {
            return false;
        };
        if !Self::supported(plugin, api, floating) {
            return false;
        }
        let Some(make) = inst.editor else {
            return false;
        };
        let host = EditorHost::new(Arc::clone(&inst.shared));
        let Some(view) = calm(None, || Some(make(host))) else {
            return false;
        };
        match inst.view.lock() {
            Ok(mut slot) => {
                *slot = Some(view);
                true
            }
            Err(_) => false,
        }
    }

    unsafe extern "C" fn destroy(plugin: *const clap_plugin) {
        let Some(inst) = instance::<P>(plugin) else {
            return;
        };
        let view = inst.view.lock().ok().and_then(|mut v| v.take());
        if let Some(mut view) = view {
            calm((), || view.detach());
        }
    }

    unsafe extern "C" fn scale(_plugin: *const clap_plugin, _scale: f64) -> bool {
        // The editor follows the window's own backing scale.
        false
    }

    unsafe extern "C" fn size(plugin: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
        if w.is_null() || h.is_null() {
            return false;
        }
        match Self::with_view(plugin, None, |v| Some(v.size())) {
            Some((width, height)) => {
                *w = width;
                *h = height;
                true
            }
            None => false,
        }
    }

    unsafe extern "C" fn can_resize(plugin: *const clap_plugin) -> bool {
        Self::with_view(plugin, false, |v| v.resizable())
    }

    unsafe extern "C" fn hints(
        plugin: *const clap_plugin,
        hints: *mut clap_gui_resize_hints,
    ) -> bool {
        let Some(hints) = hints.as_mut() else {
            return false;
        };
        let resizable = Self::can_resize(plugin);
        hints.can_resize_horizontally = resizable;
        hints.can_resize_vertically = resizable;
        hints.preserve_aspect_ratio = false;
        hints.aspect_ratio_width = 0;
        hints.aspect_ratio_height = 0;
        true
    }

    unsafe extern "C" fn adjust(plugin: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
        if w.is_null() || h.is_null() {
            return false;
        }
        match Self::with_view(plugin, None, |v| Some(v.size_bounds())) {
            Some(((min_w, min_h), (max_w, max_h))) => {
                *w = (*w).clamp(min_w, max_w.max(min_w));
                *h = (*h).clamp(min_h, max_h.max(min_h));
                true
            }
            None => false,
        }
    }

    unsafe extern "C" fn set_size(plugin: *const clap_plugin, w: u32, h: u32) -> bool {
        Self::with_view(plugin, false, |v| {
            v.resize(w, h);
            true
        })
    }

    // X11 windows are `c_ulong`, 64 bits on most platforms and not all.
    #[allow(clippy::unnecessary_cast)]
    unsafe extern "C" fn parent(plugin: *const clap_plugin, window: *const clap_window) -> bool {
        let Some(window) = window.as_ref() else {
            return false;
        };
        if window.api.is_null() || CStr::from_ptr(window.api) != platform_api() {
            return false;
        }
        let parent = if cfg!(target_os = "macos") {
            ParentWindow::NsView(window.specific.cocoa)
        } else if cfg!(windows) {
            ParentWindow::Hwnd(window.specific.win32)
        } else {
            ParentWindow::X11(window.specific.x11 as u64)
        };
        Self::with_view(plugin, false, |v| match v.attach(parent) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("superb clap editor attach failed: {e}");
                false
            }
        })
    }

    unsafe extern "C" fn transient(
        _plugin: *const clap_plugin,
        _window: *const clap_window,
    ) -> bool {
        false
    }

    unsafe extern "C" fn title(_plugin: *const clap_plugin, _title: *const c_char) {}

    unsafe extern "C" fn show(_plugin: *const clap_plugin) -> bool {
        true
    }
}

/// Exports a [`Processor`] as a CLAP plugin: writes the `clap_entry`
/// symbol the host looks up. Build the crate as a `cdylib` with the
/// `clap-export` feature, then bundle it (`superb bundle --clap`).
///
/// ```ignore
/// superb::export_clap!(superb::plugin::Subtractive);
/// superb::export_clap!(MyEffect, editor = my_editor);
/// ```
#[macro_export]
macro_rules! export_clap {
    ($plugin:ty, editor = $editor:expr) => {
        $crate::export_clap!(@entry $plugin, ::core::option::Option::Some($editor));
    };
    ($plugin:ty) => {
        $crate::export_clap!(@entry $plugin, ::core::option::Option::None);
    };
    (@entry $plugin:ty, $editor:expr) => {
        unsafe extern "C" fn __superb_clap_get_factory(
            id: *const ::core::ffi::c_char,
        ) -> *const ::core::ffi::c_void {
            static FACTORY: ::std::sync::OnceLock<$crate::plugin::clap::Factory> =
                ::std::sync::OnceLock::new();
            let factory =
                FACTORY.get_or_init(|| $crate::plugin::clap::Factory::new::<$plugin>($editor));
            // SAFETY: the host passes a NUL-terminated id, or null.
            unsafe { factory.get(id) }
        }

        /// The CLAP entry point the host looks up.
        #[unsafe(no_mangle)]
        #[allow(non_upper_case_globals)]
        pub static clap_entry: $crate::plugin::clap::sys::entry::clap_plugin_entry =
            $crate::plugin::clap::sys::entry::clap_plugin_entry {
                clap_version: $crate::plugin::clap::sys::version::CLAP_VERSION,
                init: ::core::option::Option::Some($crate::plugin::clap::entry_init),
                deinit: ::core::option::Option::Some($crate::plugin::clap::entry_deinit),
                get_factory: ::core::option::Option::Some(__superb_clap_get_factory),
            };
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{Effect, Fx, Subtractive};
    use std::sync::OnceLock;

    fn factory<P: Processor + Default + 'static>(
        slot: &'static OnceLock<Factory>,
    ) -> &'static Factory {
        slot.get_or_init(|| Factory::new::<P>(None))
    }

    unsafe extern "C" fn host_extension(_h: *const clap_host, _id: *const c_char) -> *const c_void {
        ptr::null()
    }
    unsafe extern "C" fn host_nothing(_h: *const clap_host) {}

    fn host() -> clap_host {
        clap_host {
            clap_version: CLAP_VERSION,
            host_data: ptr::null_mut(),
            name: c"test".as_ptr(),
            vendor: c"test".as_ptr(),
            url: c"".as_ptr(),
            version: c"1".as_ptr(),
            get_extension: Some(host_extension),
            request_restart: Some(host_nothing),
            request_process: Some(host_nothing),
            request_callback: Some(host_nothing),
        }
    }

    /// A list of events the host hands in.
    struct Events(Vec<*const clap_event_header>);
    unsafe extern "C" fn events_size(list: *const clap_input_events) -> u32 {
        (*(*list).ctx.cast::<Events>()).0.len() as u32
    }
    unsafe extern "C" fn events_get(
        list: *const clap_input_events,
        i: u32,
    ) -> *const clap_event_header {
        (&(*(*list).ctx.cast::<Events>()).0)[i as usize]
    }

    fn header(size: usize, type_: u16, time: u32) -> clap_event_header {
        clap_event_header {
            size: size as u32,
            time,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_,
            flags: 0,
        }
    }

    unsafe fn run(
        plugin: *const clap_plugin,
        left: &mut [f32],
        right: &mut [f32],
        events: &mut Events,
    ) {
        let mut planes = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut out = clap_sys::audio_buffer::clap_audio_buffer {
            data32: planes.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let input = clap_input_events {
            ctx: (events as *mut Events).cast(),
            size: Some(events_size),
            get: Some(events_get),
        };
        let process = clap_process {
            steady_time: 0,
            frames_count: left.len() as u32,
            transport: ptr::null(),
            audio_inputs: ptr::null(),
            audio_outputs: &mut out,
            audio_inputs_count: 0,
            audio_outputs_count: 1,
            in_events: &input,
            out_events: ptr::null(),
        };
        ((*plugin).process.unwrap())(plugin, &process);
    }

    #[test]
    fn an_instrument_plays_notes_and_keeps_its_parameters() {
        static SLOT: OnceLock<Factory> = OnceLock::new();
        let factory = factory::<Subtractive>(&SLOT);
        let host = host();
        unsafe {
            let raw = factory
                .get(CLAP_PLUGIN_FACTORY_ID.as_ptr())
                .cast::<clap_plugin_factory>();
            assert!(!raw.is_null());
            assert_eq!(((*raw).get_plugin_count.unwrap())(raw), 1);
            let desc = ((*raw).get_plugin_descriptor.unwrap())(raw, 0);
            assert_eq!(CStr::from_ptr((*desc).id), factory.strings[0].as_c_str());
            let plugin = ((*raw).create_plugin.unwrap())(raw, &host, (*desc).id);
            assert!(!plugin.is_null());
            assert!(((*plugin).init.unwrap())(plugin));

            let ext = |id: &CStr| ((*plugin).get_extension.unwrap())(plugin, id.as_ptr());
            assert!(!ext(CLAP_EXT_NOTE_PORTS).is_null());
            assert!(ext(CLAP_EXT_GUI).is_null(), "no editor, no gui");
            let params = &*ext(CLAP_EXT_PARAMS).cast::<clap_plugin_params>();
            let mut info: clap_param_info = std::mem::zeroed();
            assert!((params.get_info.unwrap())(plugin, 0, &mut info));
            let cutoff = Subtractive::new().params()[0];
            assert_eq!(info.id, cutoff.host_id());
            let mut text = [0 as c_char; 64];
            assert!((params.value_to_text.unwrap())(
                plugin,
                info.id,
                1_200.0,
                text.as_mut_ptr(),
                64
            ));
            assert_eq!(CStr::from_ptr(text.as_ptr()).to_str().unwrap(), "1200 Hz");

            assert!(((*plugin).activate.unwrap())(plugin, 48_000.0, 1, 256));
            let value = clap_event_param_value {
                header: header(
                    size_of::<clap_event_param_value>(),
                    CLAP_EVENT_PARAM_VALUE,
                    0,
                ),
                param_id: info.id,
                cookie: ptr::null_mut(),
                note_id: -1,
                port_index: -1,
                channel: -1,
                key: -1,
                value: 880.0,
            };
            let note = clap_event_note {
                header: header(size_of::<clap_event_note>(), CLAP_EVENT_NOTE_ON, 0),
                note_id: -1,
                port_index: 0,
                channel: 0,
                key: 60,
                velocity: 1.0,
            };
            let mut events = Events(vec![&value.header, &note.header]);
            let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
            run(plugin, &mut l, &mut r, &mut events);
            assert!(l.iter().any(|s| s.abs() > 0.01), "the note sounds");
            let mut now = 0.0;
            assert!((params.get_value.unwrap())(plugin, info.id, &mut now));
            assert_eq!(now, 880.0);

            ((*plugin).deactivate.unwrap())(plugin);
            ((*plugin).destroy.unwrap())(plugin);
        }
    }

    #[derive(Default)]
    struct Steady;
    impl Effect for Steady {
        const METERS: &'static [&'static str] = &["level", "broken"];
        fn process(&mut self, _: &mut [&mut [f32]], _: &crate::plugin::Params) {}
        fn meter(&self, index: usize) -> f32 {
            [3.5, f32::NAN][index]
        }
    }

    #[test]
    fn a_plugins_meters_reach_its_editor() {
        static SLOT: OnceLock<Factory> = OnceLock::new();
        let factory = factory::<Fx<Steady>>(&SLOT);
        let host = host();
        unsafe {
            let plugin = (factory.create)(factory, &host);
            let shared = Arc::clone(&instance::<Fx<Steady>>(plugin).unwrap().shared);
            let editor = EditorHost::new(shared);
            assert!(((*plugin).activate.unwrap())(plugin, 48_000.0, 1, 64));
            assert_eq!(editor.meter(0), 0.0);
            let (mut l, mut r) = (vec![0.5f32; 64], vec![0.5f32; 64]);
            run(plugin, &mut l, &mut r, &mut Events(Vec::new()));
            assert_eq!((editor.meter(0), editor.meter(1)), (3.5, 0.0));
            ((*plugin).destroy.unwrap())(plugin);
        }
    }

    #[derive(Default)]
    struct Boom;
    impl Effect for Boom {
        const SIDECHAIN: bool = true;
        fn process(&mut self, _: &mut [&mut [f32]], _: &crate::plugin::Params) {
            panic!("boom");
        }
    }

    #[test]
    fn an_effect_has_a_side_chain_and_survives_its_own_panic() {
        static SLOT: OnceLock<Factory> = OnceLock::new();
        let factory = factory::<Fx<Boom>>(&SLOT);
        let host = host();
        unsafe {
            let plugin = (factory.create)(factory, &host);
            let ports = &*((*plugin).get_extension.unwrap())(plugin, CLAP_EXT_AUDIO_PORTS.as_ptr())
                .cast::<clap_plugin_audio_ports>();
            assert_eq!((ports.count.unwrap())(plugin, true), 2);
            let mut info: clap_audio_port_info = std::mem::zeroed();
            assert!((ports.get.unwrap())(plugin, 1, true, &mut info));
            assert_eq!(info.flags & CLAP_AUDIO_PORT_IS_MAIN, 0);
            assert!(
                ((*plugin).get_extension.unwrap())(plugin, CLAP_EXT_NOTE_PORTS.as_ptr()).is_null()
            );

            assert!(((*plugin).activate.unwrap())(plugin, 48_000.0, 1, 64));
            let (mut l, mut r) = (vec![0.5f32; 64], vec![0.5f32; 64]);
            let hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(|_| {}));
            run(plugin, &mut l, &mut r, &mut Events(Vec::new()));
            std::panic::set_hook(hook);
            assert!(l.iter().chain(&r).all(|&s| s == 0.0));

            // State saves and loads through the host's streams.
            let state = &*((*plugin).get_extension.unwrap())(plugin, CLAP_EXT_STATE.as_ptr())
                .cast::<clap_plugin_state>();
            unsafe extern "C" fn write(s: *const clap_ostream, b: *const c_void, n: u64) -> i64 {
                let out = &mut *(*s).ctx.cast::<Vec<u8>>();
                out.extend_from_slice(slice::from_raw_parts(b.cast::<u8>(), n as usize));
                n as i64
            }
            let mut saved = Vec::<u8>::new();
            let out = clap_ostream {
                ctx: (&mut saved as *mut Vec<u8>).cast(),
                write: Some(write),
            };
            assert!((state.save.unwrap())(plugin, &out));
            assert!(saved.starts_with(b"SPB2"));
            ((*plugin).destroy.unwrap())(plugin);
        }
    }

    /// What a plugin sent, as frame, type, key or status, and value.
    type Sent = Vec<(u32, u16, u8, f64)>;

    unsafe extern "C" fn take_event(
        list: *const clap_output_events,
        event: *const clap_event_header,
    ) -> bool {
        let sent = &mut *(*list).ctx.cast::<Sent>();
        let head = &*event;
        sent.push(if head.type_ == CLAP_EVENT_MIDI {
            let midi = &*event.cast::<clap_event_midi>();
            (head.time, head.type_, midi.data[0], f64::from(midi.data[2]))
        } else {
            let note = &*event.cast::<clap_event_note>();
            assert_eq!((note.port_index, note.note_id), (0, -1));
            (head.time, head.type_, note.key as u8, note.velocity)
        });
        true
    }

    #[test]
    fn a_note_effect_sends_its_notes_at_their_frames() {
        type Fifths = crate::plugin::NoteFx<crate::plugin::note_effect::fixture::Fifths>;
        static SLOT: OnceLock<Factory> = OnceLock::new();
        let factory = factory::<Fifths>(&SLOT);
        let host = host();
        unsafe {
            let plugin = (factory.create)(factory, &host);
            let ext = |id: &CStr| ((*plugin).get_extension.unwrap())(plugin, id.as_ptr());
            let audio = &*ext(CLAP_EXT_AUDIO_PORTS).cast::<clap_plugin_audio_ports>();
            let ports = &*ext(CLAP_EXT_NOTE_PORTS).cast::<clap_plugin_note_ports>();
            for is_input in [true, false] {
                assert_eq!((audio.count.unwrap())(plugin, is_input), 0);
                assert_eq!((ports.count.unwrap())(plugin, is_input), 1);
                let mut info: clap_note_port_info = std::mem::zeroed();
                assert!((ports.get.unwrap())(plugin, 0, is_input, &mut info));
                assert!(!(ports.get.unwrap())(plugin, 1, is_input, &mut info));
            }
            assert!(((*plugin).activate.unwrap())(plugin, 48_000.0, 1, 128));

            let block = |events: Vec<*const clap_event_header>| {
                let mut events = Events(events);
                let mut sent = Sent::new();
                let input = clap_input_events {
                    ctx: (&mut events as *mut Events).cast(),
                    size: Some(events_size),
                    get: Some(events_get),
                };
                let output = clap_output_events {
                    ctx: (&mut sent as *mut Sent).cast(),
                    try_push: Some(take_event),
                };
                let process = clap_process {
                    steady_time: 0,
                    frames_count: 128,
                    transport: ptr::null(),
                    audio_inputs: ptr::null(),
                    audio_outputs: ptr::null_mut(),
                    audio_inputs_count: 0,
                    audio_outputs_count: 0,
                    in_events: &input,
                    out_events: &output,
                };
                ((*plugin).process.unwrap())(plugin, &process);
                sent
            };
            let key = |time| clap_event_note {
                header: header(size_of::<clap_event_note>(), CLAP_EVENT_NOTE_ON, time),
                note_id: -1,
                port_index: 0,
                channel: 0,
                key: 60,
                velocity: 0.5,
            };
            let wheel = clap_event_midi {
                header: header(size_of::<clap_event_midi>(), CLAP_EVENT_MIDI, 8),
                port_index: 0,
                data: [0xB0, 1, 127],
            };
            assert_eq!(
                block(vec![&wheel.header, &key(32).header]),
                [
                    (8, CLAP_EVENT_MIDI, 0xB0, 127.0),
                    (32, CLAP_EVENT_NOTE_ON, 67, 0.5)
                ]
            );
            // A hundred frames long: into the next block.
            assert_eq!(block(vec![]), [(4, CLAP_EVENT_NOTE_OFF, 67, 0.0)]);

            // A reset ends what sounds.
            assert_eq!(block(vec![&key(100).header]).len(), 1);
            ((*plugin).reset.unwrap())(plugin);
            assert_eq!(block(vec![]), [(0, CLAP_EVENT_NOTE_OFF, 67, 0.0)]);
            assert_eq!(block(vec![]), []);

            ((*plugin).deactivate.unwrap())(plugin);
            ((*plugin).destroy.unwrap())(plugin);
        }
    }
}
