//! `superb` (also `cargo superb`): everything between a plugin crate and
//! a plugin a DAW loads, and between a program and an app to give away.
//! The `superb` and `cargo-superb` binaries are this library's [`main`].
//!
//! ```text
//! superb plugin new "My Drive"                 a plugin crate with a React editor
//!                   [--instrument | --note-effect]
//! superb daw new "My DAW"                     a DAW with a React screen
//! superb bundle [DIR]                         build, bundle, sign, check a plugin or an app
//! superb install [DIR]                        ... and copy into the plugin folders
//! superb validate [BUNDLE...]                 load and play, then any validators on PATH
//! superb dev [DIR] [--ableton]                the editor (or the app) in a window, reloading on save
//! superb setup                                get Hermes for React editors (once)
//! ```
//!
//! Run `superb help` for the options.

mod app;
mod bundle;
mod check;
mod new;
mod plugin;

use std::path::PathBuf;
use std::process::{Command, ExitCode};

type Error = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Error>;

const HELP: &str = "\
superb: build, bundle, sign and check Superb plugins and DAWs (cargo superb works too)

USAGE
  superb plugin new NAME [--instrument | --note-effect] [--vendor NAME]
                    [--superb-path PATH]
  superb daw new NAME [--superb-path PATH]
  superb bundle [DIR] [OPTIONS]
  superb install [DIR] [OPTIONS]
  superb validate BUNDLE...
  superb dev [DIR] [--ableton]
  superb setup [--from-source] [--force]
  superb --version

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

  In a program's crate, one that opens a window with superb::daw::app,
  superb bundle packs an app instead (macOS): NAME.app, with everything it
  needs inside. The options are the same, without --format. Its name, id
  and icon go in Cargo.toml:
    [package.metadata.superb]
    name = \"My DAW\"
    id = \"com.you.my-daw\"
    icon = \"icon.png\"   (square, 1024 by 1024, or an .icns)

DEV
  superb dev opens the editor in a window of its own, with a test signal
  through the plugin, and reloads it whenever a file in ui/ changes. A
  Rust change builds the plugin again, writes params.gen.ts from its
  PARAMS and opens the window anew.
  In an app's crate it opens the app, and a file saved in ui/ reloads its
  screen. After a Rust change, close the window: it opens again with it.
  --ableton            macOS: install a debug build into the plugin folders
                       and open Ableton Live instead. Saving a file in ui/
                       reloads the editor inside Live. After a Rust change,
                       quit Live and run it again.

SETUP
  superb setup puts Hermes, the JavaScript engine React editors run on, in
  ~/.superb/hermes, once per machine. On macOS it downloads it ready-made;
  elsewhere it builds it, which needs git, cmake and ninja.
  --from-source        build it on macOS too
  --force              do it again even if it is already there

PLUGIN NEW AND DAW NEW OPTIONS
  --instrument         plugin: a synth that plays MIDI notes (default: an
                       effect)
  --note-effect        plugin: notes in, notes out: an arpeggiator to start
                       from
  --vendor NAME        plugin: the maker name DAWs show and group the plugin under
                       (default: \"Your Company\"; change it before shipping)
  --superb-path PATH   use a local checkout of Superb instead of the release
                       on crates.io (for working on Superb itself)

DIR is the crate (default: the current folder). A crate with a ui/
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
            Some((sub, rest)) if sub == "new" => new::plugin(&Options::parse(rest)?),
            _ => Err("superb plugin new NAME makes a plugin; see superb help".into()),
        };
    }
    if command == "daw" {
        return match rest.split_first() {
            Some((sub, rest)) if sub == "new" => new::daw(&Options::parse(rest)?),
            _ => Err("superb daw new NAME makes a DAW; see superb help".into()),
        };
    }
    let opts = Options::parse(rest)?;
    match command.as_str() {
        "new" => Err("superb plugin new NAME makes a plugin, and superb daw new NAME a DAW".into()),
        "app" => Err("superb app new is now superb daw new".into()),
        "bundle" => bundle::bundle(&opts),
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
        "setup" => setup(rest),
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("superb {}", env!("CARGO_PKG_VERSION"));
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

    /// The crate: the first positional argument, or here.
    pub(crate) fn dir(&self) -> PathBuf {
        self.positional
            .first()
            .map_or_else(|| PathBuf::from("."), PathBuf::from)
    }
}

/// Puts Hermes (the JavaScript engine React editors run on) into
/// `~/.superb/hermes`: hermes.sh, which reads the options in `args`.
fn setup(args: &[String]) -> Result<()> {
    let mut sh = Command::new("sh");
    sh.arg("-c").arg(include_str!("hermes.sh")).arg("hermes.sh");
    if !sh.args(args).status()?.success() {
        return Err("Hermes is not set up".into());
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
/// command fails: Apple's tools warn about signatures that are about to be
/// made again. Only macOS needs it.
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
    fn asking_for_the_version_or_help_is_not_an_error() {
        for ask in ["--version", "-V", "version", "--help", "-h", "help"] {
            assert!(run(vec![ask.into()]).is_ok(), "{ask}");
        }
        assert!(run(vec!["nope".into()]).is_err());
    }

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
    }
}
