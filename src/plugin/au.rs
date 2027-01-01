//! A [`Processor`] as a macOS Audio Unit v2 (`.component`) plugin, behind the
//! `au-export` feature.
//!
//! [`export_au!`](crate::export_au) is all a plugin crate writes:
//!
//! ```ignore
//! use superb::plugin::*;
//! export_au!(Fx<Drive>);
//! // Or with a @fantasycorp/superb editor:
//! export_au!(Fx<Drive>, editor = my_editor);
//! ```
//!
//! On macOS this implements Apple's `AudioComponentPlugInInterface` C ABI
//! directly (no external crates, zero GPL dependencies), supporting both
//! stereo effects (`aufx`), MIDI instruments (`aumu`) and note effects
//! (`aumi`, which send their notes through the host's MIDI output
//! callback), parameters by
//! their stable [`Param::host_id`](super::Param::host_id) (stepped ones as
//! indexed lists with value strings), factory presets, `ClassInfo` state
//! save/restore, the host's tempo and transport, every MIDI message a
//! [`Processor`] takes, a side-chain input bus for an effect that wants
//! one, lock-free stereo peak metering, and dynamic CocoaUI
//! (`kAudioUnitProperty_CocoaUI`) backed by [`EditorView`]. A panic in the
//! processor or the editor is caught: the unit goes silent instead of
//! taking the host down. On non-macOS targets the module compiles cleanly
//! as a stub so `--all-features` builds everywhere.
//!
//! The Audio Unit's codes come from [`Info`]: set your own
//! manufacturer and subtype with [`Info::au`](super::Info::au) before you
//! ship. Without them the manufacturer is derived from the vendor name
//! and the subtype from the plugin's id.

// Every `unsafe fn` in the `macos` module is an Audio Unit entry point (or
// a helper called only from one), and its body runs under that call's
// contract: the pointers the host passes are valid for the call, `self_` is
// the `Instance` this module boxed in `factory`, and the host follows the
// Audio Unit threading rules (render on one thread at a time, properties
// from others). So the operations inside are not wrapped one by one; the
// few unsafe blocks outside an entry point carry their own SAFETY comment.
#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::c_void;

pub use super::editor::{EditorFactory, EditorHost, EditorView, ParentWindow};
use super::{Info, Kind, Processor};

/// Four-character Audio Unit type code (`"aufx"` for effects, `"aumu"` for
/// MIDI instruments, `"aumi"` for note effects).
pub const fn au_type(kind: Kind) -> [u8; 4] {
    match kind {
        Kind::Effect => *b"aufx",
        Kind::Instrument => *b"aumu",
        Kind::NoteEffect => *b"aumi",
    }
}

/// The manufacturer code of Superb's own example plugins (`"SpbA"`), and
/// of any plugin whose vendor is still the default `"Superb"`.
pub const MANUFACTURER: [u8; 4] = *b"SpbA";

/// The Audio Unit manufacturer code of a plugin: [`Info::au_manufacturer`]
/// when set, `"SpbA"` for the default vendor, else four characters derived
/// from the vendor name with the first one upper case (Apple keeps
/// all-lower-case codes for itself).
pub fn manufacturer(info: &Info) -> [u8; 4] {
    if info.au_manufacturer != [0; 4] {
        return info.au_manufacturer;
    }
    if info.vendor == "Superb" {
        return MANUFACTURER;
    }
    let mut code = fourcc(info.vendor);
    const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    if !code[0].is_ascii_uppercase() {
        code[0] = UPPER[usize::from(code[0]) % UPPER.len()];
    }
    code
}

/// The Audio Unit subtype code of a plugin: [`Info::au_subtype`] when set,
/// else derived from [`Info::id`].
pub fn subtype(info: &Info) -> [u8; 4] {
    if info.au_subtype != [0; 4] {
        info.au_subtype
    } else {
        fourcc(info.id)
    }
}

/// Deterministic four-character Audio Unit subtype code derived from
/// [`Info::id`](super::Info::id): four printable ASCII letters/digits so it
/// is valid in `Info.plist` `AudioComponents` and stable across builds.
pub fn fourcc(id: &str) -> [u8; 4] {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in id.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut out = [0u8; 4];
    for slot in &mut out {
        *slot = ALPHABET[(hash as usize) % ALPHABET.len()];
        hash /= ALPHABET.len() as u64;
    }
    out
}

/// Encodes a four-character code as a big-endian `u32` (Apple `FourCharCode`).
pub const fn fourcc_u32(code: [u8; 4]) -> u32 {
    u32::from_be_bytes(code)
}

/// Writes the plugin's Audio Unit 4-character codes (`type`, `subtype`,
/// `manufacturer`) as big-endian `u32`s. Called by `SuperbAUInfo`.
pub fn codes<P: Processor + Default + 'static>() -> (u32, u32, u32) {
    let info = P::default().info();
    (
        fourcc_u32(au_type(info.kind)),
        fourcc_u32(subtype(&info)),
        fourcc_u32(manufacturer(&info)),
    )
}

/// The Audio Unit factory function for `P` without a custom editor.
/// Called by [`export_au!`](crate::export_au).
pub fn factory<P: Processor + Default + 'static>(desc: *const c_void) -> *mut c_void {
    factory_inner::<P>(desc, None)
}

/// The Audio Unit factory function for `P` with a custom [`EditorView`].
/// Called by `export_au!(MyPlugin, editor = my_editor)`.
pub fn factory_with_editor<P: Processor + Default + 'static>(
    desc: *const c_void,
    editor: EditorFactory,
) -> *mut c_void {
    factory_inner::<P>(desc, Some(editor))
}

// Audio Units exist only on macOS; elsewhere the factory keeps the same
// signature and makes nothing.
#[cfg(not(target_os = "macos"))]
#[allow(clippy::extra_unused_type_parameters)]
fn factory_inner<P: Processor + Default + 'static>(
    _desc: *const c_void,
    _editor: Option<EditorFactory>,
) -> *mut c_void {
    std::ptr::null_mut()
}

#[cfg(target_os = "macos")]
fn factory_inner<P: Processor + Default + 'static>(
    desc: *const c_void,
    editor: Option<EditorFactory>,
) -> *mut c_void {
    macos::factory::<P>(desc, editor)
}

/// Makes this crate a macOS Audio Unit v2 (`.component`) plugin of the
/// [`Processor`](crate::plugin::Processor) `$plugin`, exporting
/// `SuperbAUFactory` (matching `Info.plist` `factoryFunction`).
///
/// ```ignore
/// use superb::plugin::*;
/// export_au!(Fx<Drive>);
/// // Or with an embedded editor:
/// export_au!(Fx<Drive>, editor = editor);
/// ```
#[macro_export]
macro_rules! export_au {
    ($plugin:ty, editor = $editor:expr) => {
        /// AudioComponentFactoryFunction entry point for AUv2 hosts.
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        pub extern "C" fn SuperbAUFactory(
            desc: *const ::core::ffi::c_void,
        ) -> *mut ::core::ffi::c_void {
            $crate::plugin::au::factory_with_editor::<$plugin>(desc, $editor)
        }
        $crate::export_au!(@info $plugin);
    };
    ($plugin:ty) => {
        /// AudioComponentFactoryFunction entry point for AUv2 hosts.
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        pub extern "C" fn SuperbAUFactory(
            desc: *const ::core::ffi::c_void,
        ) -> *mut ::core::ffi::c_void {
            $crate::plugin::au::factory::<$plugin>(desc)
        }
        $crate::export_au!(@info $plugin);
    };
    (@info $plugin:ty) => {
        /// Exposes the Audio Unit's 4-character codes for bundle packaging.
        #[unsafe(no_mangle)]
        #[allow(non_snake_case)]
        pub unsafe extern "C" fn SuperbAUInfo(
            out_type: *mut u32,
            out_subtype: *mut u32,
            out_manufacturer: *mut u32,
        ) {
            let (t, st, m) = $crate::plugin::au::codes::<$plugin>();
            // SAFETY: the caller passes pointers to three writable u32s (or null).
            if !out_type.is_null() {
                unsafe { *out_type = t; }
            }
            // SAFETY: as above.
            if !out_subtype.is_null() {
                unsafe { *out_subtype = st; }
            }
            // SAFETY: as above.
            if !out_manufacturer.is_null() {
                unsafe { *out_manufacturer = m; }
            }
        }
    };
}

#[cfg(target_os = "macos")]
mod macos {
    use super::super::param::check;
    use super::super::shared::{peak_of, EditNotifier, SharedParams};
    use super::super::{sort_by_frame, Event, Kind, NoteOutput, Processor, Transport, Unit};
    use super::{
        au_type, fourcc_u32, manufacturer, subtype, EditorFactory, EditorHost, EditorView,
        ParentWindow,
    };

    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::mem::{size_of, transmute};
    use std::ptr;
    use std::slice;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex, Once};

    type OSStatus = i32;
    type AudioUnit = *mut c_void;
    type AudioUnitPropertyID = u32;
    type AudioUnitScope = u32;
    type AudioUnitElement = u32;
    type AudioUnitParameterID = u32;
    type AudioUnitParameterValue = f32;
    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFURLRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFMutableDictionaryRef = *mut c_void;
    type CFNumberRef = *const c_void;

    const NO_ERR: OSStatus = 0;
    const K_AUDIO_PARAM_ERROR: OSStatus = -50;
    const K_AU_ERR_INVALID_PROPERTY: OSStatus = -10879;
    const K_AU_ERR_INVALID_PARAMETER: OSStatus = -10878;
    const K_AU_ERR_INVALID_ELEMENT: OSStatus = -10877;
    const K_AU_ERR_NO_CONNECTION: OSStatus = -10876;
    const K_AU_ERR_TOO_MANY_FRAMES: OSStatus = -10874;
    const K_AU_ERR_INVALID_SCOPE: OSStatus = -10866;
    const K_AU_ERR_UNINITIALIZED: OSStatus = -10867;
    const K_AU_ERR_INVALID_PROPERTY_VALUE: OSStatus = -10851;
    const K_AU_ERR_INITIALIZED: OSStatus = -10849;

    const SCOPE_GLOBAL: u32 = 0;
    const SCOPE_INPUT: u32 = 1;
    const SCOPE_OUTPUT: u32 = 2;

    const SEL_INITIALIZE: i16 = 1;
    const SEL_UNINITIALIZE: i16 = 2;
    const SEL_GET_PROPERTY_INFO: i16 = 3;
    const SEL_GET_PROPERTY: i16 = 4;
    const SEL_SET_PROPERTY: i16 = 5;
    const SEL_GET_PARAMETER: i16 = 6;
    const SEL_SET_PARAMETER: i16 = 7;
    const SEL_RESET: i16 = 9;
    const SEL_ADD_PROPERTY_LISTENER: i16 = 10;
    const SEL_REMOVE_PROPERTY_LISTENER: i16 = 11;
    const SEL_RENDER: i16 = 14;
    const SEL_ADD_RENDER_NOTIFY: i16 = 15;
    const SEL_REMOVE_RENDER_NOTIFY: i16 = 16;
    const SEL_SCHEDULE_PARAMETERS: i16 = 17;
    const SEL_REMOVE_PROPERTY_LISTENER_UD: i16 = 18;
    const SEL_MIDI_EVENT: i16 = 257;

    const PROP_CLASS_INFO: u32 = 0;
    const PROP_MAKE_CONNECTION: u32 = 1;
    const PROP_SAMPLE_RATE: u32 = 2;
    const PROP_PARAMETER_LIST: u32 = 3;
    const PROP_PARAMETER_INFO: u32 = 4;
    const PROP_STREAM_FORMAT: u32 = 8;
    const PROP_ELEMENT_COUNT: u32 = 11;
    const PROP_PARAMETER_VALUE_STRINGS: u32 = 16;
    const PROP_FACTORY_PRESETS: u32 = 24;
    const PROP_HOST_CALLBACKS: u32 = 27;
    const PROP_LATENCY: u32 = 12;
    const PROP_SUPPORTED_NUM_CHANNELS: u32 = 13;
    const PROP_MAX_FRAMES_PER_SLICE: u32 = 14;
    const PROP_TAIL_TIME: u32 = 20;
    const PROP_BYPASS_EFFECT: u32 = 21;
    const PROP_SET_RENDER_CALLBACK: u32 = 23;
    const PROP_IN_PLACE_PROCESSING: u32 = 29;
    const PROP_COCOA_UI: u32 = 31;
    const PROP_PRESENT_PRESET: u32 = 36;
    const PROP_MIDI_OUTPUT_INFO: u32 = 47;
    const PROP_MIDI_OUTPUT_CALLBACK: u32 = 48;
    const PROP_SUPERB_CREATE_EDITOR: u32 = 0x5350_4256; // "SPBV"

    const FLAG_IS_READABLE: u32 = 0x4000_0000;
    const FLAG_IS_WRITABLE: u32 = 0x8000_0000;
    const FLAG_HAS_CF_NAME: u32 = 0x0800_0000;
    const FLAG_CF_NAME_RELEASE: u32 = 0x0000_0010;
    const FLAG_DISPLAY_LOG: u32 = 0x0040_0000;

    const UNIT_GENERIC: u32 = 0;
    const UNIT_INDEXED: u32 = 1;
    const UNIT_BOOLEAN: u32 = 2;
    const UNIT_HZ: u32 = 8;
    const UNIT_DB: u32 = 13;
    const UNIT_MS: u32 = 24;

    const K_AUDIO_FORMAT_LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
    const K_AUDIO_FORMAT_FLAGS_FLOAT_NON_INTERLEAVED: u32 = (1 << 0) | (1 << 3) | (1 << 5);

    const EVENT_PARAM_VALUE_CHANGE: u32 = 0;
    const EVENT_BEGIN_GESTURE: u32 = 1;
    const EVENT_END_GESTURE: u32 = 2;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;
    const K_CF_URL_POSIX_PATH_STYLE: isize = 0;

    const EVENT_CAPACITY: usize = 1024;
    /// 32-bit words in a packet list of `EVENT_CAPACITY` messages: the
    /// count, then at most 16 bytes a packet.
    const PACKET_WORDS: usize = 1 + EVENT_CAPACITY * 4;
    /// Render notifications kept; more are refused rather than allocated
    /// for on the audio thread.
    const RENDER_NOTIFIES: usize = 8;
    const PARAMETER_EVENT_RAMPED: u32 = 2;
    const DEFAULT_SAMPLE_RATE: f64 = 44_100.0;
    const DEFAULT_MAX_FRAMES: u32 = 4_096;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioComponentDescription {
        component_type: u32,
        component_sub_type: u32,
        component_manufacturer: u32,
        component_flags: u32,
        component_flags_mask: u32,
    }

    #[repr(C)]
    struct AudioComponentPlugInInterface {
        open: unsafe extern "C" fn(*mut c_void, AudioUnit) -> OSStatus,
        close: unsafe extern "C" fn(*mut c_void) -> OSStatus,
        lookup: unsafe extern "C" fn(i16) -> Option<unsafe extern "C" fn()>,
        reserved: *mut c_void,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioStreamBasicDescription {
        sample_rate: f64,
        format_id: u32,
        format_flags: u32,
        bytes_per_packet: u32,
        frames_per_packet: u32,
        bytes_per_frame: u32,
        channels_per_frame: u32,
        bits_per_channel: u32,
        reserved: u32,
    }

    impl AudioStreamBasicDescription {
        fn stereo_f32(sample_rate: f64, channels: u32) -> Self {
            Self {
                sample_rate,
                format_id: K_AUDIO_FORMAT_LINEAR_PCM,
                format_flags: K_AUDIO_FORMAT_FLAGS_FLOAT_NON_INTERLEAVED,
                bytes_per_packet: 4,
                frames_per_packet: 1,
                bytes_per_frame: 4,
                channels_per_frame: channels,
                bits_per_channel: 32,
                reserved: 0,
            }
        }
    }

    #[repr(C)]
    struct AudioBuffer {
        number_channels: u32,
        data_byte_size: u32,
        data: *mut c_void,
    }

    #[repr(C)]
    struct AudioBufferList {
        number_buffers: u32,
        buffers: [AudioBuffer; 1],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioTimeStamp {
        sample_time: f64,
        host_time: u64,
        rate_scalar: f64,
        word_clock_time: u64,
        smpte_time: [u8; 24],
        flags: u32,
        reserved: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioUnitConnection {
        source_audio_unit: AudioUnit,
        source_output_number: u32,
        dest_input_number: u32,
    }

    type AURenderCallback = unsafe extern "C" fn(
        in_ref_con: *mut c_void,
        io_action_flags: *mut u32,
        in_time_stamp: *const AudioTimeStamp,
        in_bus_number: u32,
        in_number_frames: u32,
        io_data: *mut AudioBufferList,
    ) -> OSStatus;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AURenderCallbackStruct {
        input_proc: Option<AURenderCallback>,
        input_proc_ref_con: *mut c_void,
    }

    /// Takes the MIDI of one block. The list is a `MIDIPacketList` whose
    /// time stamps are frames into the block.
    type MidiOutputCallback = unsafe extern "C" fn(
        user_data: *mut c_void,
        in_time_stamp: *const AudioTimeStamp,
        midi_out: u32,
        packets: *const c_void,
    ) -> OSStatus;

    /// `AUMIDIOutputCallbackStruct`: where the host wants the MIDI sent.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MidiOutput {
        callback: Option<MidiOutputCallback>,
        user_data: *mut c_void,
    }
    // SAFETY: plain C data; the host's callback is called from the render thread.
    unsafe impl Send for MidiOutput {}

    /// Writes `events` as a `MIDIPacketList` and returns how many packets it
    /// holds. The list is packed to 4 bytes: a count, then for each packet a
    /// 64-bit time stamp, a 16-bit length and the bytes. The next packet
    /// starts on a 4-byte boundary on ARM, right after the last on Intel.
    fn write_packets(words: &mut [u32], events: &[Event]) -> u32 {
        // SAFETY: the same memory as bytes, which have no invalid values.
        let bytes = unsafe {
            slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), size_of_val(words))
        };
        let mut at = 4;
        let mut count = 0u32;
        for event in events {
            let Some(message) = event.to_midi() else {
                continue;
            };
            // Channel pressure is two bytes long.
            let length = if message[0] & 0xF0 == 0xD0 { 2 } else { 3 };
            let Some(packet) = bytes.get_mut(at..at + 10 + length) else {
                break;
            };
            packet[..8].copy_from_slice(&u64::from(event.frame()).to_ne_bytes());
            packet[8..10].copy_from_slice(&(length as u16).to_ne_bytes());
            packet[10..].copy_from_slice(&message[..length]);
            at += 10 + length;
            if cfg!(target_arch = "aarch64") {
                at = at.next_multiple_of(4);
            }
            count += 1;
        }
        bytes[..4].copy_from_slice(&count.to_ne_bytes());
        count
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AUChannelInfo {
        in_channels: i16,
        out_channels: i16,
    }

    #[repr(C)]
    struct AudioUnitParameterInfo {
        name: [c_char; 52],
        unit_name: CFStringRef,
        clump_id: u32,
        cf_name_string: CFStringRef,
        unit: u32,
        min_value: f32,
        max_value: f32,
        default_value: f32,
        flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AUPreset {
        preset_number: i32,
        preset_name: CFStringRef,
    }

    type PropertyListenerProc = unsafe extern "C" fn(
        in_ref_con: *mut c_void,
        in_unit: AudioUnit,
        in_id: AudioUnitPropertyID,
        in_scope: AudioUnitScope,
        in_element: AudioUnitElement,
    );

    #[derive(Clone, Copy)]
    struct RenderNotify {
        proc: AURenderCallback,
        user_data: *mut c_void,
    }
    unsafe impl Send for RenderNotify {}

    #[derive(Clone, Copy)]
    struct Listener {
        id: AudioUnitPropertyID,
        proc: PropertyListenerProc,
        user_data: *mut c_void,
    }
    unsafe impl Send for Listener {}

    #[repr(C)]
    struct AudioUnitCocoaViewInfo {
        bundle_location: CFURLRef,
        view_class: [CFStringRef; 1],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioUnitParameter {
        audio_unit: AudioUnit,
        parameter_id: u32,
        scope: u32,
        element: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioUnitEvent {
        event_type: u32,
        _pad: u32,
        parameter: AudioUnitParameter,
    }

    /// `AudioUnitParameterEvent`: its union read as the immediate form
    /// (`a` the frame, `b` the value) or the ramped one (`a` the start
    /// frame, `b` the duration's bits, `start`, `end`).
    #[repr(C)]
    struct AudioUnitParameterEvent {
        scope: u32,
        element: u32,
        parameter: u32,
        event_type: u32,
        a: i32,
        b: f32,
        start: f32,
        end: f32,
    }

    /// `HostCallbackInfo`: what the host offers to tell a unit about its
    /// song. Every proc may be absent.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HostCallbackInfo {
        host_user_data: *mut c_void,
        beat_and_tempo: Option<unsafe extern "C" fn(*mut c_void, *mut f64, *mut f64) -> OSStatus>,
        musical_time_location: Option<
            unsafe extern "C" fn(*mut c_void, *mut u32, *mut f32, *mut u32, *mut f64) -> OSStatus,
        >,
        transport_state: Option<
            unsafe extern "C" fn(
                *mut c_void,
                *mut u8,
                *mut u8,
                *mut f64,
                *mut u8,
                *mut f64,
                *mut f64,
            ) -> OSStatus,
        >,
        transport_state2: Option<
            unsafe extern "C" fn(
                *mut c_void,
                *mut u8,
                *mut u8,
                *mut u8,
                *mut f64,
                *mut u8,
                *mut f64,
                *mut f64,
            ) -> OSStatus,
        >,
    }
    // SAFETY: plain C data; the host's procs may be called from the render thread.
    unsafe impl Send for HostCallbackInfo {}

    /// The host's song position, through the callbacks it registered.
    unsafe fn transport_of(host: &HostCallbackInfo) -> Option<Transport> {
        let mut t = Transport::default();
        let mut known = false;
        if let Some(f) = host.beat_and_tempo {
            let (mut beat, mut tempo) = (0.0, 0.0);
            if f(host.host_user_data, &mut beat, &mut tempo) == NO_ERR {
                t.beat = beat;
                if tempo > 0.0 {
                    t.tempo = tempo;
                }
                known = true;
            }
        }
        if let Some(f) = host.musical_time_location {
            let (mut offset, mut numerator, mut denominator, mut bar_start) =
                (0u32, 0f32, 0u32, 0f64);
            if f(
                host.host_user_data,
                &mut offset,
                &mut numerator,
                &mut denominator,
                &mut bar_start,
            ) == NO_ERR
            {
                if numerator > 0.0 && denominator > 0 {
                    t.numerator = numerator as u32;
                    t.denominator = denominator;
                }
                t.bar_start = bar_start;
                known = true;
            }
        }
        if let Some(f) = host.transport_state2 {
            let (mut playing, mut recording, mut changed, mut looping) = (0u8, 0u8, 0u8, 0u8);
            let (mut sample, mut start, mut end) = (0.0, 0.0, 0.0);
            if f(
                host.host_user_data,
                &mut playing,
                &mut recording,
                &mut changed,
                &mut sample,
                &mut looping,
                &mut start,
                &mut end,
            ) == NO_ERR
            {
                t.playing = playing != 0;
                t.recording = recording != 0;
                t.looping = looping != 0;
                t.loop_start = start;
                t.loop_end = end;
                known = true;
            }
        } else if let Some(f) = host.transport_state {
            let (mut playing, mut changed, mut looping) = (0u8, 0u8, 0u8);
            let (mut sample, mut start, mut end) = (0.0, 0.0, 0.0);
            if f(
                host.host_user_data,
                &mut playing,
                &mut changed,
                &mut sample,
                &mut looping,
                &mut start,
                &mut end,
            ) == NO_ERR
            {
                t.playing = playing != 0;
                t.looping = looping != 0;
                t.loop_start = start;
                t.loop_end = end;
                known = true;
            }
        }
        known.then_some(t)
    }

    #[repr(C)]
    struct DlInfo {
        dli_fname: *const c_char,
        dli_fbase: *mut c_void,
        dli_sname: *const c_char,
        dli_saddr: *mut c_void,
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    extern "C" {
        fn AudioUnitRender(
            in_unit: AudioUnit,
            io_action_flags: *mut u32,
            in_time_stamp: *const AudioTimeStamp,
            in_output_bus_number: u32,
            in_number_frames: u32,
            io_data: *mut AudioBufferList,
        ) -> OSStatus;
        fn AudioUnitGetProperty(
            in_unit: AudioUnit,
            in_id: AudioUnitPropertyID,
            in_scope: AudioUnitScope,
            in_element: AudioUnitElement,
            out_data: *mut c_void,
            io_data_size: *mut u32,
        ) -> OSStatus;
        fn AUEventListenerNotify(
            in_sending_listener: *mut c_void,
            in_sending_object: *mut c_void,
            in_event: *const AudioUnitEvent,
        ) -> OSStatus;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFRelease(cf: CFTypeRef);
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> CFStringRef;
        static kCFTypeArrayCallBacks: c_void;
        fn CFArrayCreate(
            alloc: *const c_void,
            values: *const *const c_void,
            count: isize,
            callbacks: *const c_void,
        ) -> CFTypeRef;
        fn CFDataCreate(alloc: *const c_void, bytes: *const u8, length: isize) -> CFDataRef;
        fn CFDataGetLength(data: CFDataRef) -> isize;
        fn CFDataGetBytePtr(data: CFDataRef) -> *const u8;
        fn CFNumberCreate(
            alloc: *const c_void,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> CFNumberRef;
        fn CFDictionaryCreateMutable(
            alloc: *const c_void,
            capacity: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFMutableDictionaryRef;
        fn CFDictionarySetValue(dict: CFMutableDictionaryRef, key: CFTypeRef, value: CFTypeRef);
        fn CFDictionaryGetValue(dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFURLCreateWithFileSystemPath(
            alloc: *const c_void,
            file_path: CFStringRef,
            path_style: isize,
            is_directory: u8,
        ) -> CFURLRef;
    }

    extern "C" {
        fn dladdr(addr: *const c_void, info: *mut DlInfo) -> c_int;
    }

    struct AuNotifier {
        unit: usize,
        /// Host id of each parameter, by position.
        ids: Box<[u32]>,
    }

    impl AuNotifier {
        fn notify(&self, event_type: u32, index: u32) {
            let Some(&id) = self.ids.get(index as usize) else {
                return;
            };
            if self.unit == 0 {
                return;
            }
            let event = AudioUnitEvent {
                event_type,
                _pad: 0,
                parameter: AudioUnitParameter {
                    audio_unit: self.unit as AudioUnit,
                    parameter_id: id,
                    scope: SCOPE_GLOBAL,
                    element: 0,
                },
            };
            // SAFETY: `event` is a valid AudioUnitEvent for the call's duration.
            unsafe {
                AUEventListenerNotify(ptr::null_mut(), ptr::null_mut(), &event);
            }
        }
    }

    impl EditNotifier for AuNotifier {
        fn begin_edit(&self, id: u32) {
            self.notify(EVENT_BEGIN_GESTURE, id);
        }
        fn perform_edit(&self, id: u32, _plain: f32, _normalized: f64) {
            self.notify(EVENT_PARAM_VALUE_CHANGE, id);
        }
        fn end_edit(&self, id: u32) {
            self.notify(EVENT_END_GESTURE, id);
        }
    }

    struct Engine<P> {
        processor: P,
        events: Vec<Event>,
        /// The notes it sends; no room when it sends none.
        notes: NoteOutput,
        /// Where the host takes them.
        midi_output: Option<MidiOutput>,
        /// The last block was bypassed.
        was_bypassed: bool,
        sample_rate: f64,
        max_frames: u32,
        in_channels: u32,
        out_channels: u32,
        initialized: bool,
        bypass: bool,
        preset_number: i32,
        preset_name: String,
        /// What feeds each input element: 0 the main input, 1 the side chain.
        connection: [Option<AudioUnitConnection>; 2],
        render_callback: [Option<AURenderCallbackStruct>; 2],
        listeners: Vec<Listener>,
        /// Fixed-size, so the render thread copies them without allocating.
        render_notifies: [Option<RenderNotify>; RENDER_NOTIFIES],
        host: Option<HostCallbackInfo>,
        scratch: [Vec<f32>; 2],
        /// The side chain's two planes, pulled each block.
        side: [Vec<f32>; 2],
    }

    /// One AUv2 instance. `interface` MUST remain the first field (`#[repr(C)]`).
    #[repr(C)]
    struct Instance<P: Processor> {
        interface: AudioComponentPlugInInterface,
        component_instance: AudioUnit,
        desc: AudioComponentDescription,
        effect: bool,
        /// It sends notes: a MIDI output.
        note_output: bool,
        /// Notes pass a bypassed note effect.
        note_effect: bool,
        /// The packet list sent to the host. Apart from the engine, so the
        /// host may call back into the unit while it takes the notes; only
        /// the render thread locks it.
        packets: Mutex<Vec<u32>>,
        /// An effect that takes a side chain: a second input element.
        sidechain: bool,
        /// The plugin's presets as `AUPreset`s, alive as long as the unit:
        /// the factory-presets array points at them.
        factory_presets: Vec<AUPreset>,
        editor: Option<EditorFactory>,
        shared: Arc<SharedParams>,
        engine: Mutex<Engine<P>>,
    }

    pub fn factory<P: Processor + Default + 'static>(
        desc: *const c_void,
        editor: Option<EditorFactory>,
    ) -> *mut c_void {
        let processor = P::default();
        let info = processor.info();
        let params = processor.params();
        let presets = processor.presets();
        if check(params).is_err() {
            return ptr::null_mut();
        }
        let effect = info.kind == Kind::Effect;
        let sidechain = effect && processor.sidechain();
        let note_output = processor.note_output();
        let desc = if !desc.is_null() {
            // SAFETY: the host passes the AudioComponentDescription it matched.
            unsafe { *(desc as *const AudioComponentDescription) }
        } else {
            AudioComponentDescription {
                component_type: fourcc_u32(au_type(info.kind)),
                component_sub_type: fourcc_u32(subtype(&info)),
                component_manufacturer: fourcc_u32(manufacturer(&info)),
                component_flags: 0,
                component_flags_mask: 0,
            }
        };
        let inst = Box::new(Instance::<P> {
            interface: AudioComponentPlugInInterface {
                open: au_open::<P>,
                close: au_close::<P>,
                lookup: if effect {
                    au_lookup_effect::<P>
                } else {
                    au_lookup_instrument::<P>
                },
                reserved: ptr::null_mut(),
            },
            component_instance: ptr::null_mut(),
            desc,
            effect,
            note_output,
            note_effect: info.kind == Kind::NoteEffect,
            packets: Mutex::new(vec![0; if note_output { PACKET_WORDS } else { 0 }]),
            sidechain,
            factory_presets: (0i32..)
                .zip(presets)
                .map(|(number, preset)| AUPreset {
                    preset_number: number,
                    // SAFETY: CFStringCreateWithBytes takes any UTF-8 bytes.
                    preset_name: unsafe { cf_str(preset.name) },
                })
                .collect(),
            editor,
            shared: Arc::new(
                SharedParams::new(info, params, presets).with_meters(processor.meters()),
            ),
            engine: Mutex::new(Engine {
                processor,
                events: Vec::with_capacity(EVENT_CAPACITY),
                notes: NoteOutput::with_capacity(if note_output { EVENT_CAPACITY } else { 0 }),
                midi_output: None,
                was_bypassed: false,
                sample_rate: DEFAULT_SAMPLE_RATE,
                max_frames: DEFAULT_MAX_FRAMES,
                in_channels: 2,
                out_channels: 2,
                initialized: false,
                bypass: false,
                preset_number: -1,
                preset_name: String::new(),
                connection: [None; 2],
                render_callback: [None; 2],
                listeners: Vec::new(),
                render_notifies: [None; RENDER_NOTIFIES],
                host: None,
                scratch: [
                    vec![0.0; DEFAULT_MAX_FRAMES as usize],
                    vec![0.0; DEFAULT_MAX_FRAMES as usize],
                ],
                side: if sidechain {
                    [
                        vec![0.0; DEFAULT_MAX_FRAMES as usize],
                        vec![0.0; DEFAULT_MAX_FRAMES as usize],
                    ]
                } else {
                    [Vec::new(), Vec::new()]
                },
            }),
        });
        Box::into_raw(inst) as *mut c_void
    }

    unsafe extern "C" fn au_open<P: Processor + Default + 'static>(
        self_: *mut c_void,
        m_instance: AudioUnit,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_mut() else {
            return K_AUDIO_PARAM_ERROR;
        };
        inst.component_instance = m_instance;
        let ids = inst.shared.params.iter().map(|p| p.host_id()).collect();
        inst.shared.set_notifier(Some(Arc::new(AuNotifier {
            unit: m_instance as usize,
            ids,
        })));
        NO_ERR
    }

    unsafe extern "C" fn au_close<P: Processor + Default + 'static>(
        self_: *mut c_void,
    ) -> OSStatus {
        if self_.is_null() {
            return K_AUDIO_PARAM_ERROR;
        }
        let inst = Box::from_raw(self_ as *mut Instance<P>);
        inst.shared.set_notifier(None);
        for preset in &inst.factory_presets {
            if !preset.preset_name.is_null() {
                CFRelease(preset.preset_name);
            }
        }
        drop(inst);
        NO_ERR
    }

    unsafe extern "C" fn au_lookup_effect<P: Processor + Default + 'static>(
        selector: i16,
    ) -> Option<unsafe extern "C" fn()> {
        if selector == SEL_MIDI_EVENT {
            return None;
        }
        au_lookup_instrument::<P>(selector)
    }

    unsafe extern "C" fn au_lookup_instrument<P: Processor + Default + 'static>(
        selector: i16,
    ) -> Option<unsafe extern "C" fn()> {
        macro_rules! method {
            ($f:expr) => {
                Some(transmute::<*const (), unsafe extern "C" fn()>(
                    $f as *const (),
                ))
            };
        }
        match selector {
            SEL_INITIALIZE => method!(au_initialize::<P>),
            SEL_UNINITIALIZE => method!(au_uninitialize::<P>),
            SEL_GET_PROPERTY_INFO => method!(au_get_property_info::<P>),
            SEL_GET_PROPERTY => method!(au_get_property::<P>),
            SEL_SET_PROPERTY => method!(au_set_property::<P>),
            SEL_GET_PARAMETER => method!(au_get_parameter::<P>),
            SEL_SET_PARAMETER => method!(au_set_parameter::<P>),
            SEL_RESET => method!(au_reset::<P>),
            SEL_ADD_PROPERTY_LISTENER => method!(au_add_property_listener::<P>),
            SEL_REMOVE_PROPERTY_LISTENER => method!(au_remove_property_listener::<P>),
            SEL_REMOVE_PROPERTY_LISTENER_UD => method!(au_remove_property_listener_ud::<P>),
            SEL_RENDER => method!(au_render::<P>),
            SEL_ADD_RENDER_NOTIFY => method!(au_add_render_notify::<P>),
            SEL_REMOVE_RENDER_NOTIFY => method!(au_remove_render_notify::<P>),
            SEL_SCHEDULE_PARAMETERS => method!(au_schedule_parameters::<P>),
            SEL_MIDI_EVENT => method!(au_midi_event::<P>),
            _ => None,
        }
    }

    unsafe extern "C" fn au_initialize<P: Processor>(self_: *mut c_void) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        let Ok(mut eng) = inst.engine.lock() else {
            return K_AUDIO_PARAM_ERROR;
        };
        let rate = eng.sample_rate;
        let max_frames = eng.max_frames as usize;
        // Initializing again gives a processor that panicked another go.
        inst.shared.revive();
        let processor = &mut eng.processor;
        if !inst.shared.guard(false, || {
            processor.activate(rate as f32, max_frames).is_ok()
        }) {
            return K_AUDIO_PARAM_ERROR;
        }
        eng.scratch[0].resize(max_frames, 0.0);
        eng.scratch[1].resize(max_frames, 0.0);
        if inst.sidechain {
            eng.side[0].resize(max_frames, 0.0);
            eng.side[1].resize(max_frames, 0.0);
        }
        // What was sounding before ends when the first block runs.
        eng.notes.reset();
        eng.initialized = true;
        inst.shared.stale.store(true, Ordering::Release);
        NO_ERR
    }

    unsafe extern "C" fn au_uninitialize<P: Processor>(self_: *mut c_void) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        let Ok(mut eng) = inst.engine.lock() else {
            return K_AUDIO_PARAM_ERROR;
        };
        let processor = &mut eng.processor;
        inst.shared.guard((), || processor.reset());
        eng.notes.reset();
        eng.initialized = false;
        NO_ERR
    }

    unsafe extern "C" fn au_reset<P: Processor>(
        self_: *mut c_void,
        _scope: AudioUnitScope,
        _element: AudioUnitElement,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        if let Ok(mut eng) = inst.engine.lock() {
            let processor = &mut eng.processor;
            inst.shared.guard((), || processor.reset());
            eng.events.clear();
            eng.notes.reset();
        }
        NO_ERR
    }

    unsafe fn notify_property<P: Processor>(
        inst: &Instance<P>,
        id: AudioUnitPropertyID,
        scope: AudioUnitScope,
        element: AudioUnitElement,
    ) {
        let listeners: Vec<Listener> = match inst.engine.lock() {
            Ok(eng) => eng
                .listeners
                .iter()
                .copied()
                .filter(|l| l.id == id)
                .collect(),
            Err(_) => return,
        };
        for l in listeners {
            (l.proc)(l.user_data, inst.component_instance, id, scope, element);
        }
    }

    unsafe extern "C" fn au_add_property_listener<P: Processor>(
        self_: *mut c_void,
        id: AudioUnitPropertyID,
        proc: *mut c_void,
        user_data: *mut c_void,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        if proc.is_null() {
            return K_AUDIO_PARAM_ERROR;
        }
        if let Ok(mut eng) = inst.engine.lock() {
            eng.listeners.push(Listener {
                id,
                proc: transmute::<*mut c_void, PropertyListenerProc>(proc),
                user_data,
            });
        }
        NO_ERR
    }

    unsafe extern "C" fn au_remove_property_listener<P: Processor>(
        self_: *mut c_void,
        id: AudioUnitPropertyID,
        proc: *mut c_void,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        if let Ok(mut eng) = inst.engine.lock() {
            eng.listeners
                .retain(|l| !(l.id == id && (l.proc as *mut c_void) == proc));
        }
        NO_ERR
    }

    unsafe extern "C" fn au_remove_property_listener_ud<P: Processor>(
        self_: *mut c_void,
        id: AudioUnitPropertyID,
        proc: *mut c_void,
        user_data: *mut c_void,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        if let Ok(mut eng) = inst.engine.lock() {
            eng.listeners.retain(|l| {
                !(l.id == id && (l.proc as *mut c_void) == proc && l.user_data == user_data)
            });
        }
        NO_ERR
    }

    unsafe extern "C" fn au_get_property_info<P: Processor>(
        self_: *mut c_void,
        id: AudioUnitPropertyID,
        scope: AudioUnitScope,
        element: AudioUnitElement,
        out_size: *mut u32,
        out_writable: *mut u8,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        let (size, writable) = match id {
            PROP_CLASS_INFO if scope == SCOPE_GLOBAL => (size_of::<CFDictionaryRef>() as u32, true),
            PROP_MAKE_CONNECTION if scope == SCOPE_INPUT && element < inputs(inst) => {
                (size_of::<AudioUnitConnection>() as u32, true)
            }
            PROP_SAMPLE_RATE if matches!(scope, SCOPE_GLOBAL | SCOPE_INPUT | SCOPE_OUTPUT) => {
                (size_of::<f64>() as u32, true)
            }
            PROP_PARAMETER_LIST if scope == SCOPE_GLOBAL => {
                ((inst.shared.params.len() * size_of::<u32>()) as u32, false)
            }
            PROP_PARAMETER_INFO if scope == SCOPE_GLOBAL => {
                if inst.shared.index_of(element).is_none() {
                    return K_AU_ERR_INVALID_PARAMETER;
                }
                (size_of::<AudioUnitParameterInfo>() as u32, false)
            }
            PROP_PARAMETER_VALUE_STRINGS if scope == SCOPE_GLOBAL => {
                if labels_of(inst, element).is_none() {
                    return K_AU_ERR_INVALID_PROPERTY;
                }
                (size_of::<CFTypeRef>() as u32, false)
            }
            PROP_FACTORY_PRESETS if scope == SCOPE_GLOBAL && !inst.factory_presets.is_empty() => {
                (size_of::<CFTypeRef>() as u32, false)
            }
            PROP_HOST_CALLBACKS if scope == SCOPE_GLOBAL => {
                (size_of::<HostCallbackInfo>() as u32, true)
            }
            PROP_STREAM_FORMAT => {
                if !valid_bus(inputs(inst), scope, element) {
                    return K_AU_ERR_INVALID_ELEMENT;
                }
                (size_of::<AudioStreamBasicDescription>() as u32, true)
            }
            PROP_ELEMENT_COUNT if matches!(scope, SCOPE_GLOBAL | SCOPE_INPUT | SCOPE_OUTPUT) => {
                (size_of::<u32>() as u32, false)
            }
            PROP_LATENCY if scope == SCOPE_GLOBAL => (size_of::<f64>() as u32, false),
            PROP_SUPPORTED_NUM_CHANNELS if scope == SCOPE_GLOBAL => {
                let count = if inst.effect { 3 } else { 1 };
                ((count * size_of::<AUChannelInfo>()) as u32, false)
            }
            PROP_MAX_FRAMES_PER_SLICE if scope == SCOPE_GLOBAL => (size_of::<u32>() as u32, true),
            PROP_TAIL_TIME if scope == SCOPE_GLOBAL => (size_of::<f64>() as u32, false),
            PROP_BYPASS_EFFECT if scope == SCOPE_GLOBAL => (size_of::<u32>() as u32, true),
            PROP_SET_RENDER_CALLBACK if scope == SCOPE_INPUT && element < inputs(inst) => {
                (size_of::<AURenderCallbackStruct>() as u32, true)
            }
            PROP_IN_PLACE_PROCESSING if scope == SCOPE_GLOBAL => (size_of::<u32>() as u32, true),
            PROP_PRESENT_PRESET if scope == SCOPE_GLOBAL => (size_of::<AUPreset>() as u32, true),
            PROP_MIDI_OUTPUT_INFO if scope == SCOPE_GLOBAL && inst.note_output => {
                (size_of::<CFTypeRef>() as u32, false)
            }
            PROP_MIDI_OUTPUT_CALLBACK if scope == SCOPE_GLOBAL && inst.note_output => {
                (size_of::<MidiOutput>() as u32, true)
            }
            PROP_COCOA_UI if scope == SCOPE_GLOBAL && inst.editor.is_some() => {
                (size_of::<AudioUnitCocoaViewInfo>() as u32, false)
            }
            PROP_SUPERB_CREATE_EDITOR if scope == SCOPE_GLOBAL && inst.editor.is_some() => {
                (size_of::<*mut c_void>() as u32, false)
            }
            _ => return K_AU_ERR_INVALID_PROPERTY,
        };
        if !out_size.is_null() {
            *out_size = size;
        }
        if !out_writable.is_null() {
            *out_writable = u8::from(writable);
        }
        NO_ERR
    }

    unsafe extern "C" fn au_get_property<P: Processor>(
        self_: *mut c_void,
        id: AudioUnitPropertyID,
        scope: AudioUnitScope,
        element: AudioUnitElement,
        out_data: *mut c_void,
        io_size: *mut u32,
    ) -> OSStatus {
        let (Some(inst), false, false) = (
            (self_ as *mut Instance<P>).as_ref(),
            out_data.is_null(),
            io_size.is_null(),
        ) else {
            return K_AUDIO_PARAM_ERROR;
        };
        match id {
            PROP_CLASS_INFO if scope == SCOPE_GLOBAL => {
                let dict = make_class_info(inst);
                *(out_data as *mut CFDictionaryRef) = dict;
                *io_size = size_of::<CFDictionaryRef>() as u32;
                NO_ERR
            }
            PROP_SAMPLE_RATE if matches!(scope, SCOPE_GLOBAL | SCOPE_INPUT | SCOPE_OUTPUT) => {
                let Ok(eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                *(out_data as *mut f64) = eng.sample_rate;
                *io_size = size_of::<f64>() as u32;
                NO_ERR
            }
            PROP_PARAMETER_LIST if scope == SCOPE_GLOBAL => {
                let n = inst.shared.params.len();
                let need = (n * size_of::<u32>()) as u32;
                if *io_size < need {
                    return K_AUDIO_PARAM_ERROR;
                }
                let dst = slice::from_raw_parts_mut(out_data as *mut u32, n);
                for (slot, param) in dst.iter_mut().zip(inst.shared.params) {
                    *slot = param.host_id();
                }
                *io_size = need;
                NO_ERR
            }
            PROP_PARAMETER_INFO if scope == SCOPE_GLOBAL => {
                let Some(param) = inst
                    .shared
                    .index_of(element)
                    .and_then(|i| inst.shared.param(i))
                else {
                    return K_AU_ERR_INVALID_PARAMETER;
                };
                let dst = &mut *(out_data as *mut AudioUnitParameterInfo);
                dst.name = [0; 52];
                for (d, b) in dst.name.iter_mut().zip(param.name.bytes().take(51)) {
                    *d = b as c_char;
                }
                dst.unit_name = ptr::null();
                dst.clump_id = 0;
                dst.cf_name_string = cf_str(param.name);
                let list = param.labels.len() > 1 && param.steps as usize + 1 == param.labels.len();
                // A switch is a checkbox; a choice of two named things is a
                // list like any other. Hosts ask for a list's names with
                // `PROP_PARAMETER_VALUE_STRINGS`; the "values have strings"
                // flag promises something else (any value as text on
                // request), and auval fails a unit that sets it without.
                let switch = param.labels == ["Off", "On"];
                dst.unit = if switch {
                    UNIT_BOOLEAN
                } else if list {
                    UNIT_INDEXED
                } else {
                    match param.unit {
                        Unit::None => UNIT_GENERIC,
                        Unit::Hz => UNIT_HZ,
                        Unit::Ms => UNIT_MS,
                        Unit::Db => UNIT_DB,
                    }
                };
                dst.min_value = param.min;
                dst.max_value = param.max;
                dst.default_value = param.default;
                dst.flags = FLAG_IS_READABLE
                    | FLAG_IS_WRITABLE
                    | FLAG_HAS_CF_NAME
                    | FLAG_CF_NAME_RELEASE
                    | if param.is_log() { FLAG_DISPLAY_LOG } else { 0 };
                *io_size = size_of::<AudioUnitParameterInfo>() as u32;
                NO_ERR
            }
            PROP_PARAMETER_VALUE_STRINGS if scope == SCOPE_GLOBAL => {
                let Some(labels) = labels_of(inst, element) else {
                    return K_AU_ERR_INVALID_PROPERTY;
                };
                let strings: Vec<CFStringRef> = labels.iter().map(|l| cf_str(l)).collect();
                let array = CFArrayCreate(
                    ptr::null(),
                    strings.as_ptr(),
                    strings.len() as isize,
                    &kCFTypeArrayCallBacks,
                );
                for string in strings {
                    CFRelease(string);
                }
                *(out_data as *mut CFTypeRef) = array;
                *io_size = size_of::<CFTypeRef>() as u32;
                NO_ERR
            }
            PROP_FACTORY_PRESETS if scope == SCOPE_GLOBAL && !inst.factory_presets.is_empty() => {
                // An array of pointers to AUPresets that live in the instance;
                // no callbacks, so the array neither retains nor frees them.
                let pointers: Vec<*const c_void> = inst
                    .factory_presets
                    .iter()
                    .map(|p| (p as *const AUPreset).cast())
                    .collect();
                *(out_data as *mut CFTypeRef) = CFArrayCreate(
                    ptr::null(),
                    pointers.as_ptr(),
                    pointers.len() as isize,
                    ptr::null(),
                );
                *io_size = size_of::<CFTypeRef>() as u32;
                NO_ERR
            }
            PROP_HOST_CALLBACKS if scope == SCOPE_GLOBAL => {
                let Ok(eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                let Some(host) = eng.host else {
                    return K_AU_ERR_INVALID_PROPERTY;
                };
                let size = (*io_size as usize).min(size_of::<HostCallbackInfo>());
                ptr::copy_nonoverlapping(
                    (&host as *const HostCallbackInfo).cast::<u8>(),
                    out_data.cast::<u8>(),
                    size,
                );
                *io_size = size as u32;
                NO_ERR
            }
            PROP_STREAM_FORMAT => {
                if !valid_bus(inputs(inst), scope, element) {
                    return K_AU_ERR_INVALID_ELEMENT;
                }
                let Ok(eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                let ch = if scope == SCOPE_INPUT {
                    eng.in_channels
                } else {
                    eng.out_channels
                };
                *(out_data as *mut AudioStreamBasicDescription) =
                    AudioStreamBasicDescription::stereo_f32(eng.sample_rate, ch);
                *io_size = size_of::<AudioStreamBasicDescription>() as u32;
                NO_ERR
            }
            PROP_PRESENT_PRESET if scope == SCOPE_GLOBAL => {
                let Ok(eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                *(out_data as *mut AUPreset) = AUPreset {
                    preset_number: eng.preset_number,
                    preset_name: cf_str(&eng.preset_name),
                };
                *io_size = size_of::<AUPreset>() as u32;
                NO_ERR
            }
            PROP_ELEMENT_COUNT => {
                let count = match scope {
                    SCOPE_GLOBAL | SCOPE_OUTPUT => 1u32,
                    SCOPE_INPUT => inputs(inst),
                    _ => return K_AU_ERR_INVALID_SCOPE,
                };
                *(out_data as *mut u32) = count;
                *io_size = size_of::<u32>() as u32;
                NO_ERR
            }
            PROP_LATENCY if scope == SCOPE_GLOBAL => {
                let Ok(eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                let latency = inst.shared.guard(0, || eng.processor.latency());
                let sec = latency as f64 / eng.sample_rate.max(1.0);
                *(out_data as *mut f64) = sec;
                *io_size = size_of::<f64>() as u32;
                NO_ERR
            }
            PROP_SUPPORTED_NUM_CHANNELS if scope == SCOPE_GLOBAL => {
                let configs: &[AUChannelInfo] = if inst.effect {
                    &[
                        AUChannelInfo {
                            in_channels: 2,
                            out_channels: 2,
                        },
                        AUChannelInfo {
                            in_channels: 1,
                            out_channels: 1,
                        },
                        AUChannelInfo {
                            in_channels: 1,
                            out_channels: 2,
                        },
                    ]
                } else {
                    &[AUChannelInfo {
                        in_channels: 0,
                        out_channels: 2,
                    }]
                };
                let bytes = std::mem::size_of_val(configs) as u32;
                if *io_size < bytes {
                    return K_AUDIO_PARAM_ERROR;
                }
                ptr::copy_nonoverlapping(
                    configs.as_ptr(),
                    out_data as *mut AUChannelInfo,
                    configs.len(),
                );
                *io_size = bytes;
                NO_ERR
            }
            PROP_MAX_FRAMES_PER_SLICE if scope == SCOPE_GLOBAL => {
                let Ok(eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                *(out_data as *mut u32) = eng.max_frames;
                *io_size = size_of::<u32>() as u32;
                NO_ERR
            }
            PROP_TAIL_TIME if scope == SCOPE_GLOBAL => {
                let Ok(eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                let tail = inst.shared.guard(0, || eng.processor.tail());
                *(out_data as *mut f64) = if tail == u32::MAX {
                    1.0e6
                } else {
                    f64::from(tail) / eng.sample_rate.max(1.0)
                };
                *io_size = size_of::<f64>() as u32;
                NO_ERR
            }
            PROP_BYPASS_EFFECT if scope == SCOPE_GLOBAL => {
                let Ok(eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                *(out_data as *mut u32) = u32::from(eng.bypass);
                *io_size = size_of::<u32>() as u32;
                NO_ERR
            }
            PROP_IN_PLACE_PROCESSING if scope == SCOPE_GLOBAL => {
                *(out_data as *mut u32) = 1;
                *io_size = size_of::<u32>() as u32;
                NO_ERR
            }
            PROP_MIDI_OUTPUT_INFO if scope == SCOPE_GLOBAL && inst.note_output => {
                // One output, by name. The array keeps the string.
                let name = cf_str("MIDI Out");
                *(out_data as *mut CFTypeRef) =
                    CFArrayCreate(ptr::null(), &name, 1, &kCFTypeArrayCallBacks);
                CFRelease(name);
                *io_size = size_of::<CFTypeRef>() as u32;
                NO_ERR
            }
            PROP_COCOA_UI if scope == SCOPE_GLOBAL && inst.editor.is_some() => {
                cocoa_ui::ensure_registered();
                let info = &mut *(out_data as *mut AudioUnitCocoaViewInfo);
                info.bundle_location = bundle_url();
                info.view_class = [cf_str(&cocoa_ui::factory_class_name().to_string_lossy())];
                *io_size = size_of::<AudioUnitCocoaViewInfo>() as u32;
                NO_ERR
            }
            PROP_SUPERB_CREATE_EDITOR if scope == SCOPE_GLOBAL => {
                let Some(make) = inst.editor else {
                    return K_AU_ERR_INVALID_PROPERTY;
                };
                let host = EditorHost::new(Arc::clone(&inst.shared));
                // The editor is the author's code too: a panic opens none.
                let Ok(view) = std::panic::catch_unwind(|| make(host)) else {
                    return K_AU_ERR_INVALID_PROPERTY;
                };
                let boxed: Box<Box<dyn EditorView>> = Box::new(view);
                *(out_data as *mut *mut c_void) = Box::into_raw(boxed) as *mut c_void;
                *io_size = size_of::<*mut c_void>() as u32;
                NO_ERR
            }
            _ => K_AU_ERR_INVALID_PROPERTY,
        }
    }

    unsafe extern "C" fn au_set_property<P: Processor>(
        self_: *mut c_void,
        id: AudioUnitPropertyID,
        scope: AudioUnitScope,
        element: AudioUnitElement,
        in_data: *const c_void,
        in_size: u32,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        match id {
            PROP_CLASS_INFO if scope == SCOPE_GLOBAL => {
                if in_data.is_null() || (in_size as usize) < size_of::<CFDictionaryRef>() {
                    return K_AUDIO_PARAM_ERROR;
                }
                let dict = *(in_data as *const CFDictionaryRef);
                if load_class_info(inst, dict) {
                    NO_ERR
                } else {
                    K_AU_ERR_INVALID_PROPERTY_VALUE
                }
            }
            PROP_MAKE_CONNECTION if scope == SCOPE_INPUT && element < inputs(inst) => {
                let Ok(mut eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                let slot = element as usize;
                if in_data.is_null() {
                    eng.connection[slot] = None;
                } else if (in_size as usize) >= size_of::<AudioUnitConnection>() {
                    let conn = *(in_data as *const AudioUnitConnection);
                    eng.connection[slot] = (!conn.source_audio_unit.is_null()).then_some(conn);
                } else {
                    return K_AUDIO_PARAM_ERROR;
                }
                NO_ERR
            }
            PROP_SAMPLE_RATE if matches!(scope, SCOPE_GLOBAL | SCOPE_INPUT | SCOPE_OUTPUT) => {
                if in_data.is_null() || (in_size as usize) < size_of::<f64>() {
                    return K_AUDIO_PARAM_ERROR;
                }
                let rate = *(in_data as *const f64);
                if rate <= 0.0 {
                    return K_AU_ERR_INVALID_PROPERTY_VALUE;
                }
                let Ok(mut eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                eng.sample_rate = rate;
                NO_ERR
            }
            PROP_STREAM_FORMAT => {
                if !valid_bus(inputs(inst), scope, element) {
                    return K_AU_ERR_INVALID_ELEMENT;
                }
                if in_data.is_null()
                    || (in_size as usize) < size_of::<AudioStreamBasicDescription>()
                {
                    return K_AUDIO_PARAM_ERROR;
                }
                let fmt = *(in_data as *const AudioStreamBasicDescription);
                if fmt.format_id != K_AUDIO_FORMAT_LINEAR_PCM
                    || fmt.bits_per_channel != 32
                    || fmt.channels_per_frame == 0
                    || fmt.channels_per_frame > 2
                    || fmt.sample_rate <= 0.0
                {
                    return K_AU_ERR_INVALID_PROPERTY_VALUE;
                }
                let Ok(mut eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                if eng.initialized {
                    return K_AU_ERR_INITIALIZED;
                }
                eng.sample_rate = fmt.sample_rate;
                if scope == SCOPE_INPUT && element == 1 {
                    // The side chain: any width is read as one or two planes.
                } else if scope == SCOPE_INPUT {
                    eng.in_channels = fmt.channels_per_frame;
                } else {
                    eng.out_channels = fmt.channels_per_frame;
                }
                drop(eng);
                notify_property(inst, PROP_STREAM_FORMAT, scope, element);
                NO_ERR
            }
            PROP_MAX_FRAMES_PER_SLICE if scope == SCOPE_GLOBAL => {
                if in_data.is_null() || (in_size as usize) < size_of::<u32>() {
                    return K_AUDIO_PARAM_ERROR;
                }
                let Ok(mut eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                if eng.initialized {
                    return K_AU_ERR_INITIALIZED;
                }
                eng.max_frames = (*(in_data as *const u32)).max(1);
                drop(eng);
                notify_property(inst, PROP_MAX_FRAMES_PER_SLICE, SCOPE_GLOBAL, 0);
                NO_ERR
            }
            PROP_BYPASS_EFFECT if scope == SCOPE_GLOBAL => {
                if in_data.is_null() || (in_size as usize) < size_of::<u32>() {
                    return K_AUDIO_PARAM_ERROR;
                }
                let Ok(mut eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                eng.bypass = *(in_data as *const u32) != 0;
                drop(eng);
                notify_property(inst, PROP_BYPASS_EFFECT, SCOPE_GLOBAL, 0);
                NO_ERR
            }
            PROP_SET_RENDER_CALLBACK if scope == SCOPE_INPUT && element < inputs(inst) => {
                let Ok(mut eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                let slot = element as usize;
                if in_data.is_null() {
                    eng.render_callback[slot] = None;
                } else if (in_size as usize) >= size_of::<AURenderCallbackStruct>() {
                    let cb = *(in_data as *const AURenderCallbackStruct);
                    eng.render_callback[slot] = cb.input_proc.map(|_| cb);
                } else {
                    return K_AUDIO_PARAM_ERROR;
                }
                NO_ERR
            }
            PROP_IN_PLACE_PROCESSING if scope == SCOPE_GLOBAL => NO_ERR,
            PROP_MIDI_OUTPUT_CALLBACK if scope == SCOPE_GLOBAL && inst.note_output => {
                let Ok(mut eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                if in_data.is_null() {
                    eng.midi_output = None;
                } else if (in_size as usize) >= size_of::<MidiOutput>() {
                    let output = *(in_data as *const MidiOutput);
                    eng.midi_output = output.callback.map(|_| output);
                } else {
                    return K_AUDIO_PARAM_ERROR;
                }
                NO_ERR
            }
            PROP_PRESENT_PRESET if scope == SCOPE_GLOBAL => {
                if in_data.is_null() || (in_size as usize) < size_of::<AUPreset>() {
                    return K_AUDIO_PARAM_ERROR;
                }
                let preset = *(in_data as *const AUPreset);
                if let Ok(mut eng) = inst.engine.lock() {
                    eng.preset_number = preset.preset_number;
                    eng.preset_name = cf_to_string(preset.preset_name).unwrap_or_default();
                }
                // A factory preset (number 0 and up) sets the parameters.
                if let Ok(number) = usize::try_from(preset.preset_number) {
                    if inst.shared.load_preset(number) {
                        if let Some(n) = inst.shared.notifier() {
                            n.rescan(&inst.shared);
                        }
                    }
                }
                notify_property(inst, PROP_PRESENT_PRESET, SCOPE_GLOBAL, 0);
                NO_ERR
            }
            PROP_HOST_CALLBACKS if scope == SCOPE_GLOBAL => {
                let Ok(mut eng) = inst.engine.lock() else {
                    return K_AUDIO_PARAM_ERROR;
                };
                if in_data.is_null() {
                    eng.host = None;
                } else {
                    // Older hosts pass fewer procs: the rest stay absent.
                    let mut host: HostCallbackInfo = std::mem::zeroed();
                    let size = (in_size as usize).min(size_of::<HostCallbackInfo>());
                    ptr::copy_nonoverlapping(
                        in_data.cast::<u8>(),
                        (&mut host as *mut HostCallbackInfo).cast::<u8>(),
                        size,
                    );
                    eng.host = Some(host);
                }
                NO_ERR
            }
            _ => K_AU_ERR_INVALID_PROPERTY,
        }
    }

    unsafe extern "C" fn au_get_parameter<P: Processor>(
        self_: *mut c_void,
        id: AudioUnitParameterID,
        scope: AudioUnitScope,
        _element: AudioUnitElement,
        out_value: *mut AudioUnitParameterValue,
    ) -> OSStatus {
        let (Some(inst), false) = ((self_ as *mut Instance<P>).as_ref(), out_value.is_null())
        else {
            return K_AUDIO_PARAM_ERROR;
        };
        if scope != SCOPE_GLOBAL {
            return K_AU_ERR_INVALID_SCOPE;
        }
        match inst.shared.index_of(id).and_then(|i| inst.shared.value(i)) {
            Some(v) => {
                *out_value = v;
                NO_ERR
            }
            None => K_AU_ERR_INVALID_PARAMETER,
        }
    }

    unsafe extern "C" fn au_set_parameter<P: Processor>(
        self_: *mut c_void,
        id: AudioUnitParameterID,
        scope: AudioUnitScope,
        _element: AudioUnitElement,
        value: AudioUnitParameterValue,
        _buffer_offset: u32,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        if scope != SCOPE_GLOBAL {
            return K_AU_ERR_INVALID_SCOPE;
        }
        let Some(index) = inst.shared.index_of(id) else {
            return K_AU_ERR_INVALID_PARAMETER;
        };
        inst.shared.store(index, value);
        inst.shared.stale.store(true, Ordering::Release);
        NO_ERR
    }

    unsafe extern "C" fn au_schedule_parameters<P: Processor>(
        self_: *mut c_void,
        events: *const AudioUnitParameterEvent,
        count: u32,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        if events.is_null() {
            return NO_ERR;
        }
        for i in 0..count as usize {
            let ev = &*events.add(i);
            if ev.scope != SCOPE_GLOBAL {
                continue;
            }
            if let Some(index) = inst.shared.index_of(ev.parameter) {
                // A ramp lands on its end value; the immediate form carries
                // its value second.
                let value = if ev.event_type == PARAMETER_EVENT_RAMPED {
                    ev.end
                } else {
                    ev.b
                };
                inst.shared.store(index, value);
                inst.shared.stale.store(true, Ordering::Release);
            }
        }
        NO_ERR
    }

    unsafe extern "C" fn au_midi_event<P: Processor>(
        self_: *mut c_void,
        status: u32,
        data1: u32,
        data2: u32,
        offset_sample_frame: u32,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        let Some(ev) = Event::from_midi(
            offset_sample_frame,
            (status & 0xFF) as u8,
            (data1 & 0x7F) as u8,
            (data2 & 0x7F) as u8,
        ) else {
            return NO_ERR;
        };
        if let Ok(mut eng) = inst.engine.try_lock() {
            if eng.events.len() < EVENT_CAPACITY {
                eng.events.push(ev);
            }
        }
        NO_ERR
    }

    unsafe extern "C" fn au_add_render_notify<P: Processor>(
        self_: *mut c_void,
        proc: *mut c_void,
        user_data: *mut c_void,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        if proc.is_null() {
            return K_AUDIO_PARAM_ERROR;
        }
        let Ok(mut eng) = inst.engine.lock() else {
            return K_AUDIO_PARAM_ERROR;
        };
        let Some(free) = eng.render_notifies.iter_mut().find(|n| n.is_none()) else {
            return K_AUDIO_PARAM_ERROR;
        };
        *free = Some(RenderNotify {
            proc: transmute::<*mut c_void, AURenderCallback>(proc),
            user_data,
        });
        NO_ERR
    }

    unsafe extern "C" fn au_remove_render_notify<P: Processor>(
        self_: *mut c_void,
        proc: *mut c_void,
        user_data: *mut c_void,
    ) -> OSStatus {
        let Some(inst) = (self_ as *mut Instance<P>).as_ref() else {
            return K_AUDIO_PARAM_ERROR;
        };
        if let Ok(mut eng) = inst.engine.lock() {
            for slot in eng.render_notifies.iter_mut() {
                if slot.is_some_and(|n| (n.proc as *mut c_void) == proc && n.user_data == user_data)
                {
                    *slot = None;
                }
            }
        }
        NO_ERR
    }

    unsafe extern "C" fn au_render<P: Processor>(
        self_: *mut c_void,
        io_action_flags: *mut u32,
        in_time_stamp: *const AudioTimeStamp,
        in_output_bus: u32,
        in_frames: u32,
        io_data: *mut AudioBufferList,
    ) -> OSStatus {
        let (Some(inst), false) = ((self_ as *mut Instance<P>).as_ref(), io_data.is_null()) else {
            return K_AUDIO_PARAM_ERROR;
        };
        if in_output_bus != 0 {
            return K_AU_ERR_INVALID_ELEMENT;
        }
        let Ok(mut eng) = inst.engine.try_lock() else {
            return NO_ERR;
        };
        if !eng.initialized {
            return K_AU_ERR_UNINITIALIZED;
        }
        if in_frames > eng.max_frames {
            return K_AU_ERR_TOO_MANY_FRAMES;
        }

        let frames = in_frames as usize;
        {
            let n_bufs = (*io_data).number_buffers as usize;
            let bufs = slice::from_raw_parts_mut((*io_data).buffers.as_mut_ptr(), n_bufs);
            for (i, b) in bufs.iter_mut().take(2).enumerate() {
                if b.data.is_null() {
                    b.data = eng.scratch[i].as_mut_ptr().cast();
                    b.data_byte_size = (frames * size_of::<f32>()) as u32;
                }
            }
        }
        let (callbacks, connections, notifies) =
            (eng.render_callback, eng.connection, eng.render_notifies);
        let side = if inst.sidechain {
            [eng.side[0].as_mut_ptr(), eng.side[1].as_mut_ptr()]
        } else {
            [ptr::null_mut(); 2]
        };
        drop(eng);
        let flags_in = if io_action_flags.is_null() {
            0
        } else {
            *io_action_flags
        };
        let notify = |flags: u32| {
            for n in notifies.iter().flatten() {
                let mut flags = flags;
                let _ = (n.proc)(
                    n.user_data,
                    &mut flags,
                    in_time_stamp,
                    in_output_bus,
                    in_frames,
                    io_data,
                );
            }
        };
        notify(flags_in | (1 << 2));
        if inst.effect {
            let status = pull(
                callbacks[0],
                connections[0],
                flags_in,
                in_time_stamp,
                0,
                in_frames,
                io_data,
            );
            if status != NO_ERR {
                return status;
            }
        }
        // The side chain: pulled into the unit's own buffers; silence when
        // nothing is connected or the pull fails.
        let mut side_ok = false;
        if inst.sidechain && !side[0].is_null() {
            #[repr(C)]
            struct TwoBuffers {
                number_buffers: u32,
                buffers: [AudioBuffer; 2],
            }
            let bytes = (frames * size_of::<f32>()) as u32;
            let mut list = TwoBuffers {
                number_buffers: 2,
                buffers: [
                    AudioBuffer {
                        number_channels: 1,
                        data_byte_size: bytes,
                        data: side[0].cast(),
                    },
                    AudioBuffer {
                        number_channels: 1,
                        data_byte_size: bytes,
                        data: side[1].cast(),
                    },
                ],
            };
            if callbacks[1].is_some() || connections[1].is_some() {
                side_ok = pull(
                    callbacks[1],
                    connections[1],
                    flags_in,
                    in_time_stamp,
                    1,
                    in_frames,
                    (&mut list as *mut TwoBuffers).cast(),
                ) == NO_ERR;
            }
            // A pull may point the buffers elsewhere; read them where they are.
            let planes = [list.buffers[0].data, list.buffers[1].data];
            if side_ok && planes.iter().all(|p| !p.is_null()) {
                for (c, plane) in planes.iter().enumerate() {
                    if *plane != side[c].cast() {
                        ptr::copy_nonoverlapping(plane.cast::<f32>(), side[c], frames);
                    }
                }
            } else {
                side_ok = false;
            }
        }
        let Ok(mut guard) = inst.engine.try_lock() else {
            return NO_ERR;
        };
        let eng = &mut *guard;

        if inst.shared.stale.swap(false, Ordering::Acquire) {
            for index in 0..inst.shared.params.len() as u32 {
                if let Some(value) = inst.shared.value(index) {
                    if eng.events.len() < EVENT_CAPACITY {
                        eng.events.push(Event::Param {
                            frame: 0,
                            id: index,
                            value,
                        });
                    }
                }
            }
        }
        // MIDI arrived through its own calls, parameters just now: in order.
        sort_by_frame(&mut eng.events);
        if let Some(now) = eng.host.as_ref().and_then(|h| transport_of(h)) {
            eng.processor.transport(now);
        }
        if inst.sidechain {
            if !side_ok {
                eng.side[0][..frames].fill(0.0);
                eng.side[1][..frames].fill(0.0);
            }
            let planes: [&[f32]; 2] = [&eng.side[0][..frames], &eng.side[1][..frames]];
            eng.processor.side_input(&planes);
        }

        let n_bufs = (*io_data).number_buffers as usize;
        let bufs = slice::from_raw_parts_mut((*io_data).buffers.as_mut_ptr(), n_bufs);
        let (p0, p1) = if n_bufs >= 2 {
            let (left_b, right_b) = bufs.split_at_mut(1);
            let l = (!left_b[0].data.is_null()
                && (left_b[0].data_byte_size as usize) >= frames * size_of::<f32>())
            .then(|| slice::from_raw_parts_mut(left_b[0].data as *mut f32, frames));
            let r = (!right_b[0].data.is_null()
                && (right_b[0].data_byte_size as usize) >= frames * size_of::<f32>())
            .then(|| slice::from_raw_parts_mut(right_b[0].data as *mut f32, frames));
            (l, r)
        } else if let Some(b) = bufs.first_mut() {
            let l = (!b.data.is_null() && (b.data_byte_size as usize) >= frames * size_of::<f32>())
                .then(|| slice::from_raw_parts_mut(b.data as *mut f32, frames));
            (l, None)
        } else {
            (None, None)
        };

        let events = &mut eng.events;
        let processor = &mut eng.processor;
        let notes = &mut eng.notes;
        let shared = &inst.shared;
        notes.start(frames);
        if (inst.note_output || !inst.effect) && eng.was_bypassed != eng.bypass {
            // Going in, the plugin forgets its keys, as it will not see them
            // let go; either way the notes it sent end, as whoever started
            // them will not end them.
            if eng.bypass {
                shared.guard((), || processor.reset());
            }
            notes.release_all(0);
        }
        eng.was_bypassed = eng.bypass;
        if eng.bypass {
            // Nothing is processed, but the parameters still move: the
            // plugin comes back with the values the host shows.
            for event in events.iter() {
                if let Event::Param { id, value, .. } = *event {
                    shared.guard((), || {
                        processor.set_param(id, value);
                    });
                } else if inst.note_effect {
                    notes.send(*event);
                }
            }
            // So do an instrument's pedals, wheels and pressure: a sustain
            // pedal that comes up now must not hold the notes played later.
            // A block of no frames takes them in and renders nothing.
            if !inst.effect && !inst.note_effect {
                events.retain(|event| {
                    matches!(
                        event,
                        Event::Controller { .. } | Event::PitchBend { .. } | Event::Pressure { .. }
                    )
                });
                if !events.is_empty() {
                    shared.guard((), || {
                        let mut unheard = NoteOutput::default();
                        processor.process_notes(&mut [&mut [], &mut []], events, &mut unheard);
                    });
                }
            }
        }
        if eng.bypass && !inst.effect {
            // No input to let through: silence.
            for plane in [p0, p1].into_iter().flatten() {
                plane.fill(0.0);
            }
            shared.record_peak(0, 0.0);
            shared.record_peak(1, 0.0);
        } else if !eng.bypass {
            let mut ran = true;
            match (p0, p1) {
                (Some(left), Some(right)) => {
                    if !inst.effect {
                        left.fill(0.0);
                        right.fill(0.0);
                    }
                    ran = shared.guard(false, || {
                        processor.process_notes(&mut [&mut *left, &mut *right], events, notes);
                        true
                    });
                    if !ran {
                        left.fill(0.0);
                        right.fill(0.0);
                    }
                    shared.record_peak(0, peak_of(left));
                    shared.record_peak(1, peak_of(right));
                }
                (Some(left), None) => {
                    if !inst.effect {
                        left.fill(0.0);
                    }
                    ran = shared.guard(false, || {
                        processor.process_notes(&mut [&mut *left], events, notes);
                        true
                    });
                    if !ran {
                        left.fill(0.0);
                    }
                    let p = peak_of(left);
                    shared.record_peak(0, p);
                    shared.record_peak(1, p);
                }
                _ if inst.note_output => {
                    // No audio buffers. Notes still need time to pass.
                    let plane = &mut eng.scratch[0][..frames];
                    ran = shared.guard(false, || {
                        processor.process_notes(&mut [plane], events, notes);
                        true
                    });
                }
                _ => {
                    shared.guard((), || processor.process(&mut [], events));
                }
            }
            if !ran {
                notes.release_all(0);
            }
        } else if let (Some(left), Some(right)) = (p0, p1) {
            shared.record_peak(0, peak_of(left));
            shared.record_peak(1, peak_of(right));
        }
        if eng.bypass {
            shared.clear_meters();
        } else {
            shared.publish(&eng.processor);
        }
        eng.events.clear();
        if let Some(output) = eng.midi_output {
            if let (Ok(mut packets), Some(callback)) = (inst.packets.try_lock(), output.callback) {
                let count = write_packets(&mut packets, eng.notes.events());
                drop(guard);
                if count > 0 {
                    callback(output.user_data, in_time_stamp, 0, packets.as_ptr().cast());
                }
            }
        }
        notify(flags_in | (1 << 3));
        NO_ERR
    }

    /// Pulls input `element` through the host's render callback or the
    /// unit connected to it.
    unsafe fn pull(
        callback: Option<AURenderCallbackStruct>,
        connection: Option<AudioUnitConnection>,
        flags: u32,
        time: *const AudioTimeStamp,
        element: u32,
        frames: u32,
        data: *mut AudioBufferList,
    ) -> OSStatus {
        let mut flags = flags;
        if let Some(func) = callback.and_then(|cb| cb.input_proc.map(|f| (f, cb))) {
            let (f, cb) = func;
            f(
                cb.input_proc_ref_con,
                &mut flags,
                time,
                element,
                frames,
                data,
            )
        } else if let Some(conn) = connection {
            AudioUnitRender(
                conn.source_audio_unit,
                &mut flags,
                time,
                conn.source_output_number,
                frames,
                data,
            )
        } else {
            K_AU_ERR_NO_CONNECTION
        }
    }

    /// Input elements: none for an instrument, the main input for an
    /// effect, and a side chain beside it when the effect takes one.
    fn inputs<P: Processor>(inst: &Instance<P>) -> u32 {
        u32::from(inst.effect) + u32::from(inst.sidechain)
    }

    fn valid_bus(inputs: u32, scope: AudioUnitScope, element: AudioUnitElement) -> bool {
        match scope {
            SCOPE_OUTPUT => element == 0,
            SCOPE_INPUT => element < inputs,
            _ => false,
        }
    }

    /// The labels of the list parameter the host calls `id`.
    fn labels_of<P: Processor>(inst: &Instance<P>, id: u32) -> Option<&'static [&'static str]> {
        let param = inst.shared.param(inst.shared.index_of(id)?)?;
        (param.labels.len() > 1).then_some(param.labels)
    }

    unsafe fn cf_str(text: &str) -> CFStringRef {
        CFStringCreateWithBytes(
            ptr::null(),
            text.as_ptr(),
            text.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    }

    unsafe fn cf_to_string(s: CFStringRef) -> Option<String> {
        if s.is_null() {
            return None;
        }
        let mut buf = [0i8; 256];
        if CFStringGetCString(
            s,
            buf.as_mut_ptr(),
            buf.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
        ) != 0
        {
            Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
        } else {
            None
        }
    }

    unsafe fn cf_i32(val: i32) -> CFNumberRef {
        CFNumberCreate(
            ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            (&val as *const i32).cast(),
        )
    }

    unsafe fn make_class_info<P: Processor>(inst: &Instance<P>) -> CFDictionaryRef {
        let dict = CFDictionaryCreateMutable(
            ptr::null(),
            8,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        let set = |key: &str, val: CFTypeRef| {
            let k = cf_str(key);
            CFDictionarySetValue(dict, k, val);
            CFRelease(k);
            CFRelease(val);
        };
        set("version", cf_i32(0));
        set("type", cf_i32(inst.desc.component_type as i32));
        set("subtype", cf_i32(inst.desc.component_sub_type as i32));
        set(
            "manufacturer",
            cf_i32(inst.desc.component_manufacturer as i32),
        );
        let preset_name = inst
            .engine
            .lock()
            .ok()
            .map(|e| e.preset_name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| inst.shared.info.name.to_string());
        set("name", cf_str(&preset_name));
        let bytes = inst.shared.state_bytes();
        let data = CFDataCreate(ptr::null(), bytes.as_ptr(), bytes.len() as isize);
        set("data", data);
        dict as CFDictionaryRef
    }

    unsafe fn load_class_info<P: Processor>(inst: &Instance<P>, dict: CFDictionaryRef) -> bool {
        if dict.is_null() {
            return false;
        }
        let nkey = cf_str("name");
        let nval = CFDictionaryGetValue(dict, nkey);
        CFRelease(nkey);
        if let Some(name) = cf_to_string(nval) {
            if let Ok(mut eng) = inst.engine.lock() {
                eng.preset_name = name;
            }
        }
        let key = cf_str("data");
        let val = CFDictionaryGetValue(dict, key);
        CFRelease(key);
        if val.is_null() {
            return false;
        }
        let len = CFDataGetLength(val);
        let ptr = CFDataGetBytePtr(val);
        if len <= 0 || ptr.is_null() {
            return false;
        }
        let bytes = slice::from_raw_parts(ptr, len as usize);
        inst.shared.load_state_bytes(bytes)
    }

    /// Returns a retained `CFURLRef` pointing to the `.component` bundle
    /// containing this binary (resolved via `dladdr`), falling back to `/`.
    unsafe fn bundle_url() -> CFURLRef {
        let mut info: DlInfo = std::mem::zeroed();
        let path =
            if dladdr(bundle_url as *const c_void, &mut info) != 0 && !info.dli_fname.is_null() {
                let fname = CStr::from_ptr(info.dli_fname).to_string_lossy();
                let p = std::path::Path::new(fname.as_ref());
                let candidate = p
                    .parent()
                    .and_then(|d| d.parent())
                    .and_then(|d| d.parent())
                    .filter(|d| d.extension().is_some_and(|e| e == "component"))
                    .unwrap_or_else(|| p.parent().unwrap_or(p));
                candidate.to_string_lossy().into_owned()
            } else {
                "/".to_string()
            };
        let cf_path = cf_str(&path);
        let url = CFURLCreateWithFileSystemPath(ptr::null(), cf_path, K_CF_URL_POSIX_PATH_STYLE, 1);
        CFRelease(cf_path);
        url
    }

    /// Dynamic Objective-C `AUCocoaUIBase` factory + `NSView` subclass that
    /// hosts any [`EditorView`] inside an AUv2 host window.
    pub(crate) mod cocoa_ui {
        use super::*;
        use std::ffi::{CStr, CString};

        /// A class name of this plugin's own.
        ///
        /// Objective-C class names are shared by the whole process, and a
        /// DAW can have several Superb plugins loaded. Under one name, the
        /// second would get the first one's class and run its code. The
        /// address of something in this binary tells them apart.
        fn own_name(base: &str) -> CString {
            let here = ptr::addr_of!(REGISTER) as usize;
            CString::new(format!("{base}_{here:x}")).unwrap_or_default()
        }

        /// The class the host asks for the editor's view.
        pub fn factory_class_name() -> CString {
            own_name("SuperbAUCocoaViewFactory")
        }

        fn view_class_name() -> CString {
            own_name("SuperbAUNsView")
        }

        const IVAR_VIEW_PTR: &CStr = c"_superbEditorView";

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct NSPoint {
            x: f64,
            y: f64,
        }

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct NSSize {
            width: f64,
            height: f64,
        }

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct NSRect {
            origin: NSPoint,
            size: NSSize,
        }

        #[repr(C)]
        struct ObjcSuper {
            receiver: *mut c_void,
            super_class: *const c_void,
        }

        #[link(name = "AppKit", kind = "framework")]
        extern "C" {}

        #[link(name = "objc")]
        extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn objc_allocateClassPair(
                superclass: *mut c_void,
                name: *const c_char,
                extra_bytes: usize,
            ) -> *mut c_void;
            fn objc_registerClassPair(cls: *mut c_void);
            fn class_addMethod(
                cls: *mut c_void,
                sel: *const c_void,
                imp: *const c_void,
                types: *const c_char,
            ) -> u8;
            fn class_addIvar(
                cls: *mut c_void,
                name: *const c_char,
                size: usize,
                alignment: u8,
                types: *const c_char,
            ) -> u8;
            fn class_getInstanceVariable(cls: *const c_void, name: *const c_char) -> *const c_void;
            fn object_getClass(obj: *mut c_void) -> *const c_void;
            fn class_getSuperclass(cls: *const c_void) -> *const c_void;
            fn ivar_getOffset(ivar: *const c_void) -> isize;
            fn sel_registerName(name: *const c_char) -> *const c_void;
            fn objc_msgSend();
            fn objc_msgSendSuper();
        }

        unsafe fn ivar_slot(obj: *mut c_void) -> *mut *mut c_void {
            let cls = object_getClass(obj);
            let ivar = class_getInstanceVariable(cls, IVAR_VIEW_PTR.as_ptr());
            let offset = ivar_getOffset(ivar);
            (obj as *mut u8).offset(offset) as *mut *mut c_void
        }

        unsafe extern "C" fn factory_interface_version(
            _self: *mut c_void,
            _cmd: *const c_void,
        ) -> u32 {
            0
        }

        unsafe extern "C" fn factory_description(
            _self: *mut c_void,
            _cmd: *const c_void,
        ) -> CFStringRef {
            cf_str("Superb Editor")
        }

        unsafe extern "C" fn factory_ui_view(
            _self: *mut c_void,
            _cmd: *const c_void,
            audio_unit: AudioUnit,
            _preferred_size: NSSize,
        ) -> *mut c_void {
            let mut raw_box: *mut c_void = ptr::null_mut();
            let mut size = size_of::<*mut c_void>() as u32;
            let status = AudioUnitGetProperty(
                audio_unit,
                PROP_SUPERB_CREATE_EDITOR,
                SCOPE_GLOBAL,
                0,
                (&mut raw_box as *mut *mut c_void).cast(),
                &mut size,
            );
            if status != NO_ERR || raw_box.is_null() {
                return ptr::null_mut();
            }
            let view_box = &mut *(raw_box as *mut Box<dyn EditorView>);
            let (w, h) = view_box.size();
            let cls = objc_getClass(view_class_name().as_ptr());
            let alloc_fn: unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void =
                transmute(objc_msgSend as *const ());
            let init_fn: unsafe extern "C" fn(*mut c_void, *const c_void, NSRect) -> *mut c_void =
                transmute(objc_msgSend as *const ());
            let ns_view = alloc_fn(cls, sel_registerName(c"alloc".as_ptr()));
            let frame = NSRect {
                origin: NSPoint { x: 0.0, y: 0.0 },
                size: NSSize {
                    width: f64::from(w),
                    height: f64::from(h),
                },
            };
            let ns_view = init_fn(ns_view, sel_registerName(c"initWithFrame:".as_ptr()), frame);
            if ns_view.is_null() {
                drop(Box::from_raw(raw_box as *mut Box<dyn EditorView>));
                return ptr::null_mut();
            }
            let attached = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                view_box.attach(ParentWindow::NsView(ns_view))
            }))
            .unwrap_or_else(|_| Err("the editor panicked while attaching".into()));
            if let Err(e) = attached {
                log::warn!("superb au editor attach failed: {e}");
                drop(Box::from_raw(raw_box as *mut Box<dyn EditorView>));
                let release_fn: unsafe extern "C" fn(*mut c_void, *const c_void) =
                    transmute(objc_msgSend as *const ());
                release_fn(ns_view, sel_registerName(c"release".as_ptr()));
                return ptr::null_mut();
            }
            *ivar_slot(ns_view) = raw_box;
            let autorelease_fn: unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void =
                transmute(objc_msgSend as *const ());
            autorelease_fn(ns_view, sel_registerName(c"autorelease".as_ptr()))
        }

        unsafe extern "C" fn view_is_flipped(_self: *mut c_void, _cmd: *const c_void) -> i8 {
            1
        }

        unsafe extern "C" fn view_set_frame_size(
            self_: *mut c_void,
            cmd: *const c_void,
            size: NSSize,
        ) {
            let mut sup = ObjcSuper {
                receiver: self_,
                super_class: class_getSuperclass(object_getClass(self_)),
            };
            let super_fn: unsafe extern "C" fn(*mut ObjcSuper, *const c_void, NSSize) =
                transmute(objc_msgSendSuper as *const ());
            super_fn(&mut sup, cmd, size);
            let raw = *ivar_slot(self_);
            if !raw.is_null() {
                let view = &mut *(raw as *mut Box<dyn EditorView>);
                let (w, h) = (size.width.max(1.0) as u32, size.height.max(1.0) as u32);
                // A panic must not unwind into AppKit.
                let _ =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view.resize(w, h)));
            }
        }

        unsafe extern "C" fn view_will_move_to_superview(
            self_: *mut c_void,
            cmd: *const c_void,
            new_superview: *mut c_void,
        ) {
            let mut sup = ObjcSuper {
                receiver: self_,
                super_class: class_getSuperclass(object_getClass(self_)),
            };
            let super_fn: unsafe extern "C" fn(*mut ObjcSuper, *const c_void, *mut c_void) =
                transmute(objc_msgSendSuper as *const ());
            super_fn(&mut sup, cmd, new_superview);
            if new_superview.is_null() {
                let raw = *ivar_slot(self_);
                if !raw.is_null() {
                    let view = &mut *(raw as *mut Box<dyn EditorView>);
                    let _ =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view.detach()));
                }
            }
        }

        unsafe extern "C" fn view_dealloc(self_: *mut c_void, cmd: *const c_void) {
            let slot = ivar_slot(self_);
            let raw = *slot;
            *slot = ptr::null_mut();
            if !raw.is_null() {
                let mut boxed = Box::from_raw(raw as *mut Box<dyn EditorView>);
                boxed.detach();
                drop(boxed);
            }
            let mut sup = ObjcSuper {
                receiver: self_,
                super_class: class_getSuperclass(object_getClass(self_)),
            };
            let super_fn: unsafe extern "C" fn(*mut ObjcSuper, *const c_void) =
                transmute(objc_msgSendSuper as *const ());
            super_fn(&mut sup, cmd);
        }

        static REGISTER: Once = Once::new();

        pub fn ensure_registered() {
            REGISTER.call_once(|| unsafe {
                let name = view_class_name();
                if objc_getClass(name.as_ptr()).is_null() {
                    let ns_view = objc_getClass(c"NSView".as_ptr());
                    let cls = objc_allocateClassPair(ns_view, name.as_ptr(), 0);
                    if !cls.is_null() {
                        class_addIvar(
                            cls,
                            IVAR_VIEW_PTR.as_ptr(),
                            size_of::<*mut c_void>(),
                            size_of::<*mut c_void>().trailing_zeros() as u8,
                            c"^v".as_ptr(),
                        );
                        class_addMethod(
                            cls,
                            sel_registerName(c"isFlipped".as_ptr()),
                            view_is_flipped as *const c_void,
                            c"c@:".as_ptr(),
                        );
                        class_addMethod(
                            cls,
                            sel_registerName(c"setFrameSize:".as_ptr()),
                            view_set_frame_size as *const c_void,
                            c"v@:{CGSize=dd}".as_ptr(),
                        );
                        class_addMethod(
                            cls,
                            sel_registerName(c"viewWillMoveToSuperview:".as_ptr()),
                            view_will_move_to_superview as *const c_void,
                            c"v@:@".as_ptr(),
                        );
                        class_addMethod(
                            cls,
                            sel_registerName(c"dealloc".as_ptr()),
                            view_dealloc as *const c_void,
                            c"v@:".as_ptr(),
                        );
                        objc_registerClassPair(cls);
                    }
                }
                let name = factory_class_name();
                if objc_getClass(name.as_ptr()).is_null() {
                    let ns_obj = objc_getClass(c"NSObject".as_ptr());
                    let cls = objc_allocateClassPair(ns_obj, name.as_ptr(), 0);
                    if !cls.is_null() {
                        class_addMethod(
                            cls,
                            sel_registerName(c"interfaceVersion".as_ptr()),
                            factory_interface_version as *const c_void,
                            c"I@:".as_ptr(),
                        );
                        class_addMethod(
                            cls,
                            sel_registerName(c"description".as_ptr()),
                            factory_description as *const c_void,
                            c"@@:".as_ptr(),
                        );
                        class_addMethod(
                            cls,
                            sel_registerName(c"uiViewForAudioUnit:withSize:".as_ptr()),
                            factory_ui_view as *const c_void,
                            c"@@:^v{CGSize=dd}".as_ptr(),
                        );
                        objc_registerClassPair(cls);
                    }
                }
            });
        }
    }

    #[cfg(test)]
    pub(crate) mod test_helpers {
        use super::*;
        use crate::audio::realtime::assert_no_alloc;
        use crate::plugin::note_effect::fixture::Fifths;
        use crate::plugin::NoteFx;

        /// Reads a packet list back: the frame and bytes of each packet.
        unsafe extern "C" fn take_midi(
            user_data: *mut c_void,
            _time: *const AudioTimeStamp,
            output: u32,
            packets: *const c_void,
        ) -> OSStatus {
            assert_eq!(output, 0);
            let heard = &mut *user_data.cast::<Vec<(u64, Vec<u8>)>>();
            let bytes = packets.cast::<u8>();
            let mut at = 4;
            for _ in 0..packets.cast::<u32>().read() {
                let frame = bytes.add(at).cast::<u64>().read_unaligned();
                let length = usize::from(bytes.add(at + 8).cast::<u16>().read_unaligned());
                heard.push((
                    frame,
                    slice::from_raw_parts(bytes.add(at + 10), length).to_vec(),
                ));
                at += 10 + length;
                if cfg!(target_arch = "aarch64") {
                    at = at.next_multiple_of(4);
                }
            }
            NO_ERR
        }

        /// Renders `frames` with no audio buffers.
        unsafe fn render_notes(raw: *mut c_void, frames: u32) {
            let mut list = AudioBufferList {
                number_buffers: 0,
                buffers: [AudioBuffer {
                    number_channels: 0,
                    data_byte_size: 0,
                    data: ptr::null_mut(),
                }],
            };
            let time: AudioTimeStamp = std::mem::zeroed();
            assert_eq!(
                au_render::<NoteFx<Fifths>>(raw, ptr::null_mut(), &time, 0, frames, &mut list),
                NO_ERR
            );
        }

        unsafe fn bypass<P: Processor>(raw: *mut c_void, on: u32) {
            let on: *const u32 = &on;
            assert_eq!(
                au_set_property::<P>(raw, PROP_BYPASS_EFFECT, SCOPE_GLOBAL, 0, on.cast(), 4),
                NO_ERR
            );
        }

        pub unsafe fn exercise_note_output() {
            type Unit = NoteFx<Fifths>;
            let raw = factory::<Unit>(ptr::null(), None);
            assert_eq!(au_open::<Unit>(raw, ptr::null_mut()), NO_ERR);
            let mut names: CFTypeRef = ptr::null();
            let mut size = size_of::<CFTypeRef>() as u32;
            assert_eq!(
                au_get_property::<Unit>(
                    raw,
                    PROP_MIDI_OUTPUT_INFO,
                    SCOPE_GLOBAL,
                    0,
                    (&mut names as *mut CFTypeRef).cast(),
                    &mut size,
                ),
                NO_ERR
            );
            assert!(!names.is_null());
            CFRelease(names);

            let mut heard: Vec<(u64, Vec<u8>)> = Vec::new();
            let user_data: *mut Vec<(u64, Vec<u8>)> = &mut heard;
            let output = MidiOutput {
                callback: Some(take_midi),
                user_data: user_data.cast(),
            };
            let bypass = |on| bypass::<Unit>(raw, on);
            assert_eq!(
                au_set_property::<Unit>(
                    raw,
                    PROP_MIDI_OUTPUT_CALLBACK,
                    SCOPE_GLOBAL,
                    0,
                    (&output as *const MidiOutput).cast(),
                    size_of::<MidiOutput>() as u32,
                ),
                NO_ERR
            );
            assert_eq!(au_initialize::<Unit>(raw), NO_ERR);
            let midi = |status, first, second, frame| {
                assert_eq!(
                    au_midi_event::<Unit>(raw, status, first, second, frame),
                    NO_ERR
                );
            };
            let take = || std::mem::take(&mut *user_data);

            // A fifth above, where the key is; a controller as it came, and
            // pressure, two bytes long, before the note after it.
            midi(0xB0, 1, 127, 8);
            midi(0xD2, 127, 0, 16);
            midi(0x90, 60, 127, 32);
            render_notes(raw, 128);
            assert_eq!(
                take(),
                [
                    (8, vec![0xB0, 1, 127]),
                    (16, vec![0xD2, 127]),
                    (32, vec![0x90, 67, 127])
                ]
            );
            // A hundred frames long: into the next block.
            render_notes(raw, 128);
            assert_eq!(take(), [(4, vec![0x80, 67, 0])]);

            // A reset ends what sounds.
            midi(0x90, 62, 127, 100);
            render_notes(raw, 128);
            assert_eq!(take(), [(100, vec![0x90, 69, 127])]);
            assert_eq!(au_reset::<Unit>(raw, SCOPE_GLOBAL, 0), NO_ERR);
            render_notes(raw, 128);
            assert_eq!(take(), [(0, vec![0x80, 69, 0])]);

            // So does bypass, which lets keys through as they are.
            midi(0x90, 62, 127, 100);
            render_notes(raw, 128);
            take();
            bypass(1);
            midi(0x90, 40, 127, 5);
            render_notes(raw, 128);
            assert_eq!(take(), [(0, vec![0x80, 69, 0]), (5, vec![0x90, 40, 127])]);
            bypass(0);
            render_notes(raw, 128);
            assert_eq!(take(), [(0, vec![0x80, 40, 0])]);
            render_notes(raw, 128);
            assert_eq!(take(), []);

            assert_eq!(au_uninitialize::<Unit>(raw), NO_ERR);
            assert_eq!(au_close::<Unit>(raw), NO_ERR);
        }

        /// The effect's input: every sample 1.
        unsafe extern "C" fn ones(
            _user_data: *mut c_void,
            _flags: *mut u32,
            _time: *const AudioTimeStamp,
            _bus: u32,
            frames: u32,
            data: *mut AudioBufferList,
        ) -> OSStatus {
            let buffers = (*data).buffers.as_mut_ptr();
            for i in 0..(*data).number_buffers as usize {
                let plane = (*buffers.add(i)).data.cast::<f32>();
                slice::from_raw_parts_mut(plane, frames as usize).fill(1.0);
            }
            NO_ERR
        }

        /// Renders 64 frames in stereo and returns the last one, on the left.
        unsafe fn render_last<P: Processor>(raw: *mut c_void) -> f32 {
            // Not silence: what a host's buffers hold is anything.
            let mut planes = [[9.0f32; 64]; 2];
            render_into::<P>(raw, planes.each_mut().map(|plane| plane.as_mut_ptr()))
        }

        /// [`render_last`] into the buffers the unit lends.
        unsafe fn render_last_lent<P: Processor>(raw: *mut c_void) -> f32 {
            render_into::<P>(raw, [ptr::null_mut(); 2])
        }

        unsafe fn render_into<P: Processor>(raw: *mut c_void, planes: [*mut f32; 2]) -> f32 {
            #[repr(C)]
            struct Stereo {
                number_buffers: u32,
                buffers: [AudioBuffer; 2],
            }
            let mut list = Stereo {
                number_buffers: 2,
                buffers: planes.map(|plane| AudioBuffer {
                    number_channels: 1,
                    data_byte_size: size_of::<[f32; 64]>() as u32,
                    data: plane.cast(),
                }),
            };
            let time: AudioTimeStamp = std::mem::zeroed();
            let data = (&mut list as *mut Stereo).cast();
            let status =
                assert_no_alloc(|| au_render::<P>(raw, ptr::null_mut(), &time, 0, 64, data));
            assert_eq!(status, NO_ERR);
            list.buffers[0].data.cast::<f32>().add(63).read()
        }

        /// Plays `before`, sends `during` while the instrument is bypassed
        /// and `after` once it is not, each as status and two data bytes.
        /// Returns the output of the four blocks: before, bypassed into the
        /// host's buffers, bypassed into the unit's own, and after.
        pub unsafe fn exercise_midi_while_bypassed<P: Processor + Default + 'static>(
            before: &[[u32; 3]],
            during: &[[u32; 3]],
            after: &[[u32; 3]],
        ) -> [f32; 4] {
            let raw = factory::<P>(ptr::null(), None);
            assert_eq!(au_open::<P>(raw, ptr::null_mut()), NO_ERR);
            assert_eq!(au_initialize::<P>(raw), NO_ERR);
            let send = |events: &[[u32; 3]]| {
                for &[status, first, second] in events {
                    assert_eq!(au_midi_event::<P>(raw, status, first, second, 0), NO_ERR);
                }
            };
            send(before);
            // Leaves the sound in the unit's own buffers too.
            let heard = render_last_lent::<P>(raw);
            bypass::<P>(raw, 1);
            send(during);
            let bypassed = render_last::<P>(raw);
            let lent = render_last_lent::<P>(raw);
            bypass::<P>(raw, 0);
            send(after);
            let last = render_last::<P>(raw);

            assert_eq!(au_uninitialize::<P>(raw), NO_ERR);
            assert_eq!(au_close::<P>(raw), NO_ERR);
            [heard, bypassed, lent, last]
        }

        /// Turns the first parameter from 1 to a quarter while `P` is
        /// bypassed. Returns the output before and after the bypass.
        pub unsafe fn exercise_parameter_while_bypassed<P: Processor + Default + 'static>(
        ) -> (f32, f32) {
            let raw = factory::<P>(ptr::null(), None);
            assert_eq!(au_open::<P>(raw, ptr::null_mut()), NO_ERR);
            if (*raw.cast::<Instance<P>>()).effect {
                let input = AURenderCallbackStruct {
                    input_proc: Some(ones),
                    input_proc_ref_con: ptr::null_mut(),
                };
                let size = size_of::<AURenderCallbackStruct>() as u32;
                let input: *const AURenderCallbackStruct = &input;
                let id = PROP_SET_RENDER_CALLBACK;
                assert_eq!(
                    au_set_property::<P>(raw, id, SCOPE_INPUT, 0, input.cast(), size),
                    NO_ERR
                );
            }
            let bypass = |on| bypass::<P>(raw, on);
            assert_eq!(au_initialize::<P>(raw), NO_ERR);
            assert_eq!(au_midi_event::<P>(raw, 0x90, 60, 127, 0), NO_ERR);
            let before = render_last::<P>(raw);

            bypass(1);
            let id = P::default().params()[0].host_id();
            assert_eq!(
                au_set_parameter::<P>(raw, id, SCOPE_GLOBAL, 0, 0.25, 0),
                NO_ERR
            );
            render_last::<P>(raw);
            bypass(0);
            // The bypass ended the note.
            assert_eq!(au_midi_event::<P>(raw, 0x90, 60, 127, 0), NO_ERR);
            let after = render_last::<P>(raw);

            assert_eq!(au_uninitialize::<P>(raw), NO_ERR);
            assert_eq!(au_close::<P>(raw), NO_ERR);
            (before, after)
        }

        pub unsafe fn exercise_full_lifecycle<P: Processor + Default + 'static>(
            editor: Option<EditorFactory>,
        ) {
            let raw = factory::<P>(ptr::null(), editor);
            assert!(!raw.is_null());
            let iface = &*(raw as *const AudioComponentPlugInInterface);
            assert_eq!((iface.open)(raw, ptr::null_mut()), NO_ERR);

            let init: unsafe extern "C" fn(*mut c_void) -> OSStatus =
                transmute((iface.lookup)(SEL_INITIALIZE).unwrap());
            let uninit: unsafe extern "C" fn(*mut c_void) -> OSStatus =
                transmute((iface.lookup)(SEL_UNINITIALIZE).unwrap());
            let get_prop_info: unsafe extern "C" fn(
                *mut c_void,
                u32,
                u32,
                u32,
                *mut u32,
                *mut u8,
            ) -> OSStatus = transmute((iface.lookup)(SEL_GET_PROPERTY_INFO).unwrap());
            let get_prop: unsafe extern "C" fn(
                *mut c_void,
                u32,
                u32,
                u32,
                *mut c_void,
                *mut u32,
            ) -> OSStatus = transmute((iface.lookup)(SEL_GET_PROPERTY).unwrap());
            let set_prop: unsafe extern "C" fn(
                *mut c_void,
                u32,
                u32,
                u32,
                *const c_void,
                u32,
            ) -> OSStatus = transmute((iface.lookup)(SEL_SET_PROPERTY).unwrap());
            let get_param: unsafe extern "C" fn(*mut c_void, u32, u32, u32, *mut f32) -> OSStatus =
                transmute((iface.lookup)(SEL_GET_PARAMETER).unwrap());
            let set_param: unsafe extern "C" fn(*mut c_void, u32, u32, u32, f32, u32) -> OSStatus =
                transmute((iface.lookup)(SEL_SET_PARAMETER).unwrap());
            let render: unsafe extern "C" fn(
                *mut c_void,
                *mut u32,
                *const AudioTimeStamp,
                u32,
                u32,
                *mut AudioBufferList,
            ) -> OSStatus = transmute((iface.lookup)(SEL_RENDER).unwrap());
            let midi: unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32) -> OSStatus =
                transmute((iface.lookup)(SEL_MIDI_EVENT).unwrap());

            let mut size = 0u32;
            let mut writable = 0u8;
            assert_eq!(
                get_prop_info(
                    raw,
                    PROP_PARAMETER_LIST,
                    SCOPE_GLOBAL,
                    0,
                    &mut size,
                    &mut writable,
                ),
                NO_ERR
            );
            assert!(size >= 4);
            assert_eq!(writable, 0);

            let cocoa_status = get_prop_info(
                raw,
                PROP_COCOA_UI,
                SCOPE_GLOBAL,
                0,
                &mut size,
                &mut writable,
            );
            if editor.is_some() {
                assert_eq!(cocoa_status, NO_ERR);
                let mut info: AudioUnitCocoaViewInfo = std::mem::zeroed();
                assert_eq!(
                    get_prop(
                        raw,
                        PROP_COCOA_UI,
                        SCOPE_GLOBAL,
                        0,
                        (&mut info as *mut AudioUnitCocoaViewInfo).cast(),
                        &mut size,
                    ),
                    NO_ERR
                );
                assert!(!info.bundle_location.is_null());
                assert!(!info.view_class[0].is_null());
                CFRelease(info.bundle_location);
                CFRelease(info.view_class[0]);
            } else {
                assert_eq!(cocoa_status, K_AU_ERR_INVALID_PROPERTY);
            }

            let id = P::default().params()[0].host_id();
            assert_eq!(set_param(raw, id, SCOPE_GLOBAL, 0, 880.0, 0), NO_ERR);
            let mut val = 0.0f32;
            assert_eq!(get_param(raw, id, SCOPE_GLOBAL, 0, &mut val), NO_ERR);
            assert!((val - 880.0).abs() < 1e-4);

            let mut dict: CFDictionaryRef = ptr::null();
            let mut dict_size = size_of::<CFDictionaryRef>() as u32;
            assert_eq!(
                get_prop(
                    raw,
                    PROP_CLASS_INFO,
                    SCOPE_GLOBAL,
                    0,
                    (&mut dict as *mut CFDictionaryRef).cast(),
                    &mut dict_size,
                ),
                NO_ERR
            );
            assert!(!dict.is_null());
            assert_eq!(set_param(raw, id, SCOPE_GLOBAL, 0, 200.0, 0), NO_ERR);
            assert_eq!(
                set_prop(
                    raw,
                    PROP_CLASS_INFO,
                    SCOPE_GLOBAL,
                    0,
                    (&dict as *const CFDictionaryRef).cast(),
                    dict_size,
                ),
                NO_ERR
            );
            CFRelease(dict);
            assert_eq!(get_param(raw, id, SCOPE_GLOBAL, 0, &mut val), NO_ERR);
            assert!((val - 880.0).abs() < 1e-4);

            assert_eq!(init(raw), NO_ERR);
            assert_eq!(midi(raw, 0x90, 60, 100, 0), NO_ERR);

            #[repr(C)]
            struct StereoAbl {
                number_buffers: u32,
                buffers: [AudioBuffer; 2],
            }
            let mut left = vec![0.0f32; 128];
            let mut right = vec![0.0f32; 128];
            let mut abl = StereoAbl {
                number_buffers: 2,
                buffers: [
                    AudioBuffer {
                        number_channels: 1,
                        data_byte_size: (128 * 4) as u32,
                        data: left.as_mut_ptr().cast(),
                    },
                    AudioBuffer {
                        number_channels: 1,
                        data_byte_size: (128 * 4) as u32,
                        data: right.as_mut_ptr().cast(),
                    },
                ],
            };
            let ts: AudioTimeStamp = std::mem::zeroed();
            let mut flags = 0u32;
            assert_eq!(
                render(
                    raw,
                    &mut flags,
                    &ts,
                    0,
                    128,
                    (&mut abl as *mut StereoAbl).cast(),
                ),
                NO_ERR
            );
            assert!(left.iter().any(|s| s.abs() > 0.01));
            // The block's meters were handed to the editor.
            let inst = &*raw.cast::<Instance<P>>();
            assert_eq!(inst.shared.blocks.load(Ordering::Relaxed), 1);

            assert_eq!(uninit(raw), NO_ERR);
            assert_eq!((iface.close)(raw), NO_ERR);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourcc_is_stable_printable_and_distinct() {
        let a = fourcc("dev.superb.examples.drive_ui");
        let b = fourcc("dev.superb.examples.drive_ui");
        let c = fourcc("dev.superb.examples.subtractive");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.iter().all(|ch| ch.is_ascii_alphanumeric()));
        assert_eq!(au_type(Kind::Effect), *b"aufx");
        assert_eq!(au_type(Kind::Instrument), *b"aumu");
        assert_eq!(au_type(Kind::NoteEffect), *b"aumi");
    }

    #[test]
    fn codes_come_from_the_info_or_the_vendor() {
        let plain = Info::effect("Drive", "com.acme.drive");
        assert_eq!(manufacturer(&plain), MANUFACTURER);
        let acme = plain.vendor("Acme Audio");
        let code = manufacturer(&acme);
        assert_ne!(code, MANUFACTURER);
        assert!(
            code[0].is_ascii_uppercase(),
            "Apple keeps all-lower-case codes"
        );
        assert_eq!(manufacturer(&acme), code, "stable");
        let set = acme.au(*b"Acme", *b"Drv1");
        assert_eq!((manufacturer(&set), subtype(&set)), (*b"Acme", *b"Drv1"));
        assert_eq!(subtype(&plain), fourcc("com.acme.drive"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_note_effect_sends_its_notes_to_the_midi_output_callback() {
        // SAFETY: the unit is driven as a host drives it.
        unsafe { macos::test_helpers::exercise_note_output() }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_parameter_changed_while_bypassed_is_heard_after() {
        use crate::plugin::{Effect, Fx, Note, Param, Params, Poly, Voice};

        #[derive(Default)]
        struct Gain;
        impl Effect for Gain {
            const PARAMS: &'static [Param] = &[Param::new("Gain", 0.0, 1.0, 1.0)];
            fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
                for x in planes.iter_mut().flat_map(|plane| plane.iter_mut()) {
                    *x *= p[0];
                }
            }
        }

        #[derive(Default)]
        struct Level;
        impl Voice for Level {
            const PARAMS: &'static [Param] = &[Param::new("Level", 0.0, 1.0, 1.0)];
            fn next(&mut self, _: &Note, p: &Params) -> Option<f32> {
                Some(p[0])
            }
        }

        // SAFETY: the units are driven as a host drives them.
        let (effect, instrument) = unsafe {
            (
                macos::test_helpers::exercise_parameter_while_bypassed::<Fx<Gain>>(),
                macos::test_helpers::exercise_parameter_while_bypassed::<Poly<Level, 1>>(),
            )
        };
        // A voice plays at half its level.
        assert_eq!((effect, instrument), ((1.0, 0.25), (0.5, 0.125)));
    }

    /// Plays 0.5 for as long as its key, or the sustain pedal, is down.
    #[cfg(target_os = "macos")]
    #[derive(Default)]
    struct Held;

    #[cfg(target_os = "macos")]
    impl crate::plugin::Voice for Held {
        const PARAMS: &'static [crate::plugin::Param] = &[];
        fn next(&mut self, note: &crate::plugin::Note, _: &crate::plugin::Params) -> Option<f32> {
            note.held.then_some(1.0)
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_key_let_go_while_bypassed_is_silent_after() {
        use macos::test_helpers::exercise_midi_while_bypassed;
        // SAFETY: the unit is driven as a host drives it.
        let [before, _, _, after] = unsafe {
            exercise_midi_while_bypassed::<crate::plugin::Poly<Held, 2>>(
                &[[0x90, 60, 127]],
                &[[0x80, 60, 0]],
                &[],
            )
        };
        assert_eq!((before, after), (0.5, 0.0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_bypassed_instrument_is_silent() {
        use macos::test_helpers::exercise_midi_while_bypassed;
        // SAFETY: the unit is driven as a host drives it.
        let [before, bypassed, lent, _] = unsafe {
            exercise_midi_while_bypassed::<crate::plugin::Poly<Held, 2>>(
                &[[0x90, 60, 127]],
                &[],
                &[],
            )
        };
        assert_eq!((before, bypassed, lent), (0.5, 0.0, 0.0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pedal_let_go_while_bypassed_holds_no_note_after() {
        use macos::test_helpers::exercise_midi_while_bypassed;
        // SAFETY: the unit is driven as a host drives it.
        let [before, _, _, after] = unsafe {
            exercise_midi_while_bypassed::<crate::plugin::Poly<Held, 2>>(
                &[[0xB0, 64, 127], [0x90, 60, 127]],
                &[[0xB0, 64, 0]],
                &[[0x90, 62, 127], [0x80, 62, 0]],
            )
        };
        assert_eq!((before, after), (0.5, 0.0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn au_lifecycle_state_render_and_cocoa_ui_property() {
        struct DummyView;
        impl EditorView for DummyView {
            fn size(&self) -> (u32, u32) {
                (420, 200)
            }
            fn attach(&mut self, _parent: ParentWindow) -> Result<(), String> {
                Ok(())
            }
            fn detach(&mut self) {}
            fn resize(&mut self, _w: u32, _h: u32) {}
        }
        fn make(_host: EditorHost) -> Box<dyn EditorView> {
            Box::new(DummyView)
        }
        unsafe {
            macos::test_helpers::exercise_full_lifecycle::<crate::plugin::Subtractive>(None);
            macos::test_helpers::exercise_full_lifecycle::<crate::plugin::Subtractive>(Some(make));
        }
    }
}
