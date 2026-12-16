//! A [`Processor`] as a VST3 plugin, behind the `vst3-export` feature.
//!
//! [`export_vst3!`](crate::export_vst3) is all a plugin crate writes: it
//! defines the module's entry points (`GetPluginFactory` and the platform's
//! `bundleEntry` / `ModuleEntry` / `InitDll` pairs) around [`factory`].
//! The crate is a `cdylib`; `cargo run --example bundle --features vst3`
//! in this repository lays the library out as a `.vst3` bundle.
//!
//! The plugin is one class, a *single-component* VST3 plugin: the same
//! object is the processor (`IComponent`, `IAudioProcessor`) and the
//! controller (`IEditController`), so parameters live in one place. An
//! instrument has one stereo output bus and one event input bus; an effect
//! (an [`Fx`](super::Fx), whose [`Info::kind`](super::Info::kind) is
//! [`Kind::Effect`]) has a stereo input and a stereo output bus, and
//! processes the input in place. Note on and off
//! become [`Event::NoteOn`] / [`Event::NoteOff`] and parameter changes
//! [`Event::Param`], each at its frame. Parameters are the processor's
//! [`Param`]s: their ids are the VST3 parameter ids, and VST3's normalised
//! 0..1 maps to plain units with [`Param::from_normalized`] (Hz on a log
//! scale). State is every parameter's plain value.
//!
//! The class id is derived from [`Info::id`](super::Info::id) by
//! [`class_id`], so it is stable as long as the id is. A processor's
//! [`latency`](super::Processor::latency) is the plugin's. Not yet: editors,
//! and a processor's own state beside its parameters.

// Every `unsafe fn` here is a VST3 entry point, and its body runs under
// that call's contract (valid pointers from the host, the threading rules of
// the VST 3 API), so the operations inside are not wrapped one by one.
#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::{c_char, c_void};
use std::marker::PhantomData;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use vst3::Steinberg::Vst::Event_::EventTypes_;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{uid, Class, ComPtr, ComRef, ComWrapper};

use super::param::check;
use super::{Event, Info, Kind, Param, Processor};

/// Most events (notes and parameter points) one block takes; the rest are
/// dropped rather than allocated for.
pub const EVENT_CAPACITY: usize = 1024;
const STATE_MAGIC: &[u8; 4] = b"SPB1";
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

fn sub_categories(kind: Kind) -> &'static str {
    match kind {
        Kind::Instrument => "Instrument|Synth",
        Kind::Effect => "Fx",
    }
}

/// A value as a host shows it: the number, then the unit.
fn display(param: &Param, plain: f32) -> String {
    let digits = if plain.abs() >= 100.0 {
        0
    } else if plain.abs() >= 10.0 {
        1
    } else {
        2
    };
    let label = param.unit.label();
    if label.is_empty() {
        format!("{plain:.digits$}")
    } else {
        format!("{plain:.digits$} {label}")
    }
}

/// The leading number of what a user typed (`"1200 Hz"` is 1200).
fn parse(text: &str) -> Option<f32> {
    let text = text.trim();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(text.len());
    text[..end].parse().ok()
}

struct Engine<P> {
    processor: P,
    events: Vec<Event>,
    rate: f64,
    max_frames: usize,
    active: bool,
}

/// One instance: processor and controller in one object.
struct Plugin<P: Processor> {
    engine: Mutex<Engine<P>>,
    params: &'static [Param],
    /// An effect: an audio input bus, no event bus.
    effect: bool,
    /// Every parameter's plain value (`f32` bits), by index (= id), shared
    /// by the controller side and the audio thread.
    values: Box<[AtomicU32]>,
    /// Set when `values` changed outside `process` (state loaded, the
    /// controller set a value); the next block hands them all over.
    stale: AtomicBool,
    handler: Mutex<Option<ComPtr<IComponentHandler>>>,
}

impl<P: Processor + Default + 'static> Plugin<P> {
    fn new() -> Option<Self> {
        let processor = P::default();
        let params = processor.params();
        let effect = processor.info().kind == Kind::Effect;
        check(params).ok()?;
        let values = params
            .iter()
            .map(|p| AtomicU32::new(p.default.to_bits()))
            .collect();
        Some(Self {
            engine: Mutex::new(Engine {
                processor,
                events: Vec::with_capacity(EVENT_CAPACITY),
                rate: SAMPLE_RATE,
                max_frames: MAX_FRAMES,
                active: false,
            }),
            params,
            effect,
            values,
            stale: AtomicBool::new(true),
            handler: Mutex::new(None),
        })
    }

    fn param(&self, id: ParamID) -> Option<&'static Param> {
        self.params.get(id as usize)
    }

    fn value(&self, id: ParamID) -> Option<f32> {
        self.values
            .get(id as usize)
            .map(|v| f32::from_bits(v.load(Ordering::Relaxed)))
    }

    fn store(&self, id: ParamID, plain: f32) {
        if let (Some(param), Some(cell)) = (self.param(id), self.values.get(id as usize)) {
            cell.store(param.clamp(plain).to_bits(), Ordering::Relaxed);
        }
    }

    fn state(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(8 + self.params.len() * 8);
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&(self.params.len() as u32).to_le_bytes());
        for (id, param) in (0u32..).zip(self.params) {
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes.extend_from_slice(&self.value(id).unwrap_or(param.default).to_le_bytes());
        }
        bytes
    }

    /// Loads what [`state`](Self::state) wrote; unknown ids are skipped,
    /// missing ones keep their value.
    fn load(&self, bytes: &[u8]) -> bool {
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
    );
}

impl<P: Processor + Default + 'static> IProcessContextRequirementsTrait for Plugin<P> {
    unsafe fn getProcessContextRequirements(&self) -> uint32 {
        // Nothing from the host's ProcessContext: no tempo, no position.
        0
    }
}

impl<P: Processor + Default + 'static> IPluginBaseTrait for Plugin<P> {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        if let Ok(mut handler) = self.handler.lock() {
            *handler = None;
        }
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
        int32::from((audio && output) || audio_in || events_in)
    }

    unsafe fn getBusInfo(
        &self,
        media: MediaType,
        dir: BusDirection,
        index: int32,
        bus: *mut BusInfo,
    ) -> tresult {
        if index != 0 || bus.is_null() || self.getBusCount(media, dir) == 0 {
            return kInvalidArgument;
        }
        let bus = &mut *bus;
        bus.mediaType = media;
        bus.direction = dir;
        bus.busType = BusTypes_::kMain as BusType;
        bus.flags = BusInfo_::BusFlags_::kDefaultActive as uint32;
        if media == MediaTypes_::kAudio as MediaType {
            bus.channelCount = 2;
            let name = if dir == BusDirections_::kOutput as BusDirection {
                "Output"
            } else {
                "Input"
            };
            copy_wstr(&mut bus.name, name);
        } else {
            bus.channelCount = 16;
            copy_wstr(&mut bus.name, "MIDI In");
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
            if engine
                .processor
                .activate(engine.rate as f32, engine.max_frames)
                .is_err()
            {
                return kResultFalse;
            }
            self.stale.store(true, Ordering::Release);
            engine.active = true;
        } else {
            engine.processor.reset();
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
            num_ins == 1 && !inputs.is_null() && *inputs == SpeakerArr::kStereo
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
        if (input && !self.effect) || index != 0 || arr.is_null() {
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
        self.engine
            .lock()
            .map_or(0, |engine| engine.processor.latency())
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
        if !engine.active {
            silence(data);
            return kResultOk;
        }
        if self.stale.swap(false, Ordering::Acquire) {
            for id in 0..self.params.len() as u32 {
                if let Some(value) = self.value(id) {
                    engine.processor.set_param(id, value);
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
                let frame = event.sampleOffset.max(0) as u32;
                let note = if event.r#type == EventTypes_::kNoteOnEvent as u16 {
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
                } else if event.r#type == EventTypes_::kNoteOffEvent as u16 {
                    let off = event.__field0.noteOff;
                    Event::NoteOff {
                        frame,
                        pitch: off.pitch.clamp(0, 127) as u8,
                        channel: off.channel.clamp(0, 15) as u8,
                    }
                } else {
                    continue;
                };
                engine.events.push(note);
            }
        }
        if let Some(changes) = ComRef::from_raw(data.inputParameterChanges) {
            for i in 0..changes.getParameterCount() {
                let Some(queue) = ComRef::from_raw(changes.getParameterData(i)) else {
                    continue;
                };
                let id = queue.getParameterId();
                let Some(param) = self.param(id) else {
                    continue;
                };
                for j in 0..queue.getPointCount() {
                    let (mut offset, mut normalized) = (0, 0.0);
                    if queue.getPoint(j, &mut offset, &mut normalized) != kResultOk {
                        continue;
                    }
                    let value = param.from_normalized(normalized as f32);
                    self.store(id, value);
                    if engine.events.len() < room {
                        engine.events.push(Event::Param {
                            frame: offset.max(0) as u32,
                            id,
                            value,
                        });
                    }
                }
            }
        }
        sort_by_frame(&mut engine.events);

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
        match output {
            Some([Some(left), Some(right)]) => {
                engine.processor.process(&mut [left, right], &engine.events)
            }
            Some([Some(left), None]) => engine.processor.process(&mut [left], &engine.events),
            _ => engine.processor.process(&mut [], &engine.events),
        }
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> uint32 {
        0
    }
}

/// Insertion sort, stable and allocation-free: a block's events are few
/// and nearly in order already (notes, then each parameter's points).
fn sort_by_frame(events: &mut [Event]) {
    for i in 1..events.len() {
        let mut j = i;
        while j > 0 && events[j - 1].frame() > events[j].frame() {
            events.swap(j - 1, j);
            j -= 1;
        }
    }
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
        self.params.len() as int32
    }

    unsafe fn getParameterInfo(&self, index: int32, info: *mut ParameterInfo) -> tresult {
        let (Some(param), false) = (self.params.get(index.max(0) as usize), info.is_null()) else {
            return kInvalidArgument;
        };
        if index < 0 {
            return kInvalidArgument;
        }
        let info = &mut *info;
        info.id = index as ParamID;
        copy_wstr(&mut info.title, param.name);
        copy_wstr(&mut info.shortTitle, param.name);
        copy_wstr(&mut info.units, param.unit.label());
        info.stepCount = 0;
        info.defaultNormalizedValue = f64::from(param.to_normalized(param.default));
        info.unitId = 0;
        info.flags = ParameterInfo_::ParameterFlags_::kCanAutomate as int32;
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
            &display(param, param.from_normalized(value as f32)),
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
        match parse(&text) {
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
            return kInvalidArgument;
        };
        self.store(id, param.from_normalized(value.clamp(0.0, 1.0) as f32));
        self.stale.store(true, Ordering::Release);
        kResultOk
    }

    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        let handler = ComRef::from_raw(handler).map(|h| h.to_com_ptr());
        match self.handler.lock() {
            Ok(mut slot) => {
                *slot = handler;
                kResultOk
            }
            Err(_) => kInternalError,
        }
    }

    unsafe fn createView(&self, _name: FIDString) -> *mut IPlugView {
        ptr::null_mut()
    }
}

struct Factory<P> {
    info: Info,
    cid: TUID,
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
            Plugin::<P>::new().and_then(|p| ComWrapper::new(p).to_com_ptr::<FUnknown>())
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
    let info = P::default().info();
    let factory = Factory::<P> {
        info,
        cid: tuid(info.id),
        kind: PhantomData,
    };
    match ComWrapper::new(factory).to_com_ptr::<IPluginFactory>() {
        Some(factory) => factory.into_raw() as *mut c_void,
        None => ptr::null_mut(),
    }
}

/// Makes this crate a VST3 plugin of the [`Processor`](crate::dsp::Processor)
/// `$plugin` (usually [`Poly`](crate::dsp::Poly)`<YourVoice, N>`): it
/// defines the entry points a host looks for. The crate must be a `cdylib`
/// (`[lib] crate-type = ["cdylib"]`) and use it once, at its root.
///
/// ```ignore
/// use superb::dsp::*;
/// # #[derive(Default)] struct Sub;
/// # impl Voice for Sub { fn next(&mut self, _: &Note, _: &Params) -> Option<f32> { None } }
/// export_vst3!(Poly<Sub, 8>);
/// ```
#[macro_export]
macro_rules! export_vst3 {
    ($plugin:ty) => {
        /// The module's factory; the host owns the reference it gets.
        #[unsafe(no_mangle)]
        pub extern "system" fn GetPluginFactory() -> *mut ::core::ffi::c_void {
            $crate::dsp::vst3::factory::<$plugin>()
        }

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
        assert_eq!(display(&hz, 1_200.0), "1200 Hz");
        assert_eq!(display(&hz, 25.5), "25.5 Hz");
        assert_eq!(display(&Param::new("Res", 0.0, 1.0, 0.3), 0.3), "0.30");
        assert_eq!(parse(" 1200 Hz"), Some(1_200.0));
        assert_eq!(parse("-3.5dB"), Some(-3.5));
        assert_eq!(parse("loud"), None);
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
        let plugin = Plugin::<crate::dsp::Subtractive>::new().unwrap();
        plugin.store(0, 440.0);
        let bytes = plugin.state();
        let other = Plugin::<crate::dsp::Subtractive>::new().unwrap();
        assert!(other.load(&bytes));
        assert_eq!(other.value(0), Some(440.0));
        assert!(!other.load(b"nope"));
        assert!(!other.load(&bytes[..10]));
    }
}
