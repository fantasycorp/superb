//! A loaded `.vst3` module: the library, its entry and exit calls, and its
//! plugin factory.

use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vst3::ComPtr;
use vst3::Steinberg::{
    kResultOk, IPluginFactory, IPluginFactory2, IPluginFactory2Trait, IPluginFactoryTrait,
    PClassInfo, PClassInfo2, PFactoryInfo, TUID,
};

use super::bundle;
use super::instance::Vst3Plugin;
use crate::audio::{Result, SuperbError};
use crate::daw::primitives::plugins::{PluginDescriptor, PluginFormat};

/// The category of the classes that process audio (effects and
/// instruments alike).
pub(crate) const AUDIO_CLASS: &str = "Audio Module Class";

pub(crate) fn msg(text: impl Into<String>) -> SuperbError {
    SuperbError::Message(text.into())
}

/// Copies a NUL-padded fixed `char` array into a `String`.
pub(crate) fn fixed_to_string(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Copies a NUL-terminated UTF-16 array (`String128`) into a `String`.
pub(crate) fn utf16_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Writes `text` into a UTF-16 array, cut to fit and NUL-terminated.
pub(crate) fn write_utf16(dst: &mut [u16], text: &str) {
    dst.fill(0);
    let room = dst.len().saturating_sub(1);
    for (d, u) in dst.iter_mut().zip(text.encode_utf16().take(room)) {
        *d = u;
    }
}

/// The four 32-bit words a VST3 class id is written as (`INLINE_UID` /
/// `vst3::uid`), whatever the byte order of the platform's `TUID`.
fn words(tuid: &TUID) -> [u32; 4] {
    let b: [u8; 16] = tuid.map(|c| c as u8);
    let be = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    if cfg!(windows) {
        // COM GUID order: the first word and the two halves of the second
        // are little-endian.
        let a = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let hi = u16::from_le_bytes([b[4], b[5]]) as u32;
        let lo = u16::from_le_bytes([b[6], b[7]]) as u32;
        [a, (hi << 16) | lo, be(8), be(12)]
    } else {
        [be(0), be(4), be(8), be(12)]
    }
}

/// A class id as 32 upper-case hex digits: the four words of its
/// declaration, so the same plugin has the same id on every platform.
pub(crate) fn tuid_to_hex(tuid: &TUID) -> String {
    let [a, b, c, d] = words(tuid);
    format!("{a:08X}{b:08X}{c:08X}{d:08X}")
}

/// Parses [`tuid_to_hex`]'s form (either case).
pub(crate) fn hex_to_tuid(hex: &str) -> Option<TUID> {
    let hex = hex.trim();
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let word = |i: usize| u32::from_str_radix(&hex[i * 8..i * 8 + 8], 16).ok();
    Some(vst3::uid(word(0)?, word(1)?, word(2)?, word(3)?))
}

/// Maps a class's VST3 sub-categories (`Fx|Delay`) onto the feature tags
/// [`PluginDescriptor::features`] uses (`audio-effect`, `delay`).
pub(crate) fn features_from(sub_categories: &str) -> Vec<String> {
    let mut features: Vec<String> = Vec::new();
    for part in sub_categories
        .split('|')
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let tag = match part {
            "Fx" => "audio-effect".to_string(),
            "Instrument" => "instrument".to_string(),
            // Superb's own word: VST3 has none for these.
            "Note Effect" => "note-effect".to_string(),
            other => other.to_ascii_lowercase(),
        };
        if !features.contains(&tag) {
            features.push(tag);
        }
    }
    features
}

type EntryFn = unsafe extern "C" fn(*mut c_void) -> bool;
type ExitFn = unsafe extern "C" fn() -> bool;
type FactoryFn = unsafe extern "system" fn() -> *mut IPluginFactory;

struct ClassEntry {
    cid: TUID,
    descriptor: PluginDescriptor,
}

/// A loaded `.vst3` module: the library, entered, and its plugin factory.
///
/// Shared by every instance made from it (`Arc`), so the library stays
/// mapped, and the module's exit call runs, only after the last instance
/// is gone. Only the module's audio processor classes (category
/// `"Audio Module Class"`) are listed; controllers and other classes are
/// found through them.
///
/// ```
/// use superb::daw::primitives::plugins::vst3::Vst3Module;
///
/// let err = Vst3Module::load("/tmp/superb-doc-no-such-plugin.vst3").unwrap_err();
/// assert!(err.to_string().contains("not found"));
/// ```
pub struct Vst3Module {
    path: PathBuf,
    factory: Option<ComPtr<IPluginFactory>>,
    classes: Vec<ClassEntry>,
    exit: Option<ExitFn>,
    /// Released after the exit call, before the library is unmapped.
    #[cfg(target_os = "macos")]
    _cf_bundle: Option<bundle::CfBundle>,
    /// Unmapped last (field order).
    _library: libloading::Library,
}

impl Vst3Module {
    /// Loads the bundle at `path`, calls its entry function and reads its
    /// factory's classes.
    pub fn load(path: impl AsRef<Path>) -> Result<Arc<Self>> {
        let path = path.as_ref().to_path_buf();
        let binary = bundle::binary_path(&path)?;
        // SAFETY: loading a plugin library runs its initialisers, which is
        // inherent to hosting; the caller chose the file.
        let library = unsafe { libloading::Library::new(&binary) }
            .map_err(|e| msg(format!("load {}: {e}", binary.display())))?;
        #[cfg(target_os = "macos")]
        let cf_bundle = bundle::CfBundle::create(&path);
        #[cfg(target_os = "macos")]
        let entry_arg = cf_bundle
            .as_ref()
            .map_or(std::ptr::null_mut(), |b| b.as_ptr());
        #[cfg(not(target_os = "macos"))]
        let entry_arg = std::ptr::null_mut();
        let (entry_name, exit_name): (&[u8], &[u8]) = if cfg!(target_os = "macos") {
            (b"bundleEntry\0", b"bundleExit\0")
        } else if cfg!(windows) {
            (b"InitDll\0", b"ExitDll\0")
        } else {
            (b"ModuleEntry\0", b"ModuleExit\0")
        };
        // SAFETY: these are the module entry points the VST3 module format
        // defines, looked up with their documented signatures (Windows'
        // `InitDll` takes no argument; passing one in a register it ignores
        // is harmless in the C calling convention).
        let entry = unsafe { library.get::<EntryFn>(entry_name) }
            .ok()
            .map(|s| *s);
        // SAFETY: as above.
        let exit = unsafe { library.get::<ExitFn>(exit_name) }.ok().map(|s| *s);
        if let Some(entry) = entry {
            // SAFETY: called once, before anything else in the module, with
            // the bundle reference (macOS) or null, which hosts pass when
            // they have no library handle to give.
            if !unsafe { entry(entry_arg) } {
                return Err(msg(format!(
                    "{}: the module's entry call failed",
                    path.display()
                )));
            }
        }
        let module = Self {
            path,
            factory: None,
            classes: Vec::new(),
            exit,
            #[cfg(target_os = "macos")]
            _cf_bundle: cf_bundle,
            _library: library,
        };
        module.with_factory()
    }

    /// Gets the factory and reads its classes. On failure `self` drops,
    /// which calls the exit function the entry call is paired with.
    fn with_factory(mut self) -> Result<Arc<Self>> {
        // SAFETY: `GetPluginFactory` is the one export every VST3 module
        // has, with this signature.
        let get = unsafe { self._library.get::<FactoryFn>(b"GetPluginFactory\0") }
            .map(|s| *s)
            .map_err(|e| msg(format!("{}: no GetPluginFactory: {e}", self.path.display())))?;
        // SAFETY: called after the entry function; the reference it returns
        // is ours to release (ComPtr::from_raw takes it over).
        let factory = unsafe { ComPtr::from_raw(get()) }.ok_or_else(|| {
            msg(format!(
                "{}: GetPluginFactory returned null",
                self.path.display()
            ))
        })?;
        self.classes = read_classes(&factory, &self.path);
        self.factory = Some(factory);
        Ok(Arc::new(self))
    }

    /// The bundle this module was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// One descriptor per audio processor class, with the class id as 32
    /// hex digits in [`PluginDescriptor::id`].
    pub fn descriptors(&self) -> Vec<PluginDescriptor> {
        self.classes.iter().map(|c| c.descriptor.clone()).collect()
    }

    /// Makes an instance of the class whose id is `class_id` (32 hex
    /// digits, as in [`descriptors`](Self::descriptors)).
    pub fn instantiate(self: &Arc<Self>, class_id: &str) -> Result<Vst3Plugin> {
        let wanted = hex_to_tuid(class_id).ok_or_else(|| {
            msg(format!(
                "{class_id:?} is not a VST3 class id (32 hex digits)"
            ))
        })?;
        let class = self
            .classes
            .iter()
            .find(|c| c.cid == wanted)
            .ok_or_else(|| {
                msg(format!(
                    "{}: no audio class {class_id}",
                    self.path.display()
                ))
            })?;
        Vst3Plugin::create(Arc::clone(self), class.cid, class.descriptor.clone())
    }

    /// The factory, live as long as the module.
    pub(crate) fn factory(&self) -> &ComPtr<IPluginFactory> {
        self.factory
            .as_ref()
            .expect("a loaded module always has its factory")
    }
}

/// The audio processor classes of a factory.
fn read_classes(factory: &ComPtr<IPluginFactory>, path: &Path) -> Vec<ClassEntry> {
    // SAFETY: plain out-parameters (all-zero is a valid value of these C
    // structs) filled in by calls on a live factory.
    let mut info: PFactoryInfo = unsafe { std::mem::zeroed() };
    let vendor = if unsafe { factory.getFactoryInfo(&mut info) } == kResultOk {
        fixed_to_string(&info.vendor)
    } else {
        String::new()
    };
    let factory2 = factory.cast::<IPluginFactory2>();
    // SAFETY: as above.
    let count = unsafe { factory.countClasses() };
    let mut classes = Vec::new();
    for index in 0..count {
        // SAFETY: as above.
        let mut class: PClassInfo = unsafe { std::mem::zeroed() };
        if unsafe { factory.getClassInfo(index, &mut class) } != kResultOk
            || fixed_to_string(&class.category) != AUDIO_CLASS
        {
            continue;
        }
        let mut descriptor = PluginDescriptor::new(
            PluginFormat::Vst3,
            tuid_to_hex(&class.cid),
            fixed_to_string(&class.name),
        );
        descriptor.vendor = vendor.clone();
        descriptor.path = path.to_path_buf();
        if let Some(factory2) = &factory2 {
            // SAFETY: as above.
            let mut class2: PClassInfo2 = unsafe { std::mem::zeroed() };
            if unsafe { factory2.getClassInfo2(index, &mut class2) } == kResultOk {
                let class_vendor = fixed_to_string(&class2.vendor);
                if !class_vendor.is_empty() {
                    descriptor.vendor = class_vendor;
                }
                descriptor.version = fixed_to_string(&class2.version);
                descriptor.features = features_from(&fixed_to_string(&class2.subCategories));
            }
        }
        classes.push(ClassEntry {
            cid: class.cid,
            descriptor,
        });
    }
    classes
}

impl Drop for Vst3Module {
    fn drop(&mut self) {
        // The factory goes first, then the exit call the entry call is
        // paired with; the library is unmapped after (field order).
        self.factory = None;
        if let Some(exit) = self.exit {
            // SAFETY: the module's own exit function, called once, after
            // its last object is released.
            unsafe { exit() };
        }
    }
}

impl core::fmt::Debug for Vst3Module {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Vst3Module")
            .field("path", &self.path)
            .field("classes", &self.classes.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_ids_round_trip_as_hex() {
        let tuid = vst3::uid(0x5355_5042, 0x5654_3347, 0x4149_4E31, 0x0000_0001);
        let hex = tuid_to_hex(&tuid);
        assert_eq!(hex, "535550425654334741494E3100000001");
        assert_eq!(hex_to_tuid(&hex), Some(tuid));
        assert_eq!(hex_to_tuid(&hex.to_lowercase()), Some(tuid));
        assert_eq!(hex_to_tuid("1234"), None);
        assert_eq!(hex_to_tuid("Z35550425654334741494E3100000001"), None);
    }

    #[test]
    fn strings_and_categories_convert() {
        let mut wide = [0u16; 8];
        write_utf16(&mut wide, "Gain dB long");
        assert_eq!(utf16_to_string(&wide), "Gain dB");
        let narrow: Vec<c_char> = b"Echo\0junk".iter().map(|&b| b as c_char).collect();
        assert_eq!(fixed_to_string(&narrow), "Echo");
        assert_eq!(
            features_from("Fx|Delay|Stereo"),
            ["audio-effect", "delay", "stereo"]
        );
        assert_eq!(features_from("Instrument|Synth"), ["instrument", "synth"]);
        assert_eq!(
            features_from("Instrument|Note Effect"),
            ["instrument", "note-effect"]
        );
        assert!(features_from("").is_empty());
    }
}
