//! `superb` (also `cargo superb`): everything between a plugin crate and
//! a plugin a DAW loads. The `superb` and `cargo-superb` binaries are this
//! library's [`main`].
//!
//! ```text
//! superb plugin new "My Drive"                 a plugin crate with a React editor
//!                   [--instrument | --note-effect]
//! superb bundle [DIR]                         build, bundle, sign, check
//! superb install [DIR]                        ... and copy into the plugin folders
//! superb validate [BUNDLE...]                 load and play, then any validators on PATH
//! superb dev [DIR] [--ableton]                the editor in a window (or in Live), reloading on save
//! superb setup                                build Hermes for React editors (once)
//! ```
//!
//! Run `superb help` for the options.

mod bundle;
mod check;
mod new;
mod plugin;

use std::path::PathBuf;
use std::process::{Command, ExitCode};

type Error = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Error>;

const HELP: &str = "\
superb: build, bundle, sign and check Superb plugins (cargo superb works too)

USAGE
  superb plugin new NAME [--instrument | --note-effect] [--vendor NAME]
                    [--superb-path PATH]
  superb bundle [DIR] [OPTIONS]
  superb install [DIR] [OPTIONS]
  superb validate BUNDLE...
  superb dev [DIR] [--ableton]
  superb setup [--force]

BUNDLE AND INSTALL OPTIONS
  --debug              a debug build (release by default)
  --universal          macOS: one binary for Apple silicon and Intel
  --format LIST        vst3,au,clap (default: every format the plugin exports)
  --sign IDENTITY      macOS: a Developer ID to sign with (default: ad hoc,
                       or $SUPERB_SIGN_IDENTITY)
  --notarize PROFILE   macOS: notarize and staple with a notarytool keychain
                       profile (or $SUPERB_NOTARY_PROFILE)
  --out DIR            where bundles go (default: bundles/ in the crate's
                       build folder, usually <DIR>/target/bundles)
  --no-check           skip loading each bundle back and playing it

DEV
  superb dev opens the editor in a window of its own, with a test signal
  through the plugin, and reloads it whenever a file in ui/ changes. A
  Rust change builds the plugin again, writes params.gen.ts from its
  PARAMS and opens the window anew.
  --ableton            macOS: install a debug build into the plugin folders
                       and open Ableton Live instead. Saving a file in ui/
                       reloads the editor inside Live; a Rust change is
                       built and installed again, and Live picks it up once
                       the plugin is added to a track again.

PLUGIN NEW OPTIONS
  --instrument         a synth that plays MIDI notes (default: an effect)
  --note-effect        notes in, notes out: an arpeggiator to start from
  --vendor NAME        the maker name DAWs show and group the plugin under
                       (default: \"Your Company\"; change it before shipping)
  --superb-path PATH   use a local checkout of Superb instead of the release
                       on crates.io (for working on Superb itself)

DIR is a plugin crate (default: the current folder). A crate with a ui/
folder holding a package.json gets its React editor built first.
";

/// How the program was started.
pub enum Invoked {
    /// As `superb`: the arguments start with the command.
    Direct,
    /// As `cargo superb`: Cargo runs `cargo-superb superb ...`, so the
    /// first argument is "superb".
    Cargo,
}

/// The whole program, for the `superb` and `cargo-superb` binaries.
pub fn main(invoked: Invoked) -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(invoked, Invoked::Cargo) && args.first().is_some_and(|a| a == "superb") {
        args.remove(0);
    }
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<()> {
    let Some((command, rest)) = args.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    if command == "plugin" {
        return match rest.split_first() {
            Some((sub, rest)) if sub == "new" => new::run(&Options::parse(rest)?),
            _ => Err("superb plugin new NAME makes a plugin; see superb help".into()),
        };
    }
    let opts = Options::parse(rest)?;
    match command.as_str() {
        "new" => Err("it is superb plugin new NAME now".into()),
        "bundle" => bundle::run(&opts).map(|_| ()),
        "install" => {
            let made = bundle::run(&opts)?;
            bundle::install(&made)
        }
        "validate" => {
            if opts.positional.is_empty() {
                return Err("name the bundles to check".into());
            }
            let mut failed = 0;
            for path in &opts.positional {
                if let Err(e) = check::validate(&PathBuf::from(path)) {
                    eprintln!("{path}: {e}");
                    failed += 1;
                }
            }
            if failed > 0 {
                return Err(format!("{failed} bundle(s) failed").into());
            }
            Ok(())
        }
        "dev" => bundle::dev(&opts),
        "setup" => setup(opts.flag("--force")),
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("no command '{other}'; see superb help").into()),
    }
}

/// The command line after the command: positional arguments, flags, and
/// `--name value` options.
#[derive(Clone, Default)]
pub(crate) struct Options {
    pub(crate) positional: Vec<String>,
    flags: Vec<String>,
    values: Vec<(String, String)>,
}

/// Options that take a value.
const VALUED: &[&str] = &[
    "--format",
    "--sign",
    "--notarize",
    "--out",
    "--vendor",
    "--superb-path",
];

impl Options {
    fn parse(args: &[String]) -> Result<Self> {
        let mut opts = Self::default();
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            if let Some((name, value)) = arg.split_once('=').filter(|_| arg.starts_with("--")) {
                opts.values.push((name.into(), value.into()));
            } else if VALUED.contains(&arg.as_str()) {
                let value = it.next().ok_or_else(|| format!("{arg} needs a value"))?;
                opts.values.push((arg.clone(), value.clone()));
            } else if arg.starts_with("--") {
                opts.flags.push(arg.clone());
            } else {
                opts.positional.push(arg.clone());
            }
        }
        Ok(opts)
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The same options with `flag` turned on.
    pub(crate) fn with_flag(&self, flag: &str) -> Self {
        let mut opts = self.clone();
        opts.flags.push(flag.into());
        opts
    }

    /// The options as a command line again, without `flag`.
    pub(crate) fn args_without(&self, flag: &str) -> Vec<String> {
        let mut args = self.positional.clone();
        args.extend(self.flags.iter().filter(|f| *f != flag).cloned());
        for (name, value) in &self.values {
            args.push(format!("{name}={value}"));
        }
        args
    }

    /// The plugin crate: the first positional argument, or here.
    pub(crate) fn dir(&self) -> PathBuf {
        self.positional
            .first()
            .map_or_else(|| PathBuf::from("."), PathBuf::from)
    }
}

/// Builds Hermes (the JavaScript engine React editors run on) into
/// `~/.superb/hermes`.
fn setup(force: bool) -> Result<()> {
    let mut sh = Command::new("sh");
    sh.arg("-c").arg(include_str!("hermes.sh")).arg("hermes.sh");
    if force {
        sh.arg("--force");
    }
    if !sh.status()?.success() {
        return Err("building Hermes failed".into());
    }
    Ok(())
}

/// Runs `command`, failing with `what` when it fails.
pub(crate) fn run_checked(command: &mut Command, what: &str) -> Result<()> {
    let status = command
        .status()
        .map_err(|e| format!("{what}: {e} (is {:?} installed?)", command.get_program()))?;
    if !status.success() {
        return Err(format!("{what} failed").into());
    }
    Ok(())
}

/// Runs `command` with its output held back, and shows it only when the
/// command fails. Only signing uses it, on macOS.
#[cfg(target_os = "macos")]
pub(crate) fn run_quiet(command: &mut Command, what: &str) -> Result<()> {
    let out = command
        .output()
        .map_err(|e| format!("{what}: {e} (is {:?} installed?)", command.get_program()))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{what} failed:\n{}", text.trim_end()).into());
    }
    Ok(())
}

/// Whether `tool` is on the PATH.
pub(crate) fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            let path = dir.join(tool);
            path.is_file() || path.with_extension("exe").is_file()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_split_into_positional_flags_and_values() {
        let args: Vec<String> = ["plug", "--debug", "--format", "vst3,clap", "--sign=Dev"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let opts = Options::parse(&args).unwrap();
        assert_eq!(opts.positional, ["plug"]);
        assert!(opts.flag("--debug"));
        assert_eq!(opts.value("--format"), Some("vst3,clap"));
        assert_eq!(opts.value("--sign"), Some("Dev"));
        assert!(Options::parse(&["--out".to_string()]).is_err());

        let again = opts.args_without("--debug");
        assert_eq!(again, ["plug", "--format=vst3,clap", "--sign=Dev"]);
        let again = Options::parse(&again).unwrap();
        assert_eq!(again.dir(), opts.dir());
        assert_eq!(again.value("--sign"), Some("Dev"));
        assert!(!again.flag("--debug"));
    }
}
