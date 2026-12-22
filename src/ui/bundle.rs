//! A React app or plugin editor built into a program: its code, embedded,
//! and in a debug build the file it was built from, run instead and run
//! again whenever it changes. [`crate::editor_js!`] and [`crate::app_js!`]
//! make one; the plugin editor and [`crate::ui::App`] run one.

use crate::ui::hermes::Engine;
use std::path::PathBuf;
use std::time::SystemTime;

/// A built app or editor: its code, and in a debug build the file it came
/// from, to reload. Made by [`editor_js!`](crate::editor_js) or
/// [`app_js!`](crate::app_js), or from a string of JavaScript that never
/// reloads.
#[derive(Clone, Copy, Debug)]
pub struct Bundle {
    /// The code, built in.
    pub code: Code,
    /// The JavaScript file it was built from, read instead while it exists.
    /// `None` in release builds.
    pub file: Option<&'static str>,
}

/// Code built into the program.
#[derive(Clone, Copy, Debug)]
pub enum Code {
    /// JavaScript, compiled by Hermes when it starts. Needs the full Hermes
    /// (`libhermesvm`).
    Source(&'static str),
    /// Hermes bytecode from `hermesc -emit-binary`, compiled by the Hermes
    /// revision the program links. Runs on either Hermes, the runtime-only
    /// one (`libhermes_lean`) included.
    Bytecode(&'static [u8]),
}

impl From<&'static str> for Bundle {
    fn from(js: &'static str) -> Self {
        Bundle {
            code: Code::Source(js),
            file: None,
        }
    }
}

/// Where the code to run comes from. (Used by the app runner and the
/// plugin editor, which `bridge` and the export features turn on.)
#[cfg_attr(
    not(any(
        feature = "bridge",
        feature = "vst3-export",
        feature = "au-export",
        feature = "clap-export"
    )),
    allow(dead_code)
)]
#[derive(Clone)]
pub(crate) enum Source {
    /// Built in.
    Embedded(Code),
    /// A JavaScript file, read again whenever it changes (debug builds,
    /// `superb dev`).
    File(PathBuf),
}

#[cfg_attr(
    not(any(
        feature = "bridge",
        feature = "vst3-export",
        feature = "au-export",
        feature = "clap-export"
    )),
    allow(dead_code)
)]
impl Source {
    /// In a debug build, the file the environment variable `var` names,
    /// else the bundle's own file while it exists; else the built-in code.
    pub(crate) fn pick(bundle: Bundle, var: &str) -> Self {
        if cfg!(debug_assertions) {
            if let Some(path) = std::env::var_os(var) {
                return Source::File(path.into());
            }
            if let Some(file) = bundle.file.filter(|f| std::path::Path::new(f).is_file()) {
                return Source::File(file.into());
            }
        }
        Source::Embedded(bundle.code)
    }

    /// Runs the code in `js`; `name` is what errors call it.
    pub(crate) fn run(&self, js: &mut Engine, name: &str) -> Result<(), String> {
        match self {
            Source::Embedded(Code::Source(source)) => js.eval(source, &format!("{name}.js")),
            Source::Embedded(Code::Bytecode(bytecode)) => {
                js.eval_bytecode(bytecode, &format!("{name}.hbc"))
            }
            Source::File(path) => {
                let source = std::fs::read_to_string(path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                js.eval(&source, &format!("{name}.js"))
            }
        }
    }

    /// When the file last changed (`None` for built-in code).
    pub(crate) fn stamp(&self) -> Option<SystemTime> {
        match self {
            Source::Embedded(_) => None,
            Source::File(path) => std::fs::metadata(path).and_then(|m| m.modified()).ok(),
        }
    }
}
