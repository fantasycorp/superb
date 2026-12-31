//! A [`Processor`] as a VST3 plugin, behind the `vst3-export` feature.
//!
//! [`export_plugin!`](crate::export_plugin) (or [`export_vst3!`](crate::export_vst3)
//! for VST3 alone) is all a plugin crate writes: it defines the module's
//! entry points (`GetPluginFactory` and the platform's `bundleEntry` /
//! `ModuleEntry` / `InitDll` pairs) around [`factory`]. The crate is a
//! `cdylib`; `superb bundle` lays the library out as a `.vst3`
//! bundle.
//!
//! The plugin is one class, a *single-component* VST3 plugin: the same
//! object is the processor (`IComponent`, `IAudioProcessor`) and the
//! controller (`IEditController`), so parameters live in one place. An
//! instrument has one stereo output bus and one event input bus; an effect
//! (an [`Fx`](super::Fx), whose [`Info::kind`](super::Info::kind) is
//! [`Kind::Effect`]) has a stereo input and a stereo output bus, and
//! processes the input in place. A note effect
//! ([`Kind::NoteEffect`]) has the buses of an instrument, whose place in a
//! host it takes, with a silent output; a plugin with a
//! [`note_output`](super::Processor::note_output) has an event output bus.
//! Note on and off
//! become [`Event::NoteOn`] / [`Event::NoteOff`], polyphonic pressure
//! [`Event::Pressure`], and parameter changes [`Event::Param`], each at its
//! frame. An instrument also answers `IMidiMapping`: every MIDI controller,
//! channel pressure and pitch bend on every channel is a hidden parameter
//! the host drives, and arrives as [`Event::Controller`],
//! [`Event::Pressure`] or [`Event::PitchBend`]. Parameters are the
//! processor's [`Param`]s: their VST3 ids are [`Param::host_id`] (stable
//! when parameters move), stepped ones are lists, and VST3's normalised
//! 0..1 maps to plain units with [`Param::from_normalized`] (Hz on a log
//! scale). State is every parameter's plain value, by id. The host's tempo,
//! position and play state reach [`Processor::transport`] before each
//! block. An effect that takes a side chain gets a second, auxiliary
//! stereo input bus. A panic in the processor or the editor is caught: the
//! instance goes silent instead of taking the host down.
//!
//! The class id is derived from [`Info::id`](super::Info::id) by
//! [`class_id`], so it is stable as long as the id is. A processor's
//! [`latency`](super::Processor::latency) is the plugin's. An optional editor ([`EditorView`]) can be wired with
//! `export_vst3!(MyPlugin, editor = my_editor)`. Not yet: a processor's own
//! state beside its parameters.

// Every `unsafe fn` here is a VST3 entry point, and its body runs under
// that call's contract (valid pointers from the host, the threading rules of
// the VST 3 API), so the operations inside are not wrapped one by one.
#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::{c_char, c_void, CStr};
use std::marker::PhantomData;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use vst3::Steinberg::Vst::Event_::EventTypes_;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{uid, Class, ComPtr, ComRef, ComWrapper};

pub use super::editor::{EditorFactory, EditorHost, EditorView, ParentWindow};
use super::param::check;
use super::shared::{peak_of, EditNotifier, SharedParams};
use super::{sort_by_frame, Event, Info, Kind, NoteOutput, Param, Processor, Transport};

/// Most events (notes and parameter points) one block takes; the rest are
/// dropped rather than allocated for.
pub const EVENT_CAPACITY: usize = 1024;
const SAMPLE_RATE: f64 = 44_100.0;
const MAX_FRAMES: usize = 4_096;

/// The VST3 class id of the plugin whose [`Info::id`](super::Info::id) is
/// `id`: two 64-bit FNV-1a hashes of it. Stable for an id; hosts and saved
/// projects key on it.
pub fn class_id(id: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (half, seed) in [0xcbf2_9ce4_8422_2325u64, 0x6c62_272e_07bb_0142]
        .iter()
        .enumerate()
    {
        let mut hash = *seed;
        for byte in id.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        out[half * 8..half * 8 + 8].copy_from_slice(&hash.to_be_bytes());
    }
    out
}

fn tuid(id: &str) -> TUID {
    let b = class_id(id);
    let word = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    uid(word(0), word(4), word(8), word(12))
}

fn copy_cstr(dst: &mut [c_char], text: &str) {
    dst.fill(0);
    let room = dst.len() - 1;
    for (d, b) in dst.iter_mut().zip(text.bytes().take(room)) {
        *d = b as c_char;
    }
}

fn copy_wstr(dst: &mut [TChar], text: &str) {
    dst.fill(0);
    let room = dst.len() - 1;
    for (d, u) in dst.iter_mut().zip(text.encode_utf16().take(room)) {
        *d = u;
    }
}

/// The first id of the hidden parameters an instrument's MIDI controllers
/// arrive through: `MIDI_IDS + channel * 256 + controller`, where the
/// controller is 0..=127, 128 for channel pressure, 129 for pitch bend.
const MIDI_IDS: u32 = 0x4000_0000;
/// Controllers per channel: 128 CCs, pressure, pitch bend.
const MIDI_PER_CHANNEL: u32 = 130;

fn midi_id(channel: u32, controller: u32) -> u32 {
    MIDI_IDS + channel * 256 + controller
}

/// What a hidden MIDI parameter's normalised value means, as an event.
fn midi_event(id: u32, frame: u32, normalized: f64) -> Option<Event> {
    let offset = id.checked_sub(MIDI_IDS)?;
    let (channel, controller) = (offset / 256, offset % 256);
    if channel > 15 || controller >= MIDI_PER_CHANNEL {
        return None;
    }
    let channel = channel as u8;
    let value = normalized.clamp(0.0, 1.0) as f32;
    Some(match controller {
        128 => Event::Pressure {
            frame,
            channel,
            pitch: None,
            value,
        },
        129 => Event::PitchBend {
            frame,
            channel,
            value: value * 2.0 - 1.0,
        },
        number => Event::Controller {
            frame,
            channel,
            number: number as u8,
            value,
        },
    })
}

fn sub_categories(kind: Kind) -> &'static str {
    match kind {
        Kind::Instrument => "Instrument|Synth",
        Kind::Effect => "Fx",
        // VST3 has no category for these. As an instrument a host puts it on
        // a track with notes; the second word is ours, for people.
        Kind::NoteEffect => "Instrument|Note Effect",
    }
}

struct Engine<P> {
    processor: P,
    events: Vec<Event>,
    /// The notes it sends; no room when it sends none.
    notes: NoteOutput,
    /// The plane a plugin that sends notes runs over when the host gives it
    /// no audio output.
    scratch: Vec<f32>,
    rate: f64,
    max_frames: usize,
    active: bool,
}

/// Reports an editor's gestures to the host, by host id.
struct Vst3Notifier {
    handler: ComPtr<IComponentHandler>,
    /// Host id of each parameter, by position.
    ids: Box<[u32]>,
}

impl EditNotifier for Vst3Notifier {
    fn begin_edit(&self, index: u32) {
        if let Some(&id) = self.ids.get(index as usize) {
            // SAFETY: the handler is a live host object (we hold a reference).
            unsafe {
                self.handler.beginEdit(id);
            }
        }
    }
    fn perform_edit(&self, index: u32, _plain: f32, normalized: f64) {
        if let Some(&id) = self.ids.get(index as usize) {
            // SAFETY: as above.
            unsafe {
                self.handler.performEdit(id, normalized);
            }
        }
    }
    fn end_edit(&self, index: u32) {
        if let Some(&id) = self.ids.get(index as usize) {
            // SAFETY: as above.
            unsafe {
                self.handler.endEdit(id);
            }
        }
    }
    fn rescan(&self, _shared: &SharedParams) {
        // SAFETY: as above.
        unsafe {
            self.handler
                .restartComponent(RestartFlags_::kParamValuesChanged as int32);
        }
    }
}

/// COM wrapper implementing VST3 `IPlugView` around any [`EditorView`].
struct PlugView {
    view: Mutex<Box<dyn EditorView>>,
    attached: AtomicBool,
    frame: Mutex<Option<ComPtr<IPlugFrame>>>,
}

impl PlugView {
    fn new(view: Box<dyn EditorView>) -> Self {
        Self {
            view: Mutex::new(view),
            attached: AtomicBool::new(false),
            frame: Mutex::new(None),
        }
    }
}

impl Drop for PlugView {
    fn drop(&mut self) {
        if self.attached.swap(false, Ordering::AcqRel) {
            if let Ok(mut view) = self.view.lock() {
                view.detach();
            }
        }
    }
}

impl Class for PlugView {
    type Interfaces = (IPlugView,);
}

unsafe fn parse_platform(parent: *mut c_void, kind: FIDString) -> Option<ParentWindow> {
    if parent.is_null() || kind.is_null() {
        return None;
    }
    let name = CStr::from_ptr(kind).to_bytes();
    #[cfg(target_os = "macos")]
    if name == CStr::from_ptr(kPlatformTypeNSView).to_bytes() {
        return Some(ParentWindow::NsView(parent));
    }
    #[cfg(target_os = "windows")]
    if name == CStr::from_ptr(kPlatformTypeHWND).to_bytes() {
        return Some(ParentWindow::Hwnd(parent));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if name == CStr::from_ptr(kPlatformTypeX11EmbedWindowID).to_bytes() {
        return Some(ParentWindow::X11(parent as u64));
    }
    None
}

unsafe fn platform_supported(kind: FIDString) -> bool {
    if kind.is_null() {
        return false;
    }
    let name = CStr::from_ptr(kind).to_bytes();
    #[cfg(target_os = "macos")]
    {
        name == CStr::from_ptr(kPlatformTypeNSView).to_bytes()
    }
    #[cfg(target_os = "windows")]
    {
        name == CStr::from_ptr(kPlatformTypeHWND).to_bytes()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        name == CStr::from_ptr(kPlatformTypeX11EmbedWindowID).to_bytes()
    }
}

impl IPlugViewTrait for PlugView {
    unsafe fn isPlatformTypeSupported(&self, kind: FIDString) -> tresult {
        if platform_supported(kind) {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn attached(&self, parent: *mut c_void, kind: FIDString) -> tresult {
        let Some(handle) = parse_platform(parent, kind) else {
            return kInvalidArgument;
        };
        let Ok(mut view) = self.view.lock() else {
            return kInternalError;
        };
        if self.attached.load(Ordering::Acquire) {
            view.detach();
            self.attached.store(false, Ordering::Release);
        }
        let attached =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view.attach(handle)));
        match attached {
            Ok(Ok(())) => {
                self.attached.store(true, Ordering::Release);
                kResultOk
            }
            Ok(Err(e)) => {
                log::warn!("superb vst3 editor attach failed: {e}");
                kResultFalse
            }
            Err(_) => {
                log::error!("superb vst3 editor panicked while attaching");
                kResultFalse
            }
        }
    }

    unsafe fn removed(&self) -> tresult {
        if self.attached.swap(false, Ordering::AcqRel) {
            if let Ok(mut view) = self.view.lock() {
                view.detach();
            }
        }
        if let Ok(mut frame) = self.frame.lock() {
            *frame = None;
        }
        kResultOk
    }

    unsafe fn onWheel(&self, _distance: f32) -> tresult {
        kResultFalse
    }

    unsafe fn onKeyDown(&self, _key: char16, _key_code: int16, _modifiers: int16) -> tresult {
        kResultFalse
    }

    unsafe fn onKeyUp(&self, _key: char16, _key_code: int16, _modifiers: int16) -> tresult {
        kResultFalse
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        let Some(rect) = size.as_mut() else {
            return kInvalidArgument;
        };
        let Ok(view) = self.view.lock() else {
            return kInternalError;
        };
        let (w, h) = view.size();
        rect.left = 0;
        rect.top = 0;
        rect.right = w as int32;
        rect.bottom = h as int32;
        kResultOk
    }

    unsafe fn onSize(&self, new_size: *mut ViewRect) -> tresult {
        let Some(rect) = new_size.as_ref() else {
            return kInvalidArgument;
        };
        let Ok(mut view) = self.view.lock() else {
            return kInternalError;
        };
        let w = (rect.right - rect.left).max(1) as u32;
        let h = (rect.bottom - rect.top).max(1) as u32;
        let resized = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view.resize(w, h)));
        if resized.is_ok() {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn onFocus(&self, _state: TBool) -> tresult {
        kResultFalse
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        let frame = ComRef::from_raw(frame).map(|f| f.to_com_ptr());
        match self.frame.lock() {
            Ok(mut slot) => {
                *slot = frame;
                kResultOk
            }
            Err(_) => kInternalError,
        }
    }

    unsafe fn canResize(&self) -> tresult {
        let Ok(view) = self.view.lock() else {
            return kResultFalse;
        };
        if view.resizable() {
            kResultTrue
        } else {
            kResultFalse
        }
    }

    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        let Some(rect) = rect.as_mut() else {
            return kInvalidArgument;
        };
        let Ok(view) = self.view.lock() else {
            return kInternalError;
        };
        let ((min_w, min_h), (max_w, max_h)) = view.size_bounds();
        let w = (rect.right - rect.left).clamp(min_w as int32, max_w as int32);
        let h = (rect.bottom - rect.top).clamp(min_h as int32, max_h as int32);
        rect.right = rect.left + w;
        rect.bottom = rect.top + h;
        kResultOk
    }
}

/// One instance: processor and controller in one object.
struct Plugin<P: Processor> {
    engine: Mutex<Engine<P>>,
    shared: Arc<SharedParams>,
    /// An effect: an audio input bus, no event bus.
    effect: bool,
    /// An effect with a side-chain: a second, auxiliary audio input bus.
    sidechain: bool,
    /// It sends notes: an event output bus.
    note_output: bool,
    editor: Option<EditorFactory>,
}

impl<P: Processor + Default + 'static> Plugin<P> {
    fn new(editor: Option<EditorFactory>) -> Option<Self> {
        let processor = P::default();
        let info = processor.info();
        let params = processor.params();
        let presets = processor.presets();
        let meters = processor.meters();
        let effect = info.kind == Kind::Effect;
        let sidechain = effect && processor.sidechain();
        let note_output = processor.note_output();
        check(params).ok()?;
        Some(Self {
            engine: Mutex::new(Engine {
                processor,
                events: Vec::with_capacity(EVENT_CAPACITY),
                notes: NoteOutput::with_capacity(if note_output { EVENT_CAPACITY } else { 0 }),
                scratch: Vec::new(),
                rate: SAMPLE_RATE,
                max_frames: MAX_FRAMES,
                active: false,
            }),
            shared: Arc::new(SharedParams::new(info, params, presets).with_meters(meters)),
            effect,
            sidechain,
            note_output,
            editor,
        })
    }

    /// The position of the parameter the host calls `id`.
    fn index(&self, id: ParamID) -> Option<u32> {
        self.shared.index_of(id)
    }

    /// The parameter the host calls `id`.
    fn param(&self, id: ParamID) -> Option<&'static Param> {
        self.index(id).and_then(|i| self.shared.param(i))
    }

    fn value(&self, id: ParamID) -> Option<f32> {
        self.index(id).and_then(|i| self.shared.value(i))
    }

    fn store(&self, id: ParamID, plain: f32) {
        if let Some(i) = self.index(id) {
            self.shared.store(i, plain);
        }
    }

    /// Hidden MIDI-controller parameters: an instrument's only.
    fn midi_params(&self) -> u32 {
        if self.effect {
            0
        } else {
            16 * MIDI_PER_CHANNEL
        }
    }

    fn state(&self) -> Vec<u8> {
        self.shared.state_bytes()
    }

    fn load(&self, bytes: &[u8]) -> bool {
        self.shared.load_state_bytes(bytes)
    }
}

/// Reads a whole stream (state is small).
unsafe fn read_all(stream: *mut IBStream) -> Option<Vec<u8>> {
    let stream = ComRef::from_raw(stream)?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        let mut read = 0;
        if stream.read(
            chunk.as_mut_ptr() as *mut c_void,
            chunk.len() as int32,
            &mut read,
        ) != kResultOk
        {
            return None;
        }
        if read <= 0 {
            return Some(bytes);
        }
        bytes.extend_from_slice(&chunk[..read as usize]);
        if (read as usize) < chunk.len() {
            return Some(bytes);
        }
    }
}

unsafe fn write_all(stream: *mut IBStream, bytes: &[u8]) -> tresult {
    let Some(stream) = ComRef::from_raw(stream) else {
        return kInvalidArgument;
    };
    let mut written = 0;
    if stream.write(
        bytes.as_ptr() as *mut c_void,
        bytes.len() as int32,
        &mut written,
    ) != kResultOk
        || written as usize != bytes.len()
    {
        return kResultFalse;
    }
    kResultOk
}

impl<P: Processor + Default + 'static> Class for Plugin<P> {
    type Interfaces = (
        IComponent,
        IAudioProcessor,
        IProcessContextRequirements,
        IEditController,
        IMidiMapping,
    );
}

impl<P: Processor + Default + 'static> IProcessContextRequirementsTrait for Plugin<P> {
    unsafe fn getProcessContextRequirements(&self) -> uint32 {
        use IProcessContextRequirements_::Flags_::*;
        (kNeedTempo
            | kNeedTimeSignature
            | kNeedTransportState
            | kNeedProjectTimeMusic
            | kNeedBarPositionMusic
            | kNeedCycleMusic) as uint32
    }
}

impl<P: Processor + Default + 'static> IMidiMappingTrait for Plugin<P> {
    unsafe fn getMidiControllerAssignment(
        &self,
        bus: int32,
        channel: int16,
        controller: CtrlNumber,
        id: *mut ParamID,
    ) -> tresult {
        if self.effect || bus != 0 || id.is_null() {
            return kResultFalse;
        }
        let (Ok(channel), Ok(controller)) = (u32::try_from(channel), u32::try_from(controller))
        else {
            return kResultFalse;
        };
        if channel > 15 || controller >= MIDI_PER_CHANNEL {
            return kResultFalse;
        }
        *id = midi_id(channel, controller);
        kResultOk
    }
}

/// The host's transport, from a block's `ProcessContext`.
// The flags are `u32` on macOS and Linux, `i32` on Windows.
#[allow(clippy::unnecessary_cast)]
unsafe fn transport_of(context: *const ProcessContext) -> Option<Transport> {
    use ProcessContext_::StatesAndFlags_::*;
    let c = context.as_ref()?;
    let has = |flag: u32| c.state & flag != 0;
    let mut t = Transport {
        playing: has(kPlaying as u32),
        recording: has(kRecording as u32),
        looping: has(kCycleActive as u32),
        ..Transport::default()
    };
    if has(kTempoValid as u32) && c.tempo > 0.0 {
        t.tempo = c.tempo;
    }
    if has(kProjectTimeMusicValid as u32) {
        t.beat = c.projectTimeMusic;
    }
    if has(kBarPositionValid as u32) {
        t.bar_start = c.barPositionMusic;
    }
    if has(kTimeSigValid as u32) && c.timeSigNumerator > 0 && c.timeSigDenominator > 0 {
        t.numerator = c.timeSigNumerator as u32;
        t.denominator = c.timeSigDenominator as u32;
    }
    if has(kCycleValid as u32) {
        t.loop_start = c.cycleStartMusic;
        t.loop_end = c.cycleEndMusic;
    }
    Some(t)
}

impl<P: Processor + Default + 'static> IPluginBaseTrait for Plugin<P> {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        self.shared.set_notifier(None);
        kResultOk
    }
}

impl<P: Processor + Default + 'static> IComponentTrait for Plugin<P> {
    unsafe fn getControllerClassId(&self, _class_id: *mut TUID) -> tresult {
        // One component: the controller is this object.
        kResultFalse
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kResultOk
    }

    unsafe fn getBusCount(&self, media: MediaType, dir: BusDirection) -> int32 {
        let audio = media == MediaTypes_::kAudio as MediaType;
        let events = media == MediaTypes_::kEvent as MediaType;
        let output = dir == BusDirections_::kOutput as BusDirection;
        let audio_in = audio && !output && self.effect;
        let events_in = events && !output && !self.effect;
        let events_out = events && output && self.note_output;
        if audio_in && self.sidechain {
            return 2;
        }
        int32::from((audio && output) || audio_in || events_in || events_out)
    }

    unsafe fn getBusInfo(
        &self,
        media: MediaType,
        dir: BusDirection,
        index: int32,
        bus: *mut BusInfo,
    ) -> tresult {
        if index < 0 || index >= self.getBusCount(media, dir) || bus.is_null() {
            return kInvalidArgument;
        }
        let bus = &mut *bus;
        bus.mediaType = media;
        bus.direction = dir;
        bus.busType = if index == 0 {
            BusTypes_::kMain
        } else {
            BusTypes_::kAux
        } as BusType;
        bus.flags = if index == 0 {
            BusInfo_::BusFlags_::kDefaultActive as uint32
        } else {
            0
        };
        if media == MediaTypes_::kAudio as MediaType {
            bus.channelCount = 2;
            let name = if dir == BusDirections_::kOutput as BusDirection {
                "Output"
            } else if index == 1 {
                "Side Chain"
            } else {
                "Input"
            };
            copy_wstr(&mut bus.name, name);
        } else {
            bus.channelCount = 16;
            let output = dir == BusDirections_::kOutput as BusDirection;
            copy_wstr(&mut bus.name, if output { "MIDI Out" } else { "MIDI In" });
        }
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _in: *mut RoutingInfo, _out: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(&self, _: MediaType, _: BusDirection, _: int32, _: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        let Ok(mut engine) = self.engine.lock() else {
            return kInternalError;
        };
        let engine = &mut *engine;
        if state != 0 {
            // A reactivation gives a processor that panicked another go.
            self.shared.revive();
            let (rate, max_frames) = (engine.rate as f32, engine.max_frames);
            let processor = &mut engine.processor;
            let ok = self
                .shared
                .guard(false, || processor.activate(rate, max_frames).is_ok());
            if !ok {
                return kResultFalse;
            }
            if self.note_output {
                engine.scratch = vec![0.0; max_frames];
            }
            self.shared.stale.store(true, Ordering::Release);
            engine.active = true;
        } else {
            let processor = &mut engine.processor;
            self.shared.guard((), || processor.reset());
            // What is sounding ends when the next block runs.
            engine.notes.reset();
            engine.active = false;
        }
        kResultOk
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        match read_all(state) {
            Some(bytes) if self.load(&bytes) => kResultOk,
            _ => kResultFalse,
        }
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        write_all(state, &self.state())
    }
}

impl<P: Processor + Default + 'static> IAudioProcessorTrait for Plugin<P> {
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        num_ins: int32,
        outputs: *mut SpeakerArrangement,
        num_outs: int32,
    ) -> tresult {
        let ins = if self.effect {
            let wanted = if self.sidechain { 2 } else { 1 };
            num_ins == wanted
                && !inputs.is_null()
                && slice::from_raw_parts(inputs, wanted as usize)
                    .iter()
                    .all(|&a| a == SpeakerArr::kStereo)
        } else {
            num_ins == 0
        };
        if ins && num_outs == 1 && !outputs.is_null() && *outputs == SpeakerArr::kStereo {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn getBusArrangement(
        &self,
        dir: BusDirection,
        index: int32,
        arr: *mut SpeakerArrangement,
    ) -> tresult {
        let input = dir == BusDirections_::kInput as BusDirection;
        let buses = if input {
            self.getBusCount(MediaTypes_::kAudio as MediaType, dir)
        } else {
            1
        };
        if index < 0 || index >= buses || arr.is_null() {
            return kInvalidArgument;
        }
        *arr = SpeakerArr::kStereo;
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, size: int32) -> tresult {
        if size == SymbolicSampleSizes_::kSample32 as int32 {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn getLatencySamples(&self) -> uint32 {
        self.engine.lock().map_or(0, |engine| {
            self.shared.guard(0, || engine.processor.latency())
        })
    }

    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        let Some(setup) = setup.as_ref() else {
            return kInvalidArgument;
        };
        if setup.sampleRate <= 0.0 || setup.maxSamplesPerBlock <= 0 {
            return kInvalidArgument;
        }
        let Ok(mut engine) = self.engine.lock() else {
            return kInternalError;
        };
        engine.rate = setup.sampleRate;
        engine.max_frames = setup.maxSamplesPerBlock as usize;
        kResultOk
    }

    unsafe fn setProcessing(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let Some(data) = data.as_ref() else {
            return kInvalidArgument;
        };
        // Never wait on the audio thread: a main-thread call holding the
        // engine (activation) means this block is silent.
        let Ok(mut engine) = self.engine.try_lock() else {
            silence(data);
            return kResultOk;
        };
        let engine = &mut *engine;
        if !engine.active || self.shared.panicked.load(Ordering::Relaxed) {
            silence(data);
            return kResultOk;
        }
        if self.shared.stale.swap(false, Ordering::Acquire) {
            for index in 0..self.shared.params.len() as u32 {
                if let Some(value) = self.shared.value(index) {
                    engine.processor.set_param(index, value);
                }
            }
        }
        engine.events.clear();
        let room = engine.events.capacity();
        if let Some(list) = ComRef::from_raw(data.inputEvents) {
            for i in 0..list.getEventCount() {
                // SAFETY: `Event` is plain C data; all-zero is a valid value.
                let mut event: vst3::Steinberg::Vst::Event = std::mem::zeroed();
                if list.getEvent(i, &mut event) != kResultOk || engine.events.len() == room {
                    continue;
                }
                if let Some(e) = event_of(&event) {
                    engine.events.push(e);
                }
            }
        }
        if let Some(changes) = ComRef::from_raw(data.inputParameterChanges) {
            for i in 0..changes.getParameterCount() {
                let Some(queue) = ComRef::from_raw(changes.getParameterData(i)) else {
                    continue;
                };
                let id = queue.getParameterId();
                let index = self.index(id);
                for j in 0..queue.getPointCount() {
                    let (mut offset, mut normalized) = (0, 0.0);
                    if queue.getPoint(j, &mut offset, &mut normalized) != kResultOk {
                        continue;
                    }
                    let frame = offset.max(0) as u32;
                    let event = match index.and_then(|i| Some((i, self.shared.param(i)?))) {
                        Some((index, param)) => {
                            let value = param.from_normalized(normalized as f32);
                            self.shared.store(index, value);
                            Event::Param {
                                frame,
                                id: index,
                                value,
                            }
                        }
                        None => match midi_event(id, frame, normalized) {
                            Some(e) if !self.effect => e,
                            _ => continue,
                        },
                    };
                    if engine.events.len() < room {
                        engine.events.push(event);
                    }
                }
            }
        }
        sort_by_frame(&mut engine.events);
        if let Some(now) = transport_of(data.processContext) {
            engine.processor.transport(now);
        }

        let frames = data.numSamples.max(0) as usize;
        let mut output = if data.numOutputs > 0 && !data.outputs.is_null() {
            let bus = &mut *data.outputs;
            bus.silenceFlags = 0;
            let buffers = bus.__field0.channelBuffers32;
            let channels = if buffers.is_null() {
                0
            } else {
                bus.numChannels.clamp(0, 2) as usize
            };
            let plane = |c: usize| -> Option<&mut [f32]> {
                let p = *buffers.add(c);
                (!p.is_null()).then(|| slice::from_raw_parts_mut(p, frames))
            };
            match channels {
                2 => plane(0).zip(plane(1)).map(|(l, r)| [Some(l), Some(r)]),
                1 => plane(0).map(|l| [Some(l), None]),
                _ => None,
            }
        } else {
            None
        };
        if self.effect {
            if let Some([left, right]) = output.as_mut() {
                for (c, plane) in [left, right].into_iter().enumerate() {
                    if let Some(plane) = plane.as_deref_mut() {
                        copy_input(data, c, plane);
                    }
                }
            }
        }
        if self.sidechain {
            let side = side_planes(data, frames);
            let planes: [&[f32]; 2] = [side[0].unwrap_or(&[]), side[1].unwrap_or(&[])];
            let n = usize::from(side[0].is_some()) + usize::from(side[1].is_some());
            engine.processor.side_input(&planes[..n]);
        }
        let processor = &mut engine.processor;
        let events = &engine.events;
        let notes = &mut engine.notes;
        notes.start(frames);
        let ran = match output {
            Some([Some(left), Some(right)]) => {
                let ran = self.shared.guard(false, || {
                    processor.process_notes(&mut [&mut *left, &mut *right], events, notes);
                    true
                });
                self.shared.record_peak(0, peak_of(left));
                self.shared.record_peak(1, peak_of(right));
                ran
            }
            Some([Some(left), None]) => {
                let ran = self.shared.guard(false, || {
                    processor.process_notes(&mut [&mut *left], events, notes);
                    true
                });
                let p = peak_of(left);
                self.shared.record_peak(0, p);
                self.shared.record_peak(1, p);
                ran
            }
            // No audio output connected. Notes still need time to pass.
            _ => match engine.scratch.get_mut(..frames) {
                Some(plane) if self.note_output => self.shared.guard(false, || {
                    processor.process_notes(&mut [plane], events, notes);
                    true
                }),
                _ => self.shared.guard(false, || {
                    processor.process_notes(&mut [], events, notes);
                    true
                }),
            },
        };
        if !ran {
            notes.release_all(0);
        }
        write_events(notes, data.outputEvents);
        self.shared.publish(&engine.processor);
        if !ran {
            silence(data);
        }
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> uint32 {
        self.engine.lock().map_or(0, |engine| {
            let tail = self.shared.guard(0, || engine.processor.tail());
            if tail == u32::MAX {
                kInfiniteTail
            } else {
                tail
            }
        })
    }
}

/// A host event as a processor's event, or `None` for one it does not take.
// The event types are `u32` on macOS and Linux, `i32` on Windows.
#[allow(clippy::unnecessary_cast)]
unsafe fn event_of(event: &vst3::Steinberg::Vst::Event) -> Option<Event> {
    let frame = event.sampleOffset.max(0) as u32;
    let kind = u32::from(event.r#type);
    Some(if kind == EventTypes_::kNoteOnEvent as u32 {
        let on = event.__field0.noteOn;
        let pitch = on.pitch.clamp(0, 127) as u8;
        let channel = on.channel.clamp(0, 15) as u8;
        if on.velocity > 0.0 {
            Event::NoteOn {
                frame,
                pitch,
                velocity: on.velocity.min(1.0),
                channel,
            }
        } else {
            Event::NoteOff {
                frame,
                pitch,
                channel,
            }
        }
    } else if kind == EventTypes_::kNoteOffEvent as u32 {
        let off = event.__field0.noteOff;
        Event::NoteOff {
            frame,
            pitch: off.pitch.clamp(0, 127) as u8,
            channel: off.channel.clamp(0, 15) as u8,
        }
    } else if kind == EventTypes_::kPolyPressureEvent as u32 {
        let p = event.__field0.polyPressure;
        Event::Pressure {
            frame,
            channel: p.channel.clamp(0, 15) as u8,
            pitch: Some(p.pitch.clamp(0, 127) as u8),
            value: p.pressure.clamp(0.0, 1.0),
        }
    } else {
        return None;
    })
}

/// Sends the notes of the block just run to the host, in frame order.
// The event types are `u32` on macOS and Linux, `i32` on Windows.
#[allow(clippy::unnecessary_cast)]
unsafe fn write_events(notes: &NoteOutput, list: *mut IEventList) {
    let Some(list) = ComRef::from_raw(list) else {
        return;
    };
    for event in notes.events() {
        // SAFETY: `Event` is plain C data; all-zero is a valid value.
        let mut e: vst3::Steinberg::Vst::Event = std::mem::zeroed();
        e.sampleOffset = event.frame() as int32;
        match *event {
            Event::NoteOn {
                pitch,
                velocity,
                channel,
                ..
            } => {
                e.r#type = EventTypes_::kNoteOnEvent as uint16;
                e.__field0.noteOn = NoteOnEvent {
                    channel: i16::from(channel),
                    pitch: i16::from(pitch),
                    tuning: 0.0,
                    velocity,
                    length: 0,
                    noteId: -1,
                };
            }
            Event::NoteOff { pitch, channel, .. } => {
                e.r#type = EventTypes_::kNoteOffEvent as uint16;
                e.__field0.noteOff = NoteOffEvent {
                    channel: i16::from(channel),
                    pitch: i16::from(pitch),
                    velocity: 0.0,
                    noteId: -1,
                    tuning: 0.0,
                };
            }
            Event::Pressure {
                channel,
                pitch: Some(pitch),
                value,
                ..
            } => {
                e.r#type = EventTypes_::kPolyPressureEvent as uint16;
                e.__field0.polyPressure = PolyPressureEvent {
                    channel: i16::from(channel),
                    pitch: i16::from(pitch),
                    pressure: value,
                    noteId: -1,
                };
            }
            _ => {
                let Some([status, first, second]) = event.to_midi() else {
                    continue;
                };
                // VST3 numbers pressure and pitch bend after the 128
                // controllers.
                let (number, value, value2) = match status & 0xF0 {
                    0xD0 => (128, first, 0),
                    0xE0 => (129, first, second),
                    _ => (first, second, 0),
                };
                e.r#type = EventTypes_::kLegacyMIDICCOutEvent as uint16;
                e.__field0.midiCCOut = LegacyMIDICCOutEvent {
                    controlNumber: number,
                    channel: (status & 0x0F) as int8,
                    value: value as int8,
                    value2: value2 as int8,
                };
            }
        }
        list.addEvent(&mut e);
    }
}

/// The side-chain bus's two planes (the left for both when it is mono),
/// when the host connected one.
unsafe fn side_planes(data: &ProcessData, frames: usize) -> [Option<&[f32]>; 2] {
    if data.numInputs < 2 || data.inputs.is_null() {
        return [None, None];
    }
    let bus = &*data.inputs.add(1);
    let buffers = bus.__field0.channelBuffers32;
    let channels = bus.numChannels.max(0) as usize;
    if buffers.is_null() || channels == 0 {
        return [None, None];
    }
    let plane = |c: usize| {
        let p = *buffers.add(c.min(channels - 1));
        (!p.is_null()).then(|| slice::from_raw_parts(p as *const f32, frames))
    };
    [plane(0), plane(1)]
}

/// Copies input channel `c` (the last one for a mono input) into `plane`,
/// or silence when there is no input. Nothing to do when the host
/// processes in place.
unsafe fn copy_input(data: &ProcessData, c: usize, plane: &mut [f32]) {
    let source = if data.numInputs > 0 && !data.inputs.is_null() {
        let bus = &*data.inputs;
        let buffers = bus.__field0.channelBuffers32;
        let channels = bus.numChannels.max(0) as usize;
        if buffers.is_null() || channels == 0 {
            ptr::null_mut()
        } else {
            *buffers.add(c.min(channels - 1))
        }
    } else {
        ptr::null_mut()
    };
    if source.is_null() {
        plane.fill(0.0);
    } else if source != plane.as_mut_ptr() {
        plane.copy_from_slice(slice::from_raw_parts(source, plane.len()));
    }
}

unsafe fn silence(data: &ProcessData) {
    if data.numOutputs <= 0 || data.outputs.is_null() {
        return;
    }
    let bus = &mut *data.outputs;
    let buffers = bus.__field0.channelBuffers32;
    if buffers.is_null() {
        return;
    }
    let frames = data.numSamples.max(0) as usize;
    for c in 0..bus.numChannels.max(0) as usize {
        let p = *buffers.add(c);
        if !p.is_null() {
            slice::from_raw_parts_mut(p, frames).fill(0.0);
        }
    }
    bus.silenceFlags = u64::MAX;
}

impl<P: Processor + Default + 'static> IEditControllerTrait for Plugin<P> {
    unsafe fn setComponentState(&self, _state: *mut IBStream) -> tresult {
        // The component's state is this object's: already loaded.
        kResultOk
    }

    unsafe fn setState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getParameterCount(&self) -> int32 {
        (self.shared.params.len() as u32 + self.midi_params()) as int32
    }

    unsafe fn getParameterInfo(&self, index: int32, info: *mut ParameterInfo) -> tresult {
        use ParameterInfo_::ParameterFlags_::*;
        let (Ok(index), Some(info)) = (u32::try_from(index), info.as_mut()) else {
            return kInvalidArgument;
        };
        let count = self.shared.params.len() as u32;
        if let Some(param) = self.shared.param(index) {
            info.id = param.host_id();
            copy_wstr(&mut info.title, param.name);
            copy_wstr(&mut info.shortTitle, param.name);
            copy_wstr(&mut info.units, param.unit.label());
            info.stepCount = param.steps as int32;
            info.defaultNormalizedValue = f64::from(param.to_normalized(param.default));
            info.unitId = 0;
            info.flags = kCanAutomate as int32
                | if param.labels.len() > 1 {
                    kIsList as int32
                } else {
                    0
                };
            return kResultOk;
        }
        let midi = index - count;
        if midi >= self.midi_params() {
            return kInvalidArgument;
        }
        let (channel, controller) = (midi / MIDI_PER_CHANNEL, midi % MIDI_PER_CHANNEL);
        info.id = midi_id(channel, controller);
        let title = match controller {
            128 => format!("Pressure {}", channel + 1),
            129 => format!("Pitch Bend {}", channel + 1),
            cc => format!("CC {cc} ({})", channel + 1),
        };
        copy_wstr(&mut info.title, &title);
        copy_wstr(&mut info.shortTitle, &title);
        copy_wstr(&mut info.units, "");
        info.stepCount = 0;
        info.defaultNormalizedValue = if controller == 129 { 0.5 } else { 0.0 };
        info.unitId = 0;
        info.flags = kIsHidden as int32;
        kResultOk
    }

    unsafe fn getParamStringByValue(
        &self,
        id: ParamID,
        value: ParamValue,
        string: *mut String128,
    ) -> tresult {
        let (Some(param), false) = (self.param(id), string.is_null()) else {
            return kInvalidArgument;
        };
        copy_wstr(
            &mut *string,
            &param.display(param.from_normalized(value as f32)),
        );
        kResultOk
    }

    unsafe fn getParamValueByString(
        &self,
        id: ParamID,
        string: *mut TChar,
        value: *mut ParamValue,
    ) -> tresult {
        let (Some(param), false, false) = (self.param(id), string.is_null(), value.is_null())
        else {
            return kInvalidArgument;
        };
        let mut len = 0;
        while len < 128 && *string.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(slice::from_raw_parts(string, len));
        match param.parse(&text) {
            Some(plain) => {
                *value = f64::from(param.to_normalized(plain));
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn normalizedParamToPlain(&self, id: ParamID, value: ParamValue) -> ParamValue {
        match self.param(id) {
            Some(param) => f64::from(param.from_normalized(value as f32)),
            None => value,
        }
    }

    unsafe fn plainParamToNormalized(&self, id: ParamID, plain: ParamValue) -> ParamValue {
        match self.param(id) {
            Some(param) => f64::from(param.to_normalized(plain as f32)),
            None => plain,
        }
    }

    unsafe fn getParamNormalized(&self, id: ParamID) -> ParamValue {
        match (self.param(id), self.value(id)) {
            (Some(param), Some(value)) => f64::from(param.to_normalized(value)),
            _ => 0.0,
        }
    }

    unsafe fn setParamNormalized(&self, id: ParamID, value: ParamValue) -> tresult {
        let Some(param) = self.param(id) else {
            // A hidden MIDI controller: its value only matters in a block.
            return if midi_event(id, 0, value).is_some() {
                kResultOk
            } else {
                kInvalidArgument
            };
        };
        self.store(id, param.from_normalized(value.clamp(0.0, 1.0) as f32));
        self.shared.stale.store(true, Ordering::Release);
        kResultOk
    }

    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        let ids = self.shared.params.iter().map(Param::host_id).collect();
        let notifier = ComRef::from_raw(handler).map(|h| {
            Arc::new(Vst3Notifier {
                handler: h.to_com_ptr(),
                ids,
            }) as Arc<dyn EditNotifier>
        });
        self.shared.set_notifier(notifier);
        kResultOk
    }

    unsafe fn createView(&self, name: FIDString) -> *mut IPlugView {
        let Some(make_editor) = self.editor else {
            return ptr::null_mut();
        };
        if !name.is_null() {
            let wanted = CStr::from_ptr(ViewType::kEditor).to_bytes();
            if CStr::from_ptr(name).to_bytes() != wanted {
                return ptr::null_mut();
            }
        }
        let host = EditorHost::new(Arc::clone(&self.shared));
        // The editor is the author's code too: a panic opens no editor.
        let Ok(view) = std::panic::catch_unwind(|| make_editor(host)) else {
            log::error!(
                "superb: {} editor panicked while opening",
                self.shared.info.name
            );
            return ptr::null_mut();
        };
        match ComWrapper::new(PlugView::new(view)).to_com_ptr::<IPlugView>() {
            Some(ptr) => ptr.into_raw(),
            None => ptr::null_mut(),
        }
    }
}

struct Factory<P> {
    info: Info,
    cid: TUID,
    editor: Option<EditorFactory>,
    kind: PhantomData<fn() -> P>,
}

impl<P: Processor + Default + 'static> Class for Factory<P> {
    type Interfaces = (IPluginFactory, IPluginFactory2);
}

impl<P: Processor + Default + 'static> Factory<P> {
    fn fill(
        &self,
        index: int32,
        cid: &mut TUID,
        cardinality: &mut int32,
        category: &mut [c_char],
        name: &mut [c_char],
    ) -> bool {
        if index != 0 {
            return false;
        }
        *cid = self.cid;
        *cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstr(category, "Audio Module Class");
        copy_cstr(name, self.info.name);
        true
    }
}

impl<P: Processor + Default + 'static> IPluginFactoryTrait for Factory<P> {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        let Some(info) = info.as_mut() else {
            return kInvalidArgument;
        };
        copy_cstr(&mut info.vendor, self.info.vendor);
        copy_cstr(&mut info.url, "");
        copy_cstr(&mut info.email, "");
        info.flags = PFactoryInfo_::FactoryFlags_::kUnicode as int32;
        kResultOk
    }

    unsafe fn countClasses(&self) -> int32 {
        1
    }

    unsafe fn getClassInfo(&self, index: int32, info: *mut PClassInfo) -> tresult {
        let Some(info) = info.as_mut() else {
            return kInvalidArgument;
        };
        if self.fill(
            index,
            &mut info.cid,
            &mut info.cardinality,
            &mut info.category,
            &mut info.name,
        ) {
            kResultOk
        } else {
            kInvalidArgument
        }
    }

    unsafe fn createInstance(
        &self,
        cid: FIDString,
        iid: FIDString,
        obj: *mut *mut c_void,
    ) -> tresult {
        if cid.is_null() || iid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        *obj = ptr::null_mut();
        if *(cid as *const TUID) != self.cid {
            return kInvalidArgument;
        }
        let Some(unknown) =
            Plugin::<P>::new(self.editor).and_then(|p| ComWrapper::new(p).to_com_ptr::<FUnknown>())
        else {
            return kInternalError;
        };
        let raw = unknown.as_ptr();
        // The new reference goes to the caller; `unknown` drops its own.
        ((*(*raw).vtbl).queryInterface)(raw, iid as *const TUID, obj)
    }
}

impl<P: Processor + Default + 'static> IPluginFactory2Trait for Factory<P> {
    unsafe fn getClassInfo2(&self, index: int32, info: *mut PClassInfo2) -> tresult {
        let Some(info) = info.as_mut() else {
            return kInvalidArgument;
        };
        if !self.fill(
            index,
            &mut info.cid,
            &mut info.cardinality,
            &mut info.category,
            &mut info.name,
        ) {
            return kInvalidArgument;
        }
        info.classFlags = 0;
        copy_cstr(&mut info.subCategories, sub_categories(self.info.kind));
        copy_cstr(&mut info.vendor, self.info.vendor);
        copy_cstr(&mut info.version, self.info.version);
        copy_cstr(&mut info.sdkVersion, "VST 3.8.0");
        kResultOk
    }
}

/// The plugin factory for `P`, as `GetPluginFactory` returns it: a new
/// reference the host owns. [`export_vst3!`](crate::export_vst3) calls it;
/// there is no other reason to.
pub fn factory<P: Processor + Default + 'static>() -> *mut c_void {
    factory_inner::<P>(None)
}

/// Like [`factory`], wiring `IEditController::createView` to `editor`.
/// Called by `export_vst3!(MyPlugin, editor = my_editor)`.
pub fn factory_with_editor<P: Processor + Default + 'static>(editor: EditorFactory) -> *mut c_void {
    factory_inner::<P>(Some(editor))
}

fn factory_inner<P: Processor + Default + 'static>(editor: Option<EditorFactory>) -> *mut c_void {
    let info = P::default().info();
    let factory = Factory::<P> {
        info,
        cid: tuid(info.id),
        editor,
        kind: PhantomData,
    };
    match ComWrapper::new(factory).to_com_ptr::<IPluginFactory>() {
        Some(factory) => factory.into_raw() as *mut c_void,
        None => ptr::null_mut(),
    }
}

/// Makes this crate a VST3 plugin of the [`Processor`](crate::plugin::Processor)
/// `$plugin` (usually [`Poly`](crate::plugin::Poly)`<YourVoice, N>`): it
/// defines the entry points a host looks for. Most crates use
/// [`export_plugin!`](crate::export_plugin), which calls this and the other
/// formats' exports the crate's features enable. The crate must be a `cdylib`
/// (`[lib] crate-type = ["cdylib"]`) and use it once, at its root.
///
/// ```ignore
/// use superb::plugin::*;
/// # #[derive(Default)] struct Sub;
/// # impl Voice for Sub { fn next(&mut self, _: &Note, _: &Params) -> Option<f32> { None } }
/// export_vst3!(Poly<Sub, 8>);
/// ```
#[macro_export]
macro_rules! export_vst3 {
    ($plugin:ty, editor = $editor:expr) => {
        /// The module's factory; the host owns the reference it gets.
        #[unsafe(no_mangle)]
        pub extern "system" fn GetPluginFactory() -> *mut ::core::ffi::c_void {
            $crate::plugin::vst3::factory_with_editor::<$plugin>($editor)
        }
        $crate::export_vst3!(@platform);
    };
    ($plugin:ty) => {
        /// The module's factory; the host owns the reference it gets.
        #[unsafe(no_mangle)]
        pub extern "system" fn GetPluginFactory() -> *mut ::core::ffi::c_void {
            $crate::plugin::vst3::factory::<$plugin>()
        }
        $crate::export_vst3!(@platform);
    };
    (@platform) => {

        #[cfg(target_os = "macos")]
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        extern "C" fn bundleEntry(_bundle: *mut ::core::ffi::c_void) -> bool {
            true
        }

        #[cfg(target_os = "macos")]
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        extern "C" fn bundleExit() -> bool {
            true
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        extern "C" fn ModuleEntry(_library: *mut ::core::ffi::c_void) -> bool {
            true
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        extern "C" fn ModuleExit() -> bool {
            true
        }

        #[cfg(windows)]
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        extern "system" fn InitDll() -> bool {
            true
        }

        #[cfg(windows)]
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        extern "system" fn ExitDll() -> bool {
            true
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_ids_are_stable_and_distinct() {
        assert_eq!(class_id("dev.superb.sub"), class_id("dev.superb.sub"));
        assert_ne!(
            class_id("dev.superb.sub"),
            class_id("dev.superb.subtractive")
        );
        assert_ne!(class_id("a")[..8], class_id("a")[8..]);
    }

    #[test]
    fn values_show_with_units_and_parse_back() {
        let hz = Param::hz("Cutoff", 1_200.0);
        assert_eq!(hz.display(1_200.0), "1200 Hz");
        assert_eq!(hz.display(25.5), "25.5 Hz");
        assert_eq!(Param::new("Res", 0.0, 1.0, 0.3).display(0.3), "0.30");
        assert_eq!(hz.parse(" 1200 Hz"), Some(1_200.0));
        assert_eq!(Param::db("g", 0.0).parse("-3.5dB"), Some(-3.5));
        assert_eq!(hz.parse("loud"), None);
    }

    /// The host id of the Subtractive's first parameter (its cutoff).
    fn cutoff() -> ParamID {
        crate::plugin::Subtractive::new().params()[0].host_id()
    }

    #[test]
    fn parameters_are_known_by_stable_ids_and_midi_controllers_are_hidden() {
        let plugin = Plugin::<crate::plugin::Subtractive>::new(None).unwrap();
        let user = plugin.shared.params.len() as i32;
        assert_eq!(unsafe { plugin.getParameterCount() }, user + 16 * 130);
        let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { plugin.getParameterInfo(0, &mut info) }, kResultOk);
        assert_eq!(info.id, cutoff());
        assert_eq!(
            unsafe { plugin.getParameterInfo(user, &mut info) },
            kResultOk
        );
        assert_eq!(info.id, midi_id(0, 0));
        assert_ne!(
            info.flags & ParameterInfo_::ParameterFlags_::kIsHidden as int32,
            0
        );
        let mut id = 0;
        let bend = ControllerNumbers_::kPitchBend as CtrlNumber;
        assert_eq!(
            unsafe { plugin.getMidiControllerAssignment(0, 3, bend, &mut id) },
            kResultOk
        );
        assert_eq!(
            midi_event(id, 7, 1.0),
            Some(Event::PitchBend {
                frame: 7,
                channel: 3,
                value: 1.0
            })
        );
        assert_eq!(
            midi_event(midi_id(0, 64), 0, 1.0),
            Some(Event::Controller {
                frame: 0,
                channel: 0,
                number: 64,
                value: 1.0
            })
        );
        // An effect has neither.
        let fx = Plugin::<crate::plugin::Fx<crate::plugin::Limiter>>::new(None).unwrap();
        assert_eq!(
            unsafe { fx.getParameterCount() },
            fx.shared.params.len() as i32
        );
        assert_eq!(
            unsafe { fx.getMidiControllerAssignment(0, 0, 1, &mut id) },
            kResultFalse
        );
    }

    #[derive(Default)]
    struct Ducker;
    impl crate::plugin::Effect for Ducker {
        const SIDECHAIN: bool = true;
        fn process(&mut self, _: &mut [&mut [f32]], _: &crate::plugin::Params) {}
    }

    #[test]
    fn a_sidechain_effect_has_an_aux_input_bus() {
        let audio = MediaTypes_::kAudio as MediaType;
        let input = BusDirections_::kInput as BusDirection;
        let plugin = Plugin::<crate::plugin::Fx<Ducker>>::new(None).unwrap();
        assert_eq!(unsafe { plugin.getBusCount(audio, input) }, 2);
        let mut bus: BusInfo = unsafe { std::mem::zeroed() };
        assert_eq!(
            unsafe { plugin.getBusInfo(audio, input, 1, &mut bus) },
            kResultOk
        );
        assert_eq!(bus.busType, BusTypes_::kAux as BusType);
        let plain = Plugin::<crate::plugin::Fx<crate::plugin::Limiter>>::new(None).unwrap();
        assert_eq!(unsafe { plain.getBusCount(audio, input) }, 1);
    }

    /// The editor and the audio thread share what a plugin publishes.
    #[test]
    fn a_plugins_meters_reach_its_editor() {
        let plugin = Plugin::<crate::plugin::Fx<crate::plugin::Compressor>>::new(None).unwrap();
        let editor = EditorHost::new(Arc::clone(&plugin.shared));
        assert_eq!(editor.meters(), ["reduction"]);
        unsafe {
            let mut setup = ProcessSetup {
                processMode: 0,
                symbolicSampleSize: 0,
                maxSamplesPerBlock: 4_800,
                sampleRate: 48_000.0,
            };
            assert_eq!(plugin.setupProcessing(&mut setup), kResultOk);
            assert_eq!(plugin.setActive(1), kResultOk);
        }
        let (mut out, mut input) = (vec![0.0f32; 4_800], vec![1.0f32; 4_800]);
        let mut out_channels = [out.as_mut_ptr()];
        let mut in_channels = [input.as_mut_ptr()];
        let mut out_bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        out_bus.numChannels = 1;
        out_bus.__field0.channelBuffers32 = out_channels.as_mut_ptr();
        let mut in_bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        in_bus.numChannels = 1;
        in_bus.__field0.channelBuffers32 = in_channels.as_mut_ptr();
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = 4_800;
        data.numInputs = 1;
        data.numOutputs = 1;
        data.inputs = &mut in_bus;
        data.outputs = &mut out_bus;
        assert_eq!(editor.meter(0), 0.0);
        assert_eq!(unsafe { plugin.process(&mut data) }, kResultOk);
        // 18 dB over a 4:1 threshold.
        assert!((editor.meter(0) - 13.5).abs() < 0.01);
        assert_eq!(editor.meter(1), 0.0, "it has only one");
    }

    /// The events a host is handed or hands over.
    struct EventList(Mutex<Vec<vst3::Steinberg::Vst::Event>>);

    impl Class for EventList {
        type Interfaces = (IEventList,);
    }

    impl IEventListTrait for EventList {
        unsafe fn getEventCount(&self) -> int32 {
            self.0.lock().unwrap().len() as int32
        }
        unsafe fn getEvent(&self, index: int32, e: *mut vst3::Steinberg::Vst::Event) -> tresult {
            *e = self.0.lock().unwrap()[index as usize];
            kResultOk
        }
        unsafe fn addEvent(&self, e: *mut vst3::Steinberg::Vst::Event) -> tresult {
            self.0.lock().unwrap().push(*e);
            kResultOk
        }
    }

    #[test]
    #[allow(clippy::unnecessary_cast)] // the enums are signed on Windows
    fn a_note_effect_sends_its_notes_at_their_frames() {
        type Fifths = crate::plugin::NoteFx<crate::plugin::note_effect::fixture::Fifths>;
        const ON: u16 = EventTypes_::kNoteOnEvent as u16;
        const OFF: u16 = EventTypes_::kNoteOffEvent as u16;
        const CC: u16 = EventTypes_::kLegacyMIDICCOutEvent as u16;
        const POLY: u16 = EventTypes_::kPolyPressureEvent as u16;
        let plugin = Plugin::<Fifths>::new(None).unwrap();
        let (audio, midi) = (
            MediaTypes_::kAudio as MediaType,
            MediaTypes_::kEvent as MediaType,
        );
        let (input, output) = (
            BusDirections_::kInput as BusDirection,
            BusDirections_::kOutput as BusDirection,
        );
        unsafe {
            assert_eq!(plugin.getBusCount(midi, input), 1);
            assert_eq!(plugin.getBusCount(midi, output), 1);
            assert_eq!(plugin.getBusCount(audio, input), 0);
            let mut bus: BusInfo = std::mem::zeroed();
            assert_eq!(plugin.getBusInfo(midi, output, 0, &mut bus), kResultOk);
            assert_eq!(bus.direction, output);
            let plain = Plugin::<crate::plugin::Subtractive>::new(None).unwrap();
            assert_eq!(plain.getBusCount(midi, output), 0);
            let mut setup = ProcessSetup {
                processMode: 0,
                symbolicSampleSize: 0,
                maxSamplesPerBlock: 128,
                sampleRate: 48_000.0,
            };
            assert_eq!(plugin.setupProcessing(&mut setup), kResultOk);
            assert_eq!(plugin.setActive(1), kResultOk);
        }
        // What came out, as frame, type and pitch or controller.
        let read = |list: &EventList| {
            let what = |e: &vst3::Steinberg::Vst::Event| {
                // SAFETY: `type` says which field is set.
                let what = unsafe {
                    match e.r#type {
                        ON => e.__field0.noteOn.pitch,
                        OFF => e.__field0.noteOff.pitch,
                        POLY => (e.__field0.polyPressure.pressure * 100.0) as i16,
                        _ => {
                            let cc = e.__field0.midiCCOut;
                            i16::from(cc.controlNumber) + i16::from(cc.value2)
                        }
                    }
                };
                (e.sampleOffset, e.r#type, what)
            };
            list.0.lock().unwrap().iter().map(what).collect::<Vec<_>>()
        };
        // One block with no audio buffers.
        let block = |keys: &[(i32, i16)]| {
            let heard = keys.iter().map(|&(frame, pitch)| {
                let mut e: vst3::Steinberg::Vst::Event = unsafe { std::mem::zeroed() };
                e.sampleOffset = frame;
                e.r#type = ON;
                e.__field0.noteOn = NoteOnEvent {
                    channel: 0,
                    pitch,
                    tuning: 0.0,
                    velocity: 0.5,
                    length: 0,
                    noteId: -1,
                };
                e
            });
            let heard = ComWrapper::new(EventList(Mutex::new(heard.collect())));
            let sent = ComWrapper::new(EventList(Mutex::new(Vec::new())));
            let heard_ptr = heard.to_com_ptr::<IEventList>().unwrap();
            let sent_ptr = sent.to_com_ptr::<IEventList>().unwrap();
            let mut data: ProcessData = unsafe { std::mem::zeroed() };
            data.numSamples = 128;
            data.inputEvents = heard_ptr.as_ptr();
            data.outputEvents = sent_ptr.as_ptr();
            assert_eq!(unsafe { plugin.process(&mut data) }, kResultOk);
            read(&sent)
        };
        assert_eq!(block(&[(32, 60)]), [(32, ON, 67)]);
        // A hundred frames long: into the next block.
        assert_eq!(block(&[]), [(4, OFF, 67)]);

        // Deactivating ends what sounds, once it runs again.
        assert_eq!(block(&[(100, 60)]), [(100, ON, 67)]);
        unsafe {
            plugin.setActive(0);
            plugin.setActive(1);
        }
        assert_eq!(block(&[]), [(0, OFF, 67)]);
        assert_eq!(block(&[]), []);

        // Everything else a plugin can send has an event of its own too.
        let mut notes = NoteOutput::with_capacity(16);
        notes.start(128);
        notes.send(Event::controller(9, 1, 1.0));
        notes.send(Event::PitchBend {
            frame: 10,
            channel: 2,
            value: 0.0,
        });
        for (frame, pitch) in [(11, None), (12, Some(60))] {
            notes.send(Event::Pressure {
                frame,
                channel: 0,
                pitch,
                value: 0.5,
            });
        }
        let sent = ComWrapper::new(EventList(Mutex::new(Vec::new())));
        let list = sent.to_com_ptr::<IEventList>().unwrap();
        // SAFETY: `list` lives through the call.
        unsafe { write_events(&notes, list.as_ptr()) };
        // Pressure is number 128; bend 129, its high byte 64 at rest.
        assert_eq!(
            read(&sent),
            [
                (9, CC, 1),
                (10, CC, 129 + 64),
                (11, CC, 128),
                (12, POLY, 50)
            ]
        );
    }

    #[derive(Default)]
    struct Buggy;
    impl crate::plugin::Effect for Buggy {
        fn process(&mut self, planes: &mut [&mut [f32]], _: &crate::plugin::Params) {
            let n = planes[0].len();
            planes[0][n] = 1.0; // one past the end: a panic
        }
    }

    #[test]
    fn a_panicking_processor_goes_silent_instead_of_aborting_the_host() {
        let plugin = Plugin::<crate::plugin::Fx<Buggy>>::new(None).unwrap();
        unsafe {
            let mut setup = ProcessSetup {
                processMode: 0,
                symbolicSampleSize: 0,
                maxSamplesPerBlock: 64,
                sampleRate: 48_000.0,
            };
            assert_eq!(plugin.setupProcessing(&mut setup), kResultOk);
            assert_eq!(plugin.setActive(1), kResultOk);
        }
        let (mut l, mut r) = (vec![0.5f32; 64], vec![0.5f32; 64]);
        let mut channels = [l.as_mut_ptr(), r.as_mut_ptr()];
        let (mut il, mut ir) = (vec![0.5f32; 64], vec![0.5f32; 64]);
        let mut in_channels = [il.as_mut_ptr(), ir.as_mut_ptr()];
        let mut out_bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        out_bus.numChannels = 2;
        out_bus.__field0.channelBuffers32 = channels.as_mut_ptr();
        let mut in_bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        in_bus.numChannels = 2;
        in_bus.__field0.channelBuffers32 = in_channels.as_mut_ptr();
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = 64;
        data.numInputs = 1;
        data.numOutputs = 1;
        data.inputs = &mut in_bus;
        data.outputs = &mut out_bus;
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let status = unsafe { plugin.process(&mut data) };
        std::panic::set_hook(hook);
        assert_eq!(status, kResultOk);
        assert!(
            l.iter().chain(&r).all(|&s| s == 0.0),
            "silence, not garbage"
        );
        assert!(plugin.shared.panicked.load(Ordering::Relaxed));
        // Reactivating gives it another go.
        unsafe {
            plugin.setActive(0);
            plugin.setActive(1);
        }
        assert!(!plugin.shared.panicked.load(Ordering::Relaxed));
    }

    #[test]
    fn events_sort_by_frame_and_keep_their_order() {
        let mut events = [
            Event::note_on(5, 60, 1.0),
            Event::note_off(2, 60),
            Event::note_on(2, 62, 1.0),
            Event::note_off(0, 64),
        ];
        sort_by_frame(&mut events);
        assert_eq!(
            events,
            [
                Event::note_off(0, 64),
                Event::note_off(2, 60),
                Event::note_on(2, 62, 1.0),
                Event::note_on(5, 60, 1.0),
            ]
        );
    }

    #[test]
    fn state_round_trips_and_bad_bytes_are_refused() {
        let plugin = Plugin::<crate::plugin::Subtractive>::new(None).unwrap();
        plugin.store(cutoff(), 440.0);
        let bytes = plugin.state();
        let other = Plugin::<crate::plugin::Subtractive>::new(None).unwrap();
        assert!(other.load(&bytes));
        assert_eq!(other.value(cutoff()), Some(440.0));
        assert!(!other.load(b"nope"));
        assert!(!other.load(&bytes[..10]));
    }

    struct MockHandler {
        log: Mutex<Vec<(&'static str, ParamID, f64)>>,
    }

    impl Class for MockHandler {
        type Interfaces = (IComponentHandler,);
    }

    impl IComponentHandlerTrait for MockHandler {
        unsafe fn beginEdit(&self, id: ParamID) -> tresult {
            self.log.lock().unwrap().push(("begin", id, 0.0));
            kResultOk
        }
        unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
            self.log.lock().unwrap().push(("perform", id, value));
            kResultOk
        }
        unsafe fn endEdit(&self, id: ParamID) -> tresult {
            self.log.lock().unwrap().push(("end", id, 0.0));
            kResultOk
        }
        unsafe fn restartComponent(&self, _flags: int32) -> tresult {
            kResultOk
        }
    }

    struct MockView {
        _host: EditorHost,
        size: (u32, u32),
        attached: usize,
        detached: usize,
    }

    impl EditorView for MockView {
        fn size(&self) -> (u32, u32) {
            self.size
        }
        fn resizable(&self) -> bool {
            true
        }
        fn size_bounds(&self) -> ((u32, u32), (u32, u32)) {
            ((200, 120), (800, 600))
        }
        fn attach(&mut self, _parent: ParentWindow) -> Result<(), String> {
            self.attached += 1;
            Ok(())
        }
        fn detach(&mut self) {
            self.detached += 1;
        }
        fn resize(&mut self, width: u32, height: u32) {
            self.size = (width, height);
        }
    }

    #[test]
    fn plug_view_lifecycle_and_bidirectional_param_sync() {
        fn make(host: EditorHost) -> Box<dyn EditorView> {
            Box::new(MockView {
                _host: host,
                size: (420, 220),
                attached: 0,
                detached: 0,
            })
        }

        // Without an editor, createView returns null.
        let headless = Plugin::<crate::plugin::Subtractive>::new(None).unwrap();
        assert!(unsafe { headless.createView(ViewType::kEditor) }.is_null());

        // With an editor, createView returns an IPlugView.
        let plugin = Plugin::<crate::plugin::Subtractive>::new(Some(make)).unwrap();
        let handler_wrap = ComWrapper::new(MockHandler {
            log: Mutex::new(Vec::new()),
        });
        let handler_ptr = handler_wrap.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(
            unsafe { plugin.setComponentHandler(handler_ptr.as_ptr()) },
            kResultOk
        );

        // Non-editor view names are refused.
        let bad_name = c"other".as_ptr();
        assert!(unsafe { plugin.createView(bad_name) }.is_null());

        // Open, attach, resize, remove, and reopen twice.
        for _ in 0..2 {
            let raw = unsafe { plugin.createView(ViewType::kEditor) };
            assert!(!raw.is_null());
            let view = unsafe { ComPtr::from_raw(raw).unwrap() };

            #[cfg(target_os = "macos")]
            let native = kPlatformTypeNSView;
            #[cfg(target_os = "windows")]
            let native = kPlatformTypeHWND;
            #[cfg(all(unix, not(target_os = "macos")))]
            let native = kPlatformTypeX11EmbedWindowID;

            assert_eq!(unsafe { view.isPlatformTypeSupported(native) }, kResultOk);
            assert_eq!(
                unsafe { view.isPlatformTypeSupported(c"Unknown".as_ptr()) },
                kResultFalse
            );
            assert_eq!(unsafe { view.canResize() }, kResultTrue);

            let mut rect = ViewRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            assert_eq!(unsafe { view.getSize(&mut rect) }, kResultOk);
            assert_eq!((rect.right, rect.bottom), (420, 220));

            let mut constrained = ViewRect {
                left: 0,
                top: 0,
                right: 50,
                bottom: 900,
            };
            assert_eq!(
                unsafe { view.checkSizeConstraint(&mut constrained) },
                kResultOk
            );
            assert_eq!((constrained.right, constrained.bottom), (200, 600));

            let fake_parent = 0x1234usize as *mut c_void;
            assert_eq!(unsafe { view.attached(fake_parent, native) }, kResultOk);

            let mut bigger = ViewRect {
                left: 0,
                top: 0,
                right: 500,
                bottom: 300,
            };
            assert_eq!(unsafe { view.onSize(&mut bigger) }, kResultOk);
            assert_eq!(unsafe { view.getSize(&mut rect) }, kResultOk);
            assert_eq!((rect.right, rect.bottom), (500, 300));

            assert_eq!(unsafe { view.removed() }, kResultOk);
        }

        // Bidirectional parameter sync: UI -> host, then host -> UI.
        let host = EditorHost::new(Arc::clone(&plugin.shared));
        let r0 = host.revision();
        host.begin_edit(0);
        host.perform_edit(0, 880.0);
        host.end_edit(0);
        assert!(host.revision() > r0);
        assert_eq!(plugin.value(cutoff()), Some(880.0));
        let log = handler_wrap.log.lock().unwrap();
        assert_eq!(log.len(), 3);
        assert_eq!(log[0].0, "begin");
        assert_eq!(log[1].0, "perform");
        assert_eq!(log[1].1, cutoff(), "the host hears the stable id");
        assert_eq!(log[2].0, "end");
        drop(log);

        // Host -> UI: setParamNormalized updates value and bumps revision.
        let r1 = host.revision();
        assert_eq!(
            unsafe { plugin.setParamNormalized(cutoff(), 0.5) },
            kResultOk
        );
        assert!(host.revision() > r1);
        assert!((host.value(0).unwrap() - plugin.value(cutoff()).unwrap()).abs() < 1e-6);

        // Peak meter recording and atomic reset.
        plugin.shared.record_peak(0, 0.75);
        plugin.shared.record_peak(1, 0.25);
        plugin.shared.record_peak(0, 0.50);
        assert_eq!(host.take_meters(), [0.75, 0.25]);
        assert_eq!(host.take_meters(), [0.0, 0.0]);
    }
}
