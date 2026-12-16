//! Builds a plugin crate (a `cdylib` that calls `export_vst3!`), lays the
//! library out as a `.vst3` bundle named after the plugin, then loads the
//! bundle back through Superb's own VST3 host and plays a chord through it
//! (an instrument) or a tone (an effect), so a bundle that comes out of
//! here is known to load and sound.
//!
//! cargo run --example bundle --features vst3 -- examples/plugins/subtractive
//!
//! Add `--debug` for a debug build. The bundle lands in
//! `target/plugins/bundles`; copy it to `~/Library/Audio/Plug-Ins/VST3`
//! (macOS), `%COMMONPROGRAMFILES%\VST3` (Windows) or `~/.vst3` (Linux) to
//! use it in a DAW.

use std::path::{Path, PathBuf};
use std::process::Command;

use superb::primitives::buffers::PlanarBuffer;
use superb::primitives::graph::{BlockTime, ProcessContext};
use superb::primitives::midi::{MidiChannel, MidiEvent, MidiEventBuffer, MidiMessage};
use superb::primitives::plugins::vst3::{descriptors, load_class};
use superb::primitives::SampleRate;

type Error = Box<dyn std::error::Error>;

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let release = !args.iter().any(|a| a == "--debug");
    let dir = PathBuf::from(
        args.iter()
            .find(|a| !a.starts_with("--"))
            .map_or("examples/plugins/subtractive", |a| a.as_str()),
    );

    // 1. Build the library with cargo, beside Superb's own target folder.
    let manifest = dir.join("Cargo.toml");
    let package = package_name(&manifest)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"))
        .join("plugins");
    let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    build.args(["build", "--manifest-path"]).arg(&manifest);
    build.arg("--target-dir").arg(&target);
    if release {
        build.arg("--release");
    }
    if !build.status()?.success() {
        return Err(format!("building {} failed", dir.display()).into());
    }
    let library = target
        .join(if release { "release" } else { "debug" })
        .join(format!(
            "{}{}{}",
            std::env::consts::DLL_PREFIX,
            package.replace('-', "_"),
            std::env::consts::DLL_SUFFIX
        ));

    // 2. Lay it out under a working name, ask it what it is called, and lay
    //    it out again under that name.
    let out = target.join("bundles");
    let staging = layout(&out, &format!("{package}-staging"), &library)?;
    let found = descriptors(&staging);
    std::fs::remove_dir_all(&staging)?;
    let plugin = found?
        .into_iter()
        .next()
        .ok_or("the library exports no plugin class")?;
    let bundle = layout(&out, &plugin.name, &library)?;

    // 3. Load it back and play a C minor chord for a quarter of a second,
    //    or, for an effect, a 220 Hz tone at -12 dBFS through it.
    let effect = plugin.is_audio_effect() && !plugin.is_instrument();
    let mut instance = load_class(&bundle, &plugin.id)?;
    let rate = SampleRate::HZ_48K;
    let frames = 480;
    instance.activate(rate, frames)?;
    let mut chord = MidiEventBuffer::with_capacity(3);
    for note in [60, 63, 67] {
        let message = MidiMessage::note_on(MidiChannel::new(0)?, note, 100)?;
        chord.push(MidiEvent { frame: 0, message })?;
    }
    let none = MidiEventBuffer::with_capacity(0);
    let input = if effect {
        let tone = PlanarBuffer::sine(220.0, 0.25, rate, frames);
        PlanarBuffer::from_planes(&[tone.channel(0), tone.channel(0)])?
    } else {
        PlanarBuffer::new(0, frames)
    };
    let mut output = PlanarBuffer::new(2, frames);
    let mut peak = 0.0f32;
    for block in 0..25 {
        let ctx = ProcessContext {
            sample_rate: rate,
            frames,
            time: BlockTime {
                rolling: true,
                ..BlockTime::free_running()
            },
            midi: if block == 0 { &chord } else { &none },
            input_is_silent: !effect,
            input: None,
        };
        instance.process(&ctx, &input, &mut output);
        for ch in 0..2 {
            peak = output.channel(ch).iter().fold(peak, |p, s| p.max(s.abs()));
        }
    }
    instance.deactivate();

    println!("{}", bundle.display());
    println!(
        "  {} by {} {} ({}), class {}",
        plugin.name,
        plugin.vendor,
        plugin.version,
        plugin.features.join(", "),
        plugin.id
    );
    for p in instance.params() {
        println!(
            "  {:<10} {} .. {} (default {:.1})",
            p.name, p.min, p.max, p.default
        );
    }
    let what = if effect { "a tone" } else { "a chord" };
    if peak <= 0.0 {
        return Err(format!("it loaded, but {what} made no sound").into());
    }
    println!(
        "  loaded back and played {what}: peak {:.1} dBFS",
        20.0 * peak.log10()
    );
    Ok(())
}

/// `[package] name` from a manifest: the first `name = "..."` line.
fn package_name(manifest: &Path) -> Result<String, Error> {
    let text =
        std::fs::read_to_string(manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("name"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"').to_string())
        .next()
        .ok_or_else(|| format!("{}: no package name", manifest.display()).into())
}

/// Copies `library` into `<out>/<name>.vst3` as this platform lays a bundle
/// out (VST 3 SDK, "Plug-in Format Structure"), replacing an older one.
fn layout(out: &Path, name: &str, library: &Path) -> Result<PathBuf, Error> {
    let bundle = out.join(format!("{name}.vst3"));
    if bundle.exists() {
        std::fs::remove_dir_all(&bundle)?;
    }
    let contents = bundle.join("Contents");
    let arch = std::env::consts::ARCH;
    let binary = if cfg!(target_os = "macos") {
        contents.join("MacOS").join(name)
    } else if cfg!(windows) {
        let arch = if arch == "aarch64" { "arm64" } else { arch };
        contents
            .join(format!("{arch}-win"))
            .join(format!("{name}.vst3"))
    } else {
        contents
            .join(format!("{arch}-linux"))
            .join(format!("{name}.so"))
    };
    std::fs::create_dir_all(binary.parent().ok_or("no parent")?)?;
    std::fs::copy(library, &binary).map_err(|e| format!("{}: {e}", library.display()))?;
    if cfg!(target_os = "macos") {
        let id: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        std::fs::write(contents.join("Info.plist"), info_plist(name, &id))?;
        std::fs::write(contents.join("PkgInfo"), "BNDL????")?;
    }
    Ok(bundle)
}

fn info_plist(name: &str, id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>English</string>
    <key>CFBundleExecutable</key><string>{name}</string>
    <key>CFBundleIdentifier</key><string>dev.superb.plugin.{id}</string>
    <key>CFBundleName</key><string>{name}</string>
    <key>CFBundlePackageType</key><string>BNDL</string>
    <key>CFBundleSignature</key><string>????</string>
    <key>CFBundleVersion</key><string>1.0</string>
</dict>
</plist>
"#
    )
}
