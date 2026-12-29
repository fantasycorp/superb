//! Checking a bundle: load it through Superb's own VST3 or CLAP host and
//! play it (a chord through an instrument or a note effect, a tone through
//! an effect), then
//! run whichever outside validators are installed: `pluginval` (VST3, Audio
//! Unit), `clap-validator` (CLAP), `auval` (Audio Unit, macOS).

use std::path::Path;
use std::process::Command;

use superb::primitives::buffers::PlanarBuffer;
use superb::primitives::graph::{BlockTime, ProcessContext};
use superb::primitives::midi::{MidiChannel, MidiEvent, MidiEventBuffer, MidiMessage};
use superb::primitives::plugins::clap::ClapBundle;
use superb::primitives::plugins::vst3;
use superb::primitives::plugins::{PluginDescriptor, PluginInstance};
use superb::primitives::SampleRate;

use crate::plugin::Info;
use crate::{on_path, run_checked, Result};

/// What a plugin is played, and what should come of it.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Effect,
    Instrument,
    /// Sends notes and makes no sound. Superb's hosts do not read the notes
    /// back, so all there is to see here is that it runs.
    NoteEffect,
}

/// Loads `bundle` back and plays it; fails if an effect or an instrument
/// stays silent.
pub fn load_and_play(bundle: &Path, format: &str, info: &Info) -> Result<()> {
    let (descriptor, instance) = load(bundle, format, Some(&info.id))?;
    let kind = match info.kind.as_str() {
        "effect" => Kind::Effect,
        "note-effect" => Kind::NoteEffect,
        _ => Kind::Instrument,
    };
    report(&descriptor, instance, kind)
}

/// Loads the first plugin in a bundle (by `id` when given).
fn load(
    bundle: &Path,
    format: &str,
    id: Option<&str>,
) -> Result<(PluginDescriptor, Box<dyn PluginInstance>)> {
    match format {
        "vst3" => {
            // A VST3 class id is not the plugin id: take the first class.
            let descriptor = vst3::descriptors(bundle)?
                .into_iter()
                .next()
                .ok_or("the bundle has no plugin class")?;
            let instance = vst3::load_class(bundle, &descriptor.id)?;
            Ok((descriptor, instance))
        }
        "clap" => {
            let clap = ClapBundle::load(bundle)?;
            let descriptor = clap
                .descriptors()
                .into_iter()
                .find(|d| id.is_none_or(|id| d.id == id))
                .ok_or("the bundle has no plugin")?;
            let instance = clap.instantiate(&descriptor.id)?;
            Ok((descriptor, Box::new(instance)))
        }
        other => Err(format!("cannot load {other} bundles here").into()),
    }
}

/// Plays a C minor chord (an instrument or a note effect) or a 220 Hz tone
/// at -12 dBFS (an effect) for a quarter of a second and returns the output's peak.
fn play(instance: &mut dyn PluginInstance, kind: Kind) -> Result<f32> {
    let effect = kind == Kind::Effect;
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
    // A note effect may have no audio output at all.
    let channels = if kind == Kind::NoteEffect {
        instance.ports().outputs
    } else {
        2
    };
    let mut output = PlanarBuffer::new(channels, frames);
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
        for ch in 0..channels {
            peak = output.channel(ch).iter().fold(peak, |p, s| p.max(s.abs()));
        }
    }
    instance.deactivate();
    Ok(peak)
}

fn report(
    descriptor: &PluginDescriptor,
    mut instance: Box<dyn PluginInstance>,
    kind: Kind,
) -> Result<()> {
    let peak = play(instance.as_mut(), kind)?;
    let what = if kind == Kind::Effect {
        "a tone"
    } else {
        "a chord"
    };
    println!(
        "  {} by {} {} ({:?}), {} parameters",
        descriptor.name,
        descriptor.vendor,
        descriptor.version,
        descriptor.format,
        instance.params().len()
    );
    if kind == Kind::NoteEffect {
        println!("  loaded back and ran {what} through it (the notes it sends are not checked)");
        return Ok(());
    }
    if peak <= 0.0 {
        return Err(format!("{}: it loaded, but {what} made no sound", descriptor.name).into());
    }
    println!(
        "  loaded back and played {what}: peak {:.1} dBFS",
        20.0 * peak.log10()
    );
    Ok(())
}

/// `superb validate BUNDLE`.
pub fn validate(bundle: &Path) -> Result<()> {
    let extension = bundle
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();
    match extension.as_str() {
        "vst3" | "clap" => {
            let (descriptor, instance) = load(bundle, &extension, None)?;
            let kind = if descriptor.is_note_effect() {
                Kind::NoteEffect
            } else if descriptor.is_audio_effect() && !descriptor.is_instrument() {
                Kind::Effect
            } else {
                Kind::Instrument
            };
            report(&descriptor, instance, kind)?;
        }
        "component" => {}
        _ => return Err("not a .vst3, .component or .clap bundle".into()),
    }
    let mut ran = false;
    if extension != "clap" && on_path("pluginval") {
        ran = true;
        run_checked(
            Command::new("pluginval")
                .args(["--strictness-level", "5", "--skip-gui-tests", "--validate"])
                .arg(bundle),
            "pluginval",
        )?;
    }
    if extension == "clap" && on_path("clap-validator") {
        ran = true;
        run_checked(
            Command::new("clap-validator").arg("validate").arg(bundle),
            "clap-validator",
        )?;
    }
    if extension == "component" {
        ran = true;
        let codes = component_codes(bundle)?;
        run_checked(
            Command::new("auval").arg("-v").args(&codes),
            "auval (install the component first: superb install)",
        )?;
    }
    if !ran {
        println!("  (install pluginval or clap-validator to run their checks too)");
    }
    Ok(())
}

/// `auval` on an installed Audio Unit.
pub fn auval(info: &Info) -> Result<()> {
    let Some(au) = &info.au else {
        return Ok(());
    };
    if !on_path("auval") {
        return Ok(());
    }
    run_checked(
        Command::new("auval")
            .arg("-v")
            .args([&au.kind, &au.subtype, &au.manufacturer]),
        "auval",
    )
}

/// The type, subtype and manufacturer codes in a component's Info.plist.
fn component_codes(bundle: &Path) -> Result<[String; 3]> {
    let plist = std::fs::read_to_string(bundle.join("Contents/Info.plist"))?;
    let code = |key: &str| -> Result<String> {
        let at = plist
            .find(&format!("<key>{key}</key>"))
            .ok_or_else(|| format!("Info.plist has no {key}"))?;
        let rest = &plist[at..];
        let start = rest.find("<string>").ok_or("malformed Info.plist")? + "<string>".len();
        let end = rest[start..]
            .find("</string>")
            .ok_or("malformed Info.plist")?;
        Ok(rest[start..start + end].to_string())
    };
    Ok([code("type")?, code("subtype")?, code("manufacturer")?])
}
