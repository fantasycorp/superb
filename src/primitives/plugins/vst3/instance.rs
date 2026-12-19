//! One instance of a VST3 audio class, as a [`PluginInstance`].

// The VST3 C enums are `i32` on Windows and `u32` elsewhere, so the `as i32`
// casts below are needed everywhere but there.
#![cfg_attr(windows, allow(clippy::unnecessary_cast))]

use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use vst3::Steinberg::Vst::{
    AudioBusBuffers, AudioBusBuffers__type0, BusDirections_, BusInfo, Event, Event_::EventTypes_,
    IAudioProcessor, IAudioProcessorTrait, IComponent, IComponentHandler, IComponentTrait,
    IConnectionPoint, IConnectionPointTrait, IEditController, IEditControllerTrait, IEventList,
    IHostApplication, IParameterChanges, MediaTypes_, NoteOffEvent, NoteOnEvent, ParameterInfo,
    ParameterInfo_::ParameterFlags_, ProcessContext as Vst3Context,
    ProcessContext_::StatesAndFlags_, ProcessData, ProcessModes_, ProcessSetup,
    SymbolicSampleSizes_,
};
use vst3::Steinberg::{
    kResultOk, FIDString, FUnknown, IBStream, IPluginBaseTrait, IPluginFactory,
    IPluginFactoryTrait, TUID,
};
use vst3::{ComPtr, ComWrapper, Interface};

use super::editor::{probe_editor, Vst3Editor};
use super::host::{ComponentHandler, Edit, EventList, HostApp, MemoryStream, ParamChanges};
use super::module::{msg, utf16_to_string, Vst3Module};
use crate::primitives::buffers::PlanarBuffer;
use crate::primitives::graph::{ProcessContext, ProcessStatus};
use crate::primitives::midi::{MidiEvent, MidiMessage};
use crate::primitives::plugins::{
    AudioPortLayout, HostedEditor, ParamInfo, PluginChange, PluginControl, PluginDescriptor,
    PluginInstance, PluginRequests,
};
use crate::primitives::realtime::spsc::Consumer;
use crate::primitives::{Result, SampleRate, SuperbError};

/// Points one parameter can take in a block.
const POINTS_PER_PARAM: usize = 64;
/// Output queues beyond one per parameter (meters and such).
const EXTRA_OUTPUT_QUEUES: usize = 16;
/// Controller edits held between blocks.
const EDIT_CAPACITY: usize = 256;
/// Note events per block.
const EVENT_CAPACITY: usize = 512;
/// Changes kept for [`PluginInstance::drain_changes`].
const CHANGE_CAPACITY: usize = 1024;
/// Largest channel count of one bus.
const MAX_CHANNELS: usize = 64;
/// Start of a saved state: the processor's bytes, then the controller's.
const STATE_MAGIC: &[u8; 4] = b"SV3S";

/// What an instance and its [`Vst3Control`] both use: the component and
/// controller, and each parameter's last normalised value.
#[derive(Clone)]
struct Parts {
    component: ComPtr<IComponent>,
    controller: ComPtr<IEditController>,
    ids: Arc<[u32]>,
    /// By index in `ids`: written on whichever thread moved the parameter,
    /// read by `param_value`.
    values: Arc<[AtomicU64]>,
    name: Arc<str>,
}

impl Parts {
    fn index(&self, id: u32) -> Option<usize> {
        self.ids.iter().position(|&i| i == id)
    }

    fn not_found(id: u32) -> SuperbError {
        SuperbError::NotFound {
            kind: "param",
            id: id as u64,
        }
    }

    fn normalized(&self, index: usize) -> f64 {
        f64::from_bits(self.values[index].load(Ordering::Relaxed))
    }

    fn set_normalized(&self, index: usize, value: f64) {
        self.values[index].store(value.to_bits(), Ordering::Relaxed);
    }

    /// The plugin's plain value for a normalised one.
    fn to_plain(&self, id: u32, normalized: f64) -> f64 {
        // SAFETY: the controller is live while `self` is (the instance or
        // its control handle keeps it). VST3 calls this a main-thread
        // function; it is a pure mapping in every plugin built on the SDK,
        // and this host also calls it beside `process` (see the module docs).
        unsafe { self.controller.normalizedParamToPlain(id, normalized) }
    }

    fn param_value(&self, id: u32) -> Result<f64> {
        let index = self.index(id).ok_or_else(|| Self::not_found(id))?;
        Ok(self.to_plain(id, self.normalized(index)))
    }

    /// Tells the controller the values the processor was given, so its
    /// own state matches.
    fn sync_controller(&self) {
        for (index, &id) in self.ids.iter().enumerate() {
            let value = self.normalized(index);
            // SAFETY: main-thread calls on a live controller.
            unsafe {
                if self.controller.getParamNormalized(id) != value {
                    self.controller.setParamNormalized(id, value);
                }
            }
        }
    }

    /// Re-reads every value from the controller (after a state load).
    fn refresh_values(&self) {
        for (index, &id) in self.ids.iter().enumerate() {
            // SAFETY: a main-thread call on a live controller.
            let value = unsafe { self.controller.getParamNormalized(id) };
            self.set_normalized(index, value);
        }
    }

    fn save_state(&self) -> Result<Vec<u8>> {
        self.sync_controller();
        let component = ComWrapper::new(MemoryStream::default());
        let stream = stream_ptr(&component);
        // SAFETY: the stream outlives the call; main thread.
        let result = unsafe { self.component.getState(stream) };
        if result != kResultOk {
            return Err(msg(format!("{}: getState failed ({result})", self.name)));
        }
        let controller = ComWrapper::new(MemoryStream::default());
        // A controller with nothing to save may say so; that is not an error.
        // SAFETY: as above.
        let _ = unsafe { self.controller.getState(stream_ptr(&controller)) };
        Ok(encode_state(&component.bytes(), &controller.bytes()))
    }

    fn load_state(&self, bytes: &[u8]) -> Result<()> {
        let (component, controller) = decode_state(bytes);
        let stream = ComWrapper::new(MemoryStream::from_bytes(component));
        // SAFETY: the stream outlives the call; main thread.
        let result = unsafe { self.component.setState(stream_ptr(&stream)) };
        if result != kResultOk {
            return Err(msg(format!(
                "{}: setState refused the state ({result})",
                self.name
            )));
        }
        // VST3 hands the processor's state to the controller too, so its
        // parameters follow.
        let again = ComWrapper::new(MemoryStream::from_bytes(component));
        // SAFETY: as above.
        let _ = unsafe { self.controller.setComponentState(stream_ptr(&again)) };
        if !controller.is_empty() {
            let own = ComWrapper::new(MemoryStream::from_bytes(controller));
            // SAFETY: as above.
            let _ = unsafe { self.controller.setState(stream_ptr(&own)) };
        }
        self.refresh_values();
        Ok(())
    }
}

/// The `IBStream` of a stream object, borrowed.
fn stream_ptr(stream: &ComWrapper<MemoryStream>) -> *mut IBStream {
    stream
        .as_com_ref::<IBStream>()
        .map_or(ptr::null_mut(), |r| r.as_ptr())
}

/// `SV3S`, then the processor's and the controller's bytes, each after its
/// length as a little-endian `u64`.
fn encode_state(component: &[u8], controller: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + component.len() + controller.len());
    out.extend_from_slice(STATE_MAGIC);
    for part in [component, controller] {
        out.extend_from_slice(&(part.len() as u64).to_le_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// The two parts of [`encode_state`]'s form. Bytes in any other form are
/// taken as the processor's state alone (state saved by another host).
fn decode_state(bytes: &[u8]) -> (&[u8], &[u8]) {
    fn split(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
        let len = u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?);
        let len = usize::try_from(len).ok()?;
        let rest = &bytes[8..];
        (rest.len() >= len).then(|| rest.split_at(len))
    }
    let parsed = bytes.strip_prefix(STATE_MAGIC.as_slice()).and_then(|rest| {
        let (component, rest) = split(rest)?;
        let (controller, rest) = split(rest)?;
        rest.is_empty().then_some((component, controller))
    });
    parsed.unwrap_or((bytes, &[]))
}

/// Makes an object of class `cid` with interface `I`.
///
/// # Safety
/// `factory` is live.
unsafe fn create_instance<I: Interface>(
    factory: &ComPtr<IPluginFactory>,
    cid: &TUID,
) -> Option<ComPtr<I>> {
    let mut obj = ptr::null_mut();
    // SAFETY: both ids are 16-byte arrays that outlive the call; `obj` is
    // an out-pointer on the stack.
    let result =
        unsafe { factory.createInstance(cid.as_ptr(), I::IID.as_ptr() as FIDString, &mut obj) };
    if result != kResultOk {
        return None;
    }
    // SAFETY: on success `obj` holds a reference to an `I` that is ours.
    unsafe { ComPtr::from_raw(obj as *mut I) }
}

/// The objects of one instance, torn down in VST3's order when dropped:
/// handler unset, connection points disconnected, controller and
/// component terminated.
struct Objects {
    component: ComPtr<IComponent>,
    controller: Option<ComPtr<IEditController>>,
    /// The controller is its own object (initialised and terminated apart).
    separate: bool,
    connection: Option<(ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>)>,
}

impl Drop for Objects {
    fn drop(&mut self) {
        // SAFETY: every object here was initialised and is terminated
        // once, here; main thread.
        unsafe {
            if let Some(controller) = &self.controller {
                controller.setComponentHandler(ptr::null_mut());
            }
            if let Some((component, controller)) = &self.connection {
                component.disconnect(controller.as_ptr());
                controller.disconnect(component.as_ptr());
            }
            if self.separate {
                if let Some(controller) = &self.controller {
                    controller.terminate();
                }
            }
            self.component.terminate();
        }
    }
}

/// Channel counts of a component's audio buses in one direction.
///
/// # Safety
/// `component` is live and initialised.
unsafe fn bus_channels(component: &ComPtr<IComponent>, direction: i32) -> Vec<usize> {
    let audio = MediaTypes_::kAudio as i32;
    // SAFETY: the caller's contract.
    let count = unsafe { component.getBusCount(audio, direction) }.max(0);
    (0..count)
        .map(|index| {
            // SAFETY: a zeroed C struct is a valid out-parameter.
            let mut info: BusInfo = unsafe { std::mem::zeroed() };
            // SAFETY: the caller's contract.
            if unsafe { component.getBusInfo(audio, direction, index, &mut info) } == kResultOk {
                (info.channelCount.max(0) as usize).min(MAX_CHANNELS)
            } else {
                0
            }
        })
        .collect()
}

/// A VST3 audio effect instance. Made by [`Vst3Module::instantiate`] or
/// [`super::load_class`].
///
/// Parameters are in the plugin's plain units: [`ParamInfo`]'s range and
/// default, [`param_value`](PluginInstance::param_value) and the values
/// [`set_param`](PluginInstance::set_param) takes are converted with the
/// controller's `normalizedParamToPlain` / `plainParamToNormalized`.
/// State is the processor's `getState` bytes and the controller's, in one
/// blob; loading it gives the processor's bytes to the controller too
/// (`setComponentState`). `activate` allocates every table `process`
/// uses; `process` never allocates.
pub struct Vst3Plugin {
    // Field order matters for `Drop`: the objects are torn down before the
    // host objects they may still point at, and the module, whose library
    // must stay mapped, goes last.
    /// Held for its `Drop`, which tears the plugin down.
    #[allow(dead_code)]
    objects: Objects,
    parts: Parts,
    processor: ComPtr<IAudioProcessor>,
    handler: ComWrapper<ComponentHandler>,
    /// Never read by the host itself: handed to `initialize`.
    #[allow(dead_code)]
    host: ComWrapper<HostApp>,
    edits: Consumer<Edit>,
    descriptor: PluginDescriptor,
    params: Vec<ParamInfo>,
    ports: AudioPortLayout,
    in_bus_channels: Vec<usize>,
    out_bus_channels: Vec<usize>,
    has_event_input: bool,
    active: bool,
    processing: bool,
    max_frames: usize,
    /// Parameter changes were queued while inactive: the controller has
    /// them, the processor not yet (see `flush_params`).
    pending: bool,
    latency: usize,
    in_changes: ComWrapper<ParamChanges>,
    out_changes: ComWrapper<ParamChanges>,
    in_events: ComWrapper<EventList>,
    out_events: ComWrapper<EventList>,
    in_buses: Vec<AudioBusBuffers>,
    out_buses: Vec<AudioBusBuffers>,
    in_ptrs: Vec<*mut f32>,
    out_ptrs: Vec<*mut f32>,
    /// What an input channel with no signal reads.
    silence: Vec<f32>,
    /// Where an output channel nobody listens to writes.
    spill: Vec<f32>,
    transport: Vst3Context,
    continuous: i64,
    changes: Vec<PluginChange>,
    process_errors: usize,
    /// `true` until the instance is torn down; [`Vst3Control`] holds the
    /// lock for the length of a call.
    alive: Arc<Mutex<bool>>,
    module: Arc<Vst3Module>,
}

// SAFETY: a VST3 instance is driven from one main thread and one audio
// thread. `Vst3Plugin` is moved whole between the thread that makes it and
// the thread that processes it, never shared; its raw pointers point into
// its own buffers or the caller's, only for the length of a `process` call.
unsafe impl Send for Vst3Plugin {}

impl Vst3Plugin {
    /// Creates, initialises and connects the processor and controller of
    /// class `cid`.
    pub(crate) fn create(
        module: Arc<Vst3Module>,
        cid: TUID,
        descriptor: PluginDescriptor,
    ) -> Result<Self> {
        let name = descriptor.name.clone();
        let fail = |what: &str| msg(format!("{name}: {what}"));
        let host = ComWrapper::new(HostApp);
        let context = host
            .as_com_ref::<IHostApplication>()
            .map_or(ptr::null_mut(), |r| r.as_ptr() as *mut FUnknown);
        let factory = module.factory();
        // SAFETY: the factory lives as long as `module`.
        let component = unsafe { create_instance::<IComponent>(factory, &cid) }
            .ok_or_else(|| fail("the factory made no component"))?;
        // SAFETY: the first call on a new component, main thread; the host
        // object outlives it (it is kept in the instance).
        if unsafe { component.initialize(context) } != kResultOk {
            return Err(fail("initialize failed"));
        }
        let mut objects = Objects {
            component: component.clone(),
            controller: None,
            separate: false,
            connection: None,
        };
        let processor = component
            .cast::<IAudioProcessor>()
            .ok_or_else(|| fail("the component is not an audio processor"))?;
        let controller = match component.cast::<IEditController>() {
            Some(controller) => controller,
            None => {
                let mut controller_cid: TUID = [0; 16];
                // SAFETY: an out-parameter on the stack; live component.
                if unsafe { component.getControllerClassId(&mut controller_cid) } != kResultOk {
                    return Err(fail("no edit controller (needed for its parameters)"));
                }
                // SAFETY: as above, for the controller class.
                let controller =
                    unsafe { create_instance::<IEditController>(factory, &controller_cid) }
                        .ok_or_else(|| fail("the factory made no edit controller"))?;
                // SAFETY: the first call on the new controller.
                if unsafe { controller.initialize(context) } != kResultOk {
                    return Err(fail("the controller's initialize failed"));
                }
                objects.separate = true;
                controller
            }
        };
        objects.controller = Some(controller.clone());
        if objects.separate {
            if let (Some(a), Some(b)) = (
                component.cast::<IConnectionPoint>(),
                controller.cast::<IConnectionPoint>(),
            ) {
                // SAFETY: both objects are live and initialised.
                unsafe {
                    a.connect(b.as_ptr());
                    b.connect(a.as_ptr());
                }
                objects.connection = Some((a, b));
            }
        }
        // The controller starts from the processor's state.
        let state = ComWrapper::new(MemoryStream::default());
        // SAFETY: live objects; the streams outlive the calls.
        if unsafe { component.getState(stream_ptr(&state)) } == kResultOk {
            let copy = ComWrapper::new(MemoryStream::from_bytes(&state.bytes()));
            // SAFETY: as above.
            let _ = unsafe { controller.setComponentState(stream_ptr(&copy)) };
        }
        let (handler, edits) = ComponentHandler::new(EDIT_CAPACITY);
        let handler = ComWrapper::new(handler);
        let handler_ptr = handler
            .as_com_ref::<IComponentHandler>()
            .map_or(ptr::null_mut(), |r| r.as_ptr());
        // SAFETY: the handler lives in the instance and is unset before
        // the controller is terminated (`Objects::drop`).
        unsafe { controller.setComponentHandler(handler_ptr) };

        let input = BusDirections_::kInput as i32;
        let output = BusDirections_::kOutput as i32;
        // SAFETY: live, initialised component.
        let (in_bus_channels, out_bus_channels) = unsafe {
            (
                bus_channels(&component, input),
                bus_channels(&component, output),
            )
        };
        let audio = MediaTypes_::kAudio as i32;
        let event = MediaTypes_::kEvent as i32;
        // SAFETY: bus activation is a main-thread call on an inactive
        // component. Only the main buses are switched on in this step.
        let has_event_input = unsafe {
            if !in_bus_channels.is_empty() {
                component.activateBus(audio, input, 0, 1);
            }
            if !out_bus_channels.is_empty() {
                component.activateBus(audio, output, 0, 1);
            }
            let events = component.getBusCount(event, input) > 0;
            if events {
                component.activateBus(event, input, 0, 1);
            }
            events
        };
        let ports = AudioPortLayout {
            inputs: in_bus_channels.first().copied().unwrap_or(0),
            outputs: out_bus_channels.first().copied().unwrap_or(0),
        };

        let mut params = Vec::new();
        let mut values = Vec::new();
        // SAFETY: main-thread calls on a live controller; `info` is a
        // zeroed C struct used as an out-parameter.
        unsafe {
            for index in 0..controller.getParameterCount() {
                let mut info: ParameterInfo = std::mem::zeroed();
                if controller.getParameterInfo(index, &mut info) != kResultOk {
                    continue;
                }
                let id = info.id;
                let plain = |n: f64| controller.normalizedParamToPlain(id, n);
                let flags = info.flags;
                let flag = |f: u32| flags & f as i32 != 0;
                params.push(ParamInfo {
                    id: id.into(),
                    name: utf16_to_string(&info.title),
                    module: String::new(),
                    min: plain(0.0),
                    max: plain(1.0),
                    default: plain(info.defaultNormalizedValue),
                    automatable: flag(ParameterFlags_::kCanAutomate as u32),
                    stepped: info.stepCount > 0,
                    hidden: flag(ParameterFlags_::kIsHidden as u32),
                    readonly: flag(ParameterFlags_::kIsReadOnly as u32),
                    bypass: flag(ParameterFlags_::kIsBypass as u32),
                });
                values.push(AtomicU64::new(controller.getParamNormalized(id).to_bits()));
            }
        }
        let parts = Parts {
            component,
            controller,
            ids: params.iter().map(|p| p.id.raw()).collect(),
            values: values.into(),
            name: name.as_str().into(),
        };
        Ok(Self {
            objects,
            parts,
            processor,
            handler,
            host,
            edits,
            descriptor,
            ports,
            in_bus_channels,
            out_bus_channels,
            has_event_input,
            active: false,
            processing: false,
            max_frames: 0,
            pending: false,
            latency: 0,
            in_changes: ComWrapper::new(ParamChanges::new(params.len().max(1), POINTS_PER_PARAM)),
            out_changes: ComWrapper::new(ParamChanges::new(
                params.len() + EXTRA_OUTPUT_QUEUES,
                POINTS_PER_PARAM,
            )),
            params,
            in_events: ComWrapper::new(EventList::new(EVENT_CAPACITY)),
            out_events: ComWrapper::new(EventList::new(EVENT_CAPACITY)),
            in_buses: Vec::new(),
            out_buses: Vec::new(),
            in_ptrs: Vec::new(),
            out_ptrs: Vec::new(),
            silence: Vec::new(),
            spill: Vec::new(),
            // SAFETY: an all-zero ProcessContext is valid (no flags set).
            transport: unsafe { std::mem::zeroed() },
            continuous: 0,
            changes: Vec::with_capacity(CHANGE_CAPACITY),
            process_errors: 0,
            alive: Arc::new(Mutex::new(true)),
            module,
        })
    }

    /// The module this instance came from.
    pub fn module(&self) -> &Arc<Vst3Module> {
        &self.module
    }

    /// The `IComponentHandler::restartComponent` flags the plugin raised
    /// since the last call (VST3 `RestartFlags` bits, e.g. `8` for a
    /// latency change), cleared on read. The same flags reach
    /// [`PluginControl::take_requests`] of the instance's control handle;
    /// whichever reads first takes them. In a session, `plugin::service`
    /// acts on them.
    pub fn take_restart_flags(&self) -> i32 {
        self.handler.take_restart()
    }

    /// Raises `flags` as the plugin's controller would.
    #[cfg(test)]
    pub(crate) fn raise_restart_for_test(&self, flags: i32) {
        use vst3::Steinberg::Vst::{IComponentHandler, IComponentHandlerTrait};
        let handler = self.handler.as_com_ref::<IComponentHandler>().unwrap();
        // SAFETY: a live handler.
        unsafe { handler.restartComponent(flags) };
    }

    /// Controller edits lost because the queue between the controller and
    /// the audio thread was full.
    pub fn edits_dropped(&self) -> usize {
        self.handler.dropped()
    }

    /// Number of `process` calls the plugin failed.
    pub fn process_errors(&self) -> usize {
        self.process_errors
    }

    fn push_change(&mut self, change: PluginChange) {
        if self.changes.len() < self.changes.capacity() {
            self.changes.push(change);
        }
    }

    /// Moves the controller's edits onto the processor's next block and
    /// into the changes the host hears of. Never allocates.
    fn take_edits(&mut self) {
        while let Some(edit) = self.edits.pop() {
            let change = match edit {
                Edit::Begin(id) => PluginChange::Touched { id: id.into() },
                Edit::End(id) => PluginChange::Released { id: id.into() },
                Edit::Perform(id, value) => {
                    if let Some(index) = self.parts.index(id) {
                        self.parts.set_normalized(index, value);
                        self.in_changes.add(id, 0, value);
                    }
                    PluginChange::Value {
                        id: id.into(),
                        value: self.parts.to_plain(id, value),
                    }
                }
            };
            self.push_change(change);
        }
    }

    /// Hands the parameter changes queued while inactive to the processor
    /// with a block of no samples (the VST3 way to flush parameters), so a
    /// save before the first real block holds them: activates, flushes,
    /// and deactivates again. A plugin that will not activate keeps them
    /// queued for its first block.
    fn flush_params(&mut self) {
        let frames = if self.max_frames > 0 {
            self.max_frames
        } else {
            512
        };
        if PluginInstance::activate(self, SampleRate::HZ_48K, frames).is_err() {
            return;
        }
        // SAFETY: the first call after `setActive(1)`, on the main thread
        // (nothing else runs the processor while it is inactive).
        unsafe { self.processor.setProcessing(1) };
        self.processing = true;
        let in_changes = self
            .in_changes
            .as_com_ref::<IParameterChanges>()
            .map_or(ptr::null_mut(), |r| r.as_ptr());
        let mut data = ProcessData {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            numSamples: 0,
            numInputs: 0,
            numOutputs: 0,
            inputs: ptr::null_mut(),
            outputs: ptr::null_mut(),
            inputParameterChanges: in_changes,
            outputParameterChanges: ptr::null_mut(),
            inputEvents: ptr::null_mut(),
            outputEvents: ptr::null_mut(),
            processContext: &mut self.transport,
        };
        // SAFETY: a zero-sample block with no buses; the change list lives
        // in this instance and outlives the call.
        unsafe { self.processor.process(&mut data) };
        self.in_changes.clear();
        self.pending = false;
        PluginInstance::deactivate(self);
    }

    fn stop_processing(&mut self) {
        if self.processing {
            // SAFETY: balancing `setProcessing(1)` on an active processor.
            unsafe { self.processor.setProcessing(0) };
            self.processing = false;
        }
    }

    /// Lays out the bus tables for blocks of up to `max_frames`: every
    /// channel starts on the silent (input) or spill (output) buffer.
    fn build_tables(&mut self, max_frames: usize) {
        self.silence = vec![0.0; max_frames];
        self.spill = vec![0.0; max_frames];
        let silent = self.silence.as_mut_ptr();
        let spill = self.spill.as_mut_ptr();
        self.in_ptrs = vec![silent; self.in_bus_channels.iter().sum()];
        self.out_ptrs = vec![spill; self.out_bus_channels.iter().sum()];
        fn buses(counts: &[usize], ptrs: &mut [*mut f32]) -> Vec<AudioBusBuffers> {
            let mut at = 0;
            counts
                .iter()
                .map(|&n| {
                    let bus = AudioBusBuffers {
                        numChannels: n as i32,
                        silenceFlags: 0,
                        __field0: AudioBusBuffers__type0 {
                            // SAFETY: `at + n` never passes the table's
                            // length (it is the sum of the counts).
                            channelBuffers32: unsafe { ptrs.as_mut_ptr().add(at) },
                        },
                    };
                    at += n;
                    bus
                })
                .collect()
        }
        self.in_buses = buses(&self.in_bus_channels, &mut self.in_ptrs);
        self.out_buses = buses(&self.out_bus_channels, &mut self.out_ptrs);
    }

    fn fill_transport(&mut self, ctx: &ProcessContext<'_>) {
        let time = &ctx.time;
        let mut state = StatesAndFlags_::kTempoValid
            | StatesAndFlags_::kTimeSigValid
            | StatesAndFlags_::kProjectTimeMusicValid
            | StatesAndFlags_::kBarPositionValid
            | StatesAndFlags_::kContTimeValid;
        if time.rolling {
            state |= StatesAndFlags_::kPlaying;
        }
        let t = &mut self.transport;
        // The flags are `c_uint` on most platforms and `c_int` on Windows.
        #[allow(clippy::unnecessary_cast)]
        {
            t.state = state as u32;
        }
        t.sampleRate = ctx.sample_rate.as_f64();
        t.projectTimeSamples = time.start.samples();
        t.continousTimeSamples = self.continuous;
        t.projectTimeMusic = time.beat_start.beats();
        t.barPositionMusic = time.bar_start.beats();
        t.tempo = time.bpm;
        t.timeSigNumerator = time.signature.numerator() as i32;
        t.timeSigDenominator = time.signature.denominator() as i32;
    }
}

/// A note on or off as a VST3 event on the first event bus.
fn note_event(ev: &MidiEvent) -> Option<Event> {
    // SAFETY: `Event` is plain C data; all-zero is a valid value.
    let mut event: Event = unsafe { std::mem::zeroed() };
    event.sampleOffset = ev.frame.min(i32::MAX as u32) as i32;
    match ev.message {
        MidiMessage::NoteOn {
            channel,
            note,
            velocity,
        } => {
            event.r#type = EventTypes_::kNoteOnEvent as u16;
            event.__field0.noteOn = NoteOnEvent {
                channel: channel.index() as i16,
                pitch: note as i16,
                tuning: 0.0,
                velocity: velocity as f32 / 127.0,
                length: 0,
                noteId: -1,
            };
        }
        MidiMessage::NoteOff {
            channel,
            note,
            velocity,
        } => {
            event.r#type = EventTypes_::kNoteOffEvent as u16;
            event.__field0.noteOff = NoteOffEvent {
                channel: channel.index() as i16,
                pitch: note as i16,
                velocity: velocity as f32 / 127.0,
                noteId: -1,
                tuning: 0.0,
            };
        }
        _ => return None,
    }
    Some(event)
}

impl PluginInstance for Vst3Plugin {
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
        self.parts.param_value(id)
    }

    fn set_param(&mut self, id: u32, value: f64) -> Result<()> {
        self.set_param_at(id, value, 0)
    }

    fn set_param_at(&mut self, id: u32, value: f64, frame: u32) -> Result<()> {
        let index = self.parts.index(id).ok_or_else(|| Parts::not_found(id))?;
        // SAFETY: a live controller; see `Parts::to_plain` on the thread.
        let normalized =
            unsafe { self.parts.controller.plainParamToNormalized(id, value) }.clamp(0.0, 1.0);
        self.parts.set_normalized(index, normalized);
        if !self.active {
            // Inactive means main thread: the controller follows at once,
            // the processor at its first block (or at a save, which
            // flushes it first).
            // SAFETY: a main-thread call on a live controller.
            unsafe { self.parts.controller.setParamNormalized(id, normalized) };
            self.pending = true;
        }
        let offset = if self.active {
            frame.min(i32::MAX as u32) as i32
        } else {
            0
        };
        if !self.in_changes.add(id, offset, normalized) {
            return Err(SuperbError::CapacityExceeded {
                what: "VST3 parameter queue",
                capacity: POINTS_PER_PARAM,
            });
        }
        Ok(())
    }

    fn drain_changes(&mut self, sink: &mut dyn FnMut(PluginChange)) {
        self.take_edits();
        for change in self.changes.drain(..) {
            sink(change);
        }
    }

    fn activate(&mut self, sample_rate: SampleRate, max_frames: usize) -> Result<()> {
        if self.active {
            self.deactivate();
        }
        if max_frames == 0 || max_frames > i32::MAX as usize {
            return Err(SuperbError::InvalidArgument { what: "max_frames" });
        }
        let name = self.descriptor.name.clone();
        let sample32 = SymbolicSampleSizes_::kSample32 as i32;
        // SAFETY: main-thread setup calls on an inactive processor.
        unsafe {
            if self.processor.canProcessSampleSize(sample32) != kResultOk {
                return Err(msg(format!("{name}: cannot process 32-bit float audio")));
            }
            let mut setup = ProcessSetup {
                processMode: ProcessModes_::kRealtime as i32,
                symbolicSampleSize: sample32,
                maxSamplesPerBlock: max_frames as i32,
                sampleRate: sample_rate.as_f64(),
            };
            if self.processor.setupProcessing(&mut setup) != kResultOk {
                return Err(msg(format!("{name}: setupProcessing failed")));
            }
        }
        self.build_tables(max_frames);
        // SAFETY: after setupProcessing, on the main thread.
        if unsafe { self.parts.component.setActive(1) } != kResultOk {
            return Err(msg(format!("{name}: setActive failed")));
        }
        // SAFETY: valid once active.
        self.latency = unsafe { self.processor.getLatencySamples() } as usize;
        self.max_frames = max_frames;
        self.continuous = 0;
        self.active = true;
        Ok(())
    }

    fn deactivate(&mut self) {
        if !self.active {
            return;
        }
        self.stop_processing();
        // SAFETY: balancing a successful `setActive(1)`.
        unsafe { self.parts.component.setActive(0) };
        self.active = false;
        self.in_events.clear();
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn reset(&mut self) {
        // VST3 has no reset call; switching processing off and on is how a
        // host tells a plugin to clear its tails.
        if self.processing {
            // SAFETY: audio-thread calls on an active processor.
            unsafe {
                self.processor.setProcessing(0);
                self.processor.setProcessing(1);
            }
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
        let frames = ctx.frames.min(self.max_frames);
        if frames == 0 {
            return ProcessStatus::Silent;
        }
        if !self.processing {
            // SAFETY: the first audio-thread call after `setActive(1)`.
            // Plugins may answer kNotImplemented; either way they process.
            unsafe { self.processor.setProcessing(1) };
            self.processing = true;
        }
        self.take_edits();
        if self.has_event_input {
            for ev in ctx.midi.iter() {
                if let Some(event) = note_event(ev) {
                    if !self.in_events.push(event) {
                        break;
                    }
                }
            }
        }
        let last = frames as i32 - 1;
        self.in_changes.clamp_offsets(last);
        self.in_events.clamp_offsets(last);

        // The main buses point at the caller's planes; the rest stay on
        // the silent and spill buffers set up in `activate`.
        if let Some(&channels) = self.in_bus_channels.first() {
            for ch in 0..channels {
                self.in_ptrs[ch] = if ch < input.channels() {
                    input.channel(ch).as_ptr() as *mut f32
                } else {
                    self.silence.as_mut_ptr()
                };
            }
            self.in_buses[0].silenceFlags = if ctx.input_is_silent && channels > 0 {
                u64::MAX >> (64 - channels)
            } else {
                0
            };
        }
        if let Some(&channels) = self.out_bus_channels.first() {
            let spill = self.spill.as_mut_ptr();
            for ptr in self.out_ptrs.iter_mut().take(channels) {
                *ptr = spill;
            }
            for (ch, plane) in output.planes_mut().take(channels).enumerate() {
                self.out_ptrs[ch] = plane.as_mut_ptr();
            }
        }
        self.fill_transport(ctx);
        let in_changes = self
            .in_changes
            .as_com_ref::<IParameterChanges>()
            .map_or(ptr::null_mut(), |r| r.as_ptr());
        let out_changes = self
            .out_changes
            .as_com_ref::<IParameterChanges>()
            .map_or(ptr::null_mut(), |r| r.as_ptr());
        let in_events = if self.has_event_input {
            self.in_events
                .as_com_ref::<IEventList>()
                .map_or(ptr::null_mut(), |r| r.as_ptr())
        } else {
            ptr::null_mut()
        };
        let out_events = self
            .out_events
            .as_com_ref::<IEventList>()
            .map_or(ptr::null_mut(), |r| r.as_ptr());
        let mut data = ProcessData {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            numSamples: frames as i32,
            numInputs: self.in_buses.len() as i32,
            numOutputs: self.out_buses.len() as i32,
            inputs: if self.in_buses.is_empty() {
                ptr::null_mut()
            } else {
                self.in_buses.as_mut_ptr()
            },
            outputs: if self.out_buses.is_empty() {
                ptr::null_mut()
            } else {
                self.out_buses.as_mut_ptr()
            },
            inputParameterChanges: in_changes,
            outputParameterChanges: out_changes,
            inputEvents: in_events,
            outputEvents: out_events,
            processContext: &mut self.transport,
        };
        // SAFETY: every pointer in `data` refers to this instance's tables
        // and lists or to the caller's planes, all of which outlive the
        // call; the tables were sized in `activate` and do not move, and
        // `frames` is at most the block size given to `setupProcessing`.
        let result = unsafe { self.processor.process(&mut data) };
        self.in_changes.clear();
        self.pending = false;
        self.in_events.clear();
        self.out_events.clear();
        let parts = &self.parts;
        let changes = &mut self.changes;
        self.out_changes.for_each_last(|id, value| {
            if let Some(index) = parts.index(id) {
                parts.set_normalized(index, value);
            }
            if changes.len() < changes.capacity() {
                changes.push(PluginChange::Value {
                    id: id.into(),
                    value: parts.to_plain(id, value),
                });
            }
        });
        self.out_changes.clear();
        self.continuous += frames as i64;
        if result == kResultOk {
            ProcessStatus::Normal
        } else {
            self.process_errors += 1;
            ProcessStatus::Silent
        }
    }

    fn latency_frames(&self) -> usize {
        self.latency
    }

    fn save_state(&mut self) -> Result<Vec<u8>> {
        if self.pending && !self.active {
            self.flush_params();
        }
        self.parts.save_state()
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<()> {
        self.parts.load_state(bytes)
    }

    fn control(&self) -> Option<Box<dyn PluginControl>> {
        Some(Box::new(Vst3Control {
            parts: self.parts.clone(),
            restart: self.handler.restart_flags(),
            alive: Arc::clone(&self.alive),
            _module: Arc::clone(&self.module),
        }))
    }

    fn has_editor(&self) -> bool {
        probe_editor(&self.parts.controller)
    }

    fn create_editor(&self) -> Result<Box<dyn HostedEditor>> {
        Ok(Box::new(Vst3Editor::create(
            &self.parts.controller,
            Arc::clone(&self.alive),
            Arc::clone(&self.parts.name),
            Arc::clone(&self.module),
        )?))
    }
}

impl Drop for Vst3Plugin {
    fn drop(&mut self) {
        // Wait out any call a `Vst3Control` is in, and stop later ones.
        let gate = Arc::clone(&self.alive);
        let mut alive = gate.lock().unwrap_or_else(|e| e.into_inner());
        *alive = false;
        self.deactivate();
        // `objects` tears the plugin down as the fields drop.
    }
}

impl core::fmt::Debug for Vst3Plugin {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Vst3Plugin")
            .field("id", &self.descriptor.id)
            .field("ports", &self.ports)
            .field("params", &self.params.len())
            .field("active", &self.active)
            .field("latency", &self.latency)
            .finish()
    }
}

/// The main-thread side of a [`Vst3Plugin`] that is processing on the audio
/// thread. Made by [`PluginInstance::control`].
///
/// Reads parameters (plain units) and saves and loads state while the
/// instance processes, as VST3 hosts do from their main thread. Every call
/// fails once the instance has been dropped.
pub struct Vst3Control {
    parts: Parts,
    /// The `restartComponent` flags raised and not yet handed out.
    restart: Arc<AtomicI32>,
    alive: Arc<Mutex<bool>>,
    /// Keeps the library mapped for as long as the handle exists.
    _module: Arc<Vst3Module>,
}

impl Vst3Control {
    /// Runs `call` with the instance kept alive, or fails if it is gone.
    fn with_plugin<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        let alive = self
            .alive
            .lock()
            .map_err(|_| msg("a plugin call panicked earlier"))?;
        if !*alive {
            return Err(SuperbError::InvalidState {
                why: "the plugin instance has been dropped",
            });
        }
        call()
    }
}

impl PluginControl for Vst3Control {
    fn param_value(&self, id: u32) -> Result<f64> {
        self.with_plugin(|| self.parts.param_value(id))
    }

    fn save_state(&self) -> Result<Vec<u8>> {
        self.with_plugin(|| self.parts.save_state())
    }

    fn load_state(&self, bytes: &[u8]) -> Result<()> {
        self.with_plugin(|| self.parts.load_state(bytes))
    }

    fn take_requests(&self) -> PluginRequests {
        requests_of(self.restart.swap(0, Ordering::AcqRel))
    }

    fn has_editor(&self) -> bool {
        self.with_plugin(|| Ok(probe_editor(&self.parts.controller)))
            .unwrap_or(false)
    }

    fn create_editor(&self) -> Result<Box<dyn HostedEditor>> {
        self.with_plugin(|| {
            let ed = Vst3Editor::create(
                &self.parts.controller,
                Arc::clone(&self.alive),
                Arc::clone(&self.parts.name),
                Arc::clone(&self._module),
            )?;
            Ok(Box::new(ed) as Box<dyn HostedEditor>)
        })
    }
}

/// `restartComponent` flags as the session's requests: anything that
/// changes the channels, latency or parameter list reloads the plugin; a
/// change of values only reads them again. The rest (MIDI CC mapping,
/// note expression, key switches, bus titles) has nothing in the host
/// to act on.
pub(crate) fn requests_of(flags: i32) -> PluginRequests {
    use vst3::Steinberg::Vst::RestartFlags_ as F;
    let reload = F::kReloadComponent
        | F::kIoChanged
        | F::kLatencyChanged
        | F::kParamTitlesChanged
        | F::kParamIDMappingChanged;
    PluginRequests {
        reload: flags & reload != 0,
        values: flags & F::kParamValuesChanged != 0,
    }
}

impl core::fmt::Debug for Vst3Control {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Vst3Control")
            .field("name", &self.parts.name)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_blobs_hold_both_parts_and_accept_bare_bytes() {
        let blob = encode_state(b"proc", b"ctl");
        assert_eq!(decode_state(&blob), (&b"proc"[..], &b"ctl"[..]));
        assert_eq!(decode_state(&encode_state(b"", b"")), (&b""[..], &b""[..]));
        // State from another host is the processor's bytes alone.
        assert_eq!(decode_state(b"raw bytes"), (&b"raw bytes"[..], &b""[..]));
        let mut cut = blob.clone();
        cut.pop();
        assert_eq!(decode_state(&cut), (&cut[..], &b""[..]));
    }
}
