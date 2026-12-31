//! A VST3 effect written for Superb's own tests: a stereo gain with one
//! parameter, a fixed latency and a few bytes of state, split into a
//! processor class and a controller class as most VST3 plugins are.
//!
//! The tests build it (`harness.rs` beside this crate), put the library in a
//! `.vst3` bundle and host it through `superb::daw::primitives::plugins::vst3`.
//! It is test code, not an example of how to write a plugin.

#![allow(non_snake_case)]

use std::ffi::{c_char, c_void};
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{uid, Class, ComPtr, ComRef, ComWrapper};

/// The processor class: "SUPB" "VT3G" "AIN1" 1.
pub const COMPONENT_CID: TUID = uid(0x5355_5042, 0x5654_3347, 0x4149_4E31, 0x0000_0001);
/// The controller class.
pub const CONTROLLER_CID: TUID = uid(0x5355_5042, 0x5654_3347, 0x4149_4E31, 0x0000_0002);
/// The one parameter.
const GAIN: ParamID = 0;
/// Its default, normalised. The plain value is twice the normalised one.
const DEFAULT_GAIN: f64 = 0.5;
/// What the plugin reports; it does not actually delay.
const LATENCY: u32 = 32;
/// Most parameter points read per block.
const MAX_POINTS: usize = 64;
const STATE_MAGIC: &[u8; 4] = b"SGN1";
const VENDOR: &str = "Superb";

fn to_plain(normalized: f64) -> f64 {
    normalized.clamp(0.0, 1.0) * 2.0
}

fn to_normalized(plain: f64) -> f64 {
    (plain / 2.0).clamp(0.0, 1.0)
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

fn load(cell: &AtomicU64) -> f64 {
    f64::from_bits(cell.load(Ordering::Relaxed))
}

fn store(cell: &AtomicU64, value: f64) {
    cell.store(value.to_bits(), Ordering::Relaxed);
}

/// Reads the processor's state: the magic and the gain, normalised.
unsafe fn read_state(stream: *mut IBStream) -> Option<f64> {
    let stream = ComRef::from_raw(stream)?;
    let mut buf = [0u8; 12];
    let mut read = 0;
    if stream.read(buf.as_mut_ptr() as *mut c_void, 12, &mut read) != kResultOk || read != 12 {
        return None;
    }
    if &buf[..4] != STATE_MAGIC {
        return None;
    }
    let mut value = [0u8; 8];
    value.copy_from_slice(&buf[4..]);
    Some(f64::from_le_bytes(value))
}

unsafe fn write_state(stream: *mut IBStream, value: f64) -> tresult {
    let Some(stream) = ComRef::from_raw(stream) else {
        return kInvalidArgument;
    };
    let mut buf = [0u8; 12];
    buf[..4].copy_from_slice(STATE_MAGIC);
    buf[4..].copy_from_slice(&value.to_le_bytes());
    let mut written = 0;
    if stream.write(buf.as_mut_ptr() as *mut c_void, 12, &mut written) != kResultOk || written != 12
    {
        return kResultFalse;
    }
    kResultOk
}

// ---------------------------------------------------------------------------
// Processor
// ---------------------------------------------------------------------------

struct Processor {
    gain: AtomicU64,
}

impl Class for Processor {
    type Interfaces = (IComponent, IAudioProcessor, IConnectionPoint);
}

impl IPluginBaseTrait for Processor {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IComponentTrait for Processor {
    unsafe fn getControllerClassId(&self, class_id: *mut TUID) -> tresult {
        if class_id.is_null() {
            return kInvalidArgument;
        }
        *class_id = CONTROLLER_CID;
        kResultOk
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kResultOk
    }

    unsafe fn getBusCount(&self, media: MediaType, _dir: BusDirection) -> int32 {
        if media == MediaTypes_::kAudio as MediaType {
            1
        } else {
            0
        }
    }

    unsafe fn getBusInfo(
        &self,
        media: MediaType,
        dir: BusDirection,
        index: int32,
        bus: *mut BusInfo,
    ) -> tresult {
        if media != MediaTypes_::kAudio as MediaType || index != 0 || bus.is_null() {
            return kInvalidArgument;
        }
        let bus = &mut *bus;
        bus.mediaType = media;
        bus.direction = dir;
        bus.channelCount = 2;
        let name = if dir == BusDirections_::kInput as BusDirection {
            "Input"
        } else {
            "Output"
        };
        copy_wstr(&mut bus.name, name);
        bus.busType = BusTypes_::kMain as BusType;
        bus.flags = BusInfo_::BusFlags_::kDefaultActive as uint32;
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _in: *mut RoutingInfo, _out: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(
        &self,
        _media: MediaType,
        _dir: BusDirection,
        _index: int32,
        _state: TBool,
    ) -> tresult {
        kResultOk
    }

    unsafe fn setActive(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        match read_state(state) {
            Some(value) => {
                store(&self.gain, value);
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        write_state(state, load(&self.gain))
    }
}

impl IAudioProcessorTrait for Processor {
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        num_ins: int32,
        outputs: *mut SpeakerArrangement,
        num_outs: int32,
    ) -> tresult {
        let stereo = SpeakerArr::kStereo;
        if num_ins == 1 && num_outs == 1 && *inputs == stereo && *outputs == stereo {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn getBusArrangement(
        &self,
        _dir: BusDirection,
        index: int32,
        arr: *mut SpeakerArrangement,
    ) -> tresult {
        if index != 0 || arr.is_null() {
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
        LATENCY
    }

    unsafe fn setupProcessing(&self, _setup: *mut ProcessSetup) -> tresult {
        kResultOk
    }

    unsafe fn setProcessing(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let Some(data) = data.as_ref() else {
            return kInvalidArgument;
        };
        // The gain's points in this block, in offset order as the host
        // sends them. No allocation: a fixed array.
        let mut points = [(0i32, 0.0f64); MAX_POINTS];
        let mut count = 0;
        if let Some(changes) = ComRef::from_raw(data.inputParameterChanges) {
            for i in 0..changes.getParameterCount() {
                let Some(queue) = ComRef::from_raw(changes.getParameterData(i)) else {
                    continue;
                };
                if queue.getParameterId() != GAIN {
                    continue;
                }
                for j in 0..queue.getPointCount() {
                    let (mut offset, mut value) = (0, 0.0);
                    if count < MAX_POINTS && queue.getPoint(j, &mut offset, &mut value) == kResultOk
                    {
                        points[count] = (offset, value);
                        count += 1;
                    }
                }
            }
        }
        let frames = data.numSamples.max(0) as usize;
        let mut gain = load(&self.gain);
        let mut next = 0;
        if frames > 0 && data.numInputs > 0 && data.numOutputs > 0 {
            let input = &*data.inputs;
            let output = &*data.outputs;
            let channels = input.numChannels.min(output.numChannels).max(0) as usize;
            let ins = slice::from_raw_parts(input.__field0.channelBuffers32, channels);
            let outs = slice::from_raw_parts(output.__field0.channelBuffers32, channels);
            for frame in 0..frames {
                while next < count && points[next].0.max(0) as usize <= frame {
                    gain = points[next].1;
                    next += 1;
                }
                let g = to_plain(gain) as f32;
                for c in 0..channels {
                    *outs[c].add(frame) = *ins[c].add(frame) * g;
                }
            }
        }
        while next < count {
            gain = points[next].1;
            next += 1;
        }
        store(&self.gain, gain);
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> uint32 {
        0
    }
}

impl IConnectionPointTrait for Processor {
    unsafe fn connect(&self, _other: *mut IConnectionPoint) -> tresult {
        kResultOk
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        kResultOk
    }

    unsafe fn notify(&self, _message: *mut IMessage) -> tresult {
        kResultOk
    }
}

// ---------------------------------------------------------------------------
// Controller
// ---------------------------------------------------------------------------

struct Controller {
    gain: AtomicU64,
    handler: Mutex<Option<ComPtr<IComponentHandler>>>,
}

impl Class for Controller {
    type Interfaces = (IEditController, IConnectionPoint);
}

impl IPluginBaseTrait for Controller {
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

impl IEditControllerTrait for Controller {
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        match read_state(state) {
            Some(value) => {
                store(&self.gain, value);
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn setState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getParameterCount(&self) -> int32 {
        1
    }

    unsafe fn getParameterInfo(&self, index: int32, info: *mut ParameterInfo) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        let info = &mut *info;
        info.id = GAIN;
        copy_wstr(&mut info.title, "Gain");
        copy_wstr(&mut info.shortTitle, "Gain");
        copy_wstr(&mut info.units, "x");
        info.stepCount = 0;
        info.defaultNormalizedValue = DEFAULT_GAIN;
        info.unitId = 0;
        info.flags = ParameterInfo_::ParameterFlags_::kCanAutomate as int32;
        kResultOk
    }

    unsafe fn getParamStringByValue(
        &self,
        _id: ParamID,
        value: ParamValue,
        string: *mut String128,
    ) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        copy_wstr(&mut *string, &format!("{:.2}", to_plain(value)));
        kResultOk
    }

    unsafe fn getParamValueByString(
        &self,
        _id: ParamID,
        string: *mut TChar,
        value: *mut ParamValue,
    ) -> tresult {
        if string.is_null() || value.is_null() {
            return kInvalidArgument;
        }
        let mut len = 0;
        while len < 128 && *string.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(slice::from_raw_parts(string, len));
        match text.trim().parse::<f64>() {
            Ok(plain) => {
                *value = to_normalized(plain);
                kResultOk
            }
            Err(_) => kResultFalse,
        }
    }

    unsafe fn normalizedParamToPlain(&self, id: ParamID, value: ParamValue) -> ParamValue {
        if id == GAIN {
            to_plain(value)
        } else {
            value
        }
    }

    unsafe fn plainParamToNormalized(&self, id: ParamID, plain: ParamValue) -> ParamValue {
        if id == GAIN {
            to_normalized(plain)
        } else {
            plain
        }
    }

    unsafe fn getParamNormalized(&self, id: ParamID) -> ParamValue {
        if id == GAIN {
            load(&self.gain)
        } else {
            0.0
        }
    }

    unsafe fn setParamNormalized(&self, id: ParamID, value: ParamValue) -> tresult {
        if id != GAIN {
            return kInvalidArgument;
        }
        store(&self.gain, value.clamp(0.0, 1.0));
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

impl IConnectionPointTrait for Controller {
    unsafe fn connect(&self, _other: *mut IConnectionPoint) -> tresult {
        kResultOk
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        kResultOk
    }

    unsafe fn notify(&self, _message: *mut IMessage) -> tresult {
        kResultOk
    }
}

// ---------------------------------------------------------------------------
// Factory and module entry points
// ---------------------------------------------------------------------------

struct Factory;

type ClassEntry = (TUID, &'static str, &'static str, &'static str);

impl Class for Factory {
    type Interfaces = (IPluginFactory, IPluginFactory2);
}

impl Factory {
    fn class(index: int32) -> Option<ClassEntry> {
        match index {
            0 => Some((
                COMPONENT_CID,
                "Audio Module Class",
                "Superb Test Gain",
                "Fx|Stereo",
            )),
            1 => Some((
                CONTROLLER_CID,
                "Component Controller Class",
                "Superb Test Gain",
                "",
            )),
            _ => None,
        }
    }
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        if info.is_null() {
            return kInvalidArgument;
        }
        let info = &mut *info;
        copy_cstr(&mut info.vendor, VENDOR);
        copy_cstr(&mut info.url, "https://github.com/fantasycorp/superb");
        copy_cstr(&mut info.email, "");
        info.flags = PFactoryInfo_::FactoryFlags_::kUnicode as int32;
        kResultOk
    }

    unsafe fn countClasses(&self) -> int32 {
        2
    }

    unsafe fn getClassInfo(&self, index: int32, info: *mut PClassInfo) -> tresult {
        let (Some((cid, category, name, _)), false) = (Self::class(index), info.is_null()) else {
            return kInvalidArgument;
        };
        let info = &mut *info;
        info.cid = cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstr(&mut info.category, category);
        copy_cstr(&mut info.name, name);
        kResultOk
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
        let cid = *(cid as *const TUID);
        let made = if cid == COMPONENT_CID {
            ComWrapper::new(Processor {
                gain: AtomicU64::new(DEFAULT_GAIN.to_bits()),
            })
            .to_com_ptr::<FUnknown>()
        } else if cid == CONTROLLER_CID {
            ComWrapper::new(Controller {
                gain: AtomicU64::new(DEFAULT_GAIN.to_bits()),
                handler: Mutex::new(None),
            })
            .to_com_ptr::<FUnknown>()
        } else {
            None
        };
        let Some(unknown) = made else {
            return kInvalidArgument;
        };
        let raw = unknown.as_ptr();
        // The new reference goes to the caller; `unknown` drops its own.
        ((*(*raw).vtbl).queryInterface)(raw, iid as *const TUID, obj)
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: int32, info: *mut PClassInfo2) -> tresult {
        let (Some((cid, category, name, sub)), false) = (Self::class(index), info.is_null()) else {
            return kInvalidArgument;
        };
        let info = &mut *info;
        info.cid = cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstr(&mut info.category, category);
        copy_cstr(&mut info.name, name);
        info.classFlags = 0;
        copy_cstr(&mut info.subCategories, sub);
        copy_cstr(&mut info.vendor, VENDOR);
        copy_cstr(&mut info.version, "1.0.0");
        copy_cstr(&mut info.sdkVersion, "VST 3.8.0");
        kResultOk
    }
}

/// The module's factory; the caller owns the reference it gets.
#[no_mangle]
pub extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    match ComWrapper::new(Factory).to_com_ptr::<IPluginFactory>() {
        Some(factory) => factory.into_raw(),
        None => ptr::null_mut(),
    }
}

#[cfg(target_os = "macos")]
#[no_mangle]
pub extern "C" fn bundleEntry(_bundle: *mut c_void) -> bool {
    true
}

#[cfg(target_os = "macos")]
#[no_mangle]
pub extern "C" fn bundleExit() -> bool {
    true
}

#[cfg(all(unix, not(target_os = "macos")))]
#[no_mangle]
pub extern "C" fn ModuleEntry(_library: *mut c_void) -> bool {
    true
}

#[cfg(all(unix, not(target_os = "macos")))]
#[no_mangle]
pub extern "C" fn ModuleExit() -> bool {
    true
}

#[cfg(windows)]
#[no_mangle]
pub extern "system" fn InitDll() -> bool {
    true
}

#[cfg(windows)]
#[no_mangle]
pub extern "system" fn ExitDll() -> bool {
    true
}
