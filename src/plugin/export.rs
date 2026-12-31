//! One macro for every plugin format this build of Superb exports:
//! [`export_plugin!`](crate::export_plugin) writes the VST3, Audio Unit and
//! CLAP entry points the enabled features (`vst3-export`, `au-export`,
//! `clap-export`) allow, plus `superb_plugin_info`, which `superb
//! bundle` reads to name, code and lay out the bundles.

use std::ffi::CString;
use std::fmt::Write;

use super::{Kind, Processor, Unit};

/// The plugin's name, id, vendor, version, kind, exported formats and
/// Audio Unit codes, as JSON for the bundler.
#[doc(hidden)]
pub fn info_json<P: Processor + Default>() -> CString {
    let info = P::default().info();
    let mut formats = Vec::new();
    if cfg!(feature = "vst3-export") {
        formats.push("\"vst3\"");
    }
    if cfg!(feature = "au-export") {
        formats.push("\"au\"");
    }
    if cfg!(feature = "clap-export") {
        formats.push("\"clap\"");
    }
    let mut json = String::new();
    let _ = write!(
        json,
        "{{\"name\":{},\"id\":{},\"vendor\":{},\"version\":{},\"kind\":\"{}\",\"formats\":[{}]",
        quote(info.name),
        quote(info.id),
        quote(info.vendor),
        quote(info.version),
        match info.kind {
            Kind::Effect => "effect",
            Kind::Instrument => "instrument",
            Kind::NoteEffect => "note-effect",
        },
        formats.join(",")
    );
    json.push_str(",\"params\":[");
    let processor = P::default();
    for (i, param) in processor.params().iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        let labels: Vec<String> = param.labels.iter().map(|l| quote(l)).collect();
        let _ = write!(
            json,
            "{{\"key\":{},\"name\":{},\"min\":{},\"max\":{},\"default\":{},\"unit\":{},\"steps\":{},\"labels\":[{}]}}",
            quote(param.stable_key()),
            quote(param.name),
            number(param.min),
            number(param.max),
            number(param.default),
            quote(match param.unit {
                Unit::None => "",
                Unit::Hz => "Hz",
                Unit::Ms => "ms",
                Unit::Db => "dB",
            }),
            param.steps,
            labels.join(",")
        );
    }
    let meters: Vec<String> = processor.meters().iter().map(|m| quote(m)).collect();
    let _ = write!(json, "],\"meters\":[{}]", meters.join(","));
    #[cfg(feature = "au-export")]
    {
        let code = |c: [u8; 4]| quote(&String::from_utf8_lossy(&c));
        let _ = write!(
            json,
            ",\"au\":{{\"type\":{},\"subtype\":{},\"manufacturer\":{}}}",
            code(super::au::au_type(info.kind)),
            code(super::au::subtype(&info)),
            code(super::au::manufacturer(&info))
        );
    }
    json.push('}');
    CString::new(json).unwrap_or_default()
}

/// `value` as a JSON number (JSON has no infinities or NaN).
fn number(value: f32) -> String {
    if value.is_finite() {
        format!("{value}")
    } else {
        "0".into()
    }
}

/// `text` as a JSON string.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Exports a [`Processor`] in every plugin format this build of Superb
/// enables: VST3 (`vst3-export`), Audio Unit (`au-export`, macOS) and CLAP
/// (`clap-export`), each with the optional editor. One line, whatever you
/// ship:
///
/// ```ignore
/// superb::export_plugin!(superb::plugin::Fx<MyDrive>, editor = my_editor);
/// ```
///
/// It also writes `superb_plugin_info`, which `superb bundle` reads
/// to lay out a bundle per format.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:ty, editor = $editor:expr) => {
        $crate::__export_vst3_if_enabled!($plugin, editor = $editor);
        $crate::__export_au_if_enabled!($plugin, editor = $editor);
        $crate::__export_clap_if_enabled!($plugin, editor = $editor);
        $crate::export_plugin!(@info $plugin);
    };
    ($plugin:ty) => {
        $crate::__export_vst3_if_enabled!($plugin);
        $crate::__export_au_if_enabled!($plugin);
        $crate::__export_clap_if_enabled!($plugin);
        $crate::export_plugin!(@info $plugin);
    };
    (@info $plugin:ty) => {
        /// The plugin's description, as JSON, for the bundler.
        #[unsafe(no_mangle)]
        pub extern "C" fn superb_plugin_info() -> *const ::core::ffi::c_char {
            static INFO: ::std::sync::OnceLock<::std::ffi::CString> = ::std::sync::OnceLock::new();
            INFO.get_or_init($crate::plugin::export::info_json::<$plugin>).as_ptr()
        }
    };
}

#[cfg(feature = "vst3-export")]
#[doc(hidden)]
#[macro_export]
macro_rules! __export_vst3_if_enabled {
    ($($t:tt)*) => { $crate::export_vst3!($($t)*); };
}
#[cfg(not(feature = "vst3-export"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __export_vst3_if_enabled {
    ($($t:tt)*) => {};
}

#[cfg(feature = "au-export")]
#[doc(hidden)]
#[macro_export]
macro_rules! __export_au_if_enabled {
    ($($t:tt)*) => { $crate::export_au!($($t)*); };
}
#[cfg(not(feature = "au-export"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __export_au_if_enabled {
    ($($t:tt)*) => {};
}

#[cfg(feature = "clap-export")]
#[doc(hidden)]
#[macro_export]
macro_rules! __export_clap_if_enabled {
    ($($t:tt)*) => { $crate::export_clap!($($t)*); };
}
#[cfg(not(feature = "clap-export"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __export_clap_if_enabled {
    ($($t:tt)*) => {};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_info_is_json_the_bundler_can_read() {
        let json = info_json::<crate::plugin::Subtractive>()
            .into_string()
            .unwrap();
        assert!(json.starts_with("{\"name\":\"Subtractive\""), "{json}");
        assert!(json.contains("\"kind\":\"instrument\""));
        assert!(json.contains("\"name\":\"Cutoff\",\"min\":20"), "{json}");
        assert_eq!(quote("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }
}
