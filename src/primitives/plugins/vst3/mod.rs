//! VST3 hosting: audio effects, behind the `vst3` feature.
//!
//! With the feature, `Vst3Module` loads a `.vst3` bundle (the layout of
//! the platform: `Contents/MacOS`, `Contents/<arch>-win` or
//! `Contents/<arch>-linux`), calls its entry function and lists its audio
//! classes; `Vst3Plugin` is one instance, implementing [`PluginInstance`],
//! and `Vst3Control` its main-thread side. `load_class` and
//! `descriptors` are the short ways in, and the session's default loader
//! and [`scan`](super::scan) use them. A class is named by its VST3 class
//! id as 32 hex digits, which [`PluginDescriptor::id`](super::PluginDescriptor::id) and a session's
//! `PluginRef::id` hold.
//!
//! What is hosted: the main audio input and output bus of an effect, note
//! events on its first event bus, sample-accurate parameter changes,
//! transport, latency, and state (the processor's and the controller's,
//! with `setComponentState` after a load). Not yet: instruments as track
//! sources, editors, side chains and other extra buses, and acting on
//! `restartComponent` (`Vst3Plugin::take_restart_flags` records it).
//!
//! **Parameters are in plain units**, the plugin's own (dB, ms, Hz):
//! [`ParamInfo`](super::ParamInfo) ranges, values read and values set are
//! converted with the controller's `normalizedParamToPlain` and
//! `plainParamToNormalized`, so a saved session holds the values a user
//! sees. VST3 calls those two main-thread functions; this host also calls
//! them from `set_param_at` and `process` on the audio thread, where they
//! are pure mappings in plugins built on the VST 3 SDK.
//!
//! Without the feature this module is a stub: [`load`] returns
//! [`unsupported`] and [`AVAILABLE`] is `false`, so an application can show
//! an honest message instead of an empty plugin list.
//!
//! The bindings are the `vst3` crate (MIT OR Apache-2.0), generated from
//! the VST 3 SDK headers, which are MIT-licensed from 3.8.0; no SDK
//! download is needed to build.
//!
//! ```
//! use superb::primitives::plugins::vst3::{load, unsupported, AVAILABLE};
//!
//! let err = load("/nonexistent/plugin.vst3").err().unwrap();
//! if AVAILABLE {
//!     assert!(err.to_string().contains("not found"));
//! } else {
//!     assert_eq!(err, unsupported());
//!     assert!(err.to_string().contains("VST3"));
//! }
//! ```

use std::path::Path;

#[cfg(feature = "vst3")]
use crate::primitives::plugins::PluginDescriptor;
use crate::primitives::plugins::PluginInstance;
use crate::primitives::{Result, SuperbError};

#[cfg(feature = "vst3")]
mod bundle;
#[cfg(feature = "vst3")]
mod editor;
#[cfg(feature = "vst3")]
mod host;
#[cfg(feature = "vst3")]
mod instance;
#[cfg(feature = "vst3")]
mod module;
#[cfg(all(test, feature = "vst3"))]
pub(crate) mod test_bundle;

#[cfg(feature = "vst3")]
pub use editor::Vst3Editor;
#[cfg(feature = "vst3")]
pub use instance::{Vst3Control, Vst3Plugin};
#[cfg(feature = "vst3")]
pub use module::Vst3Module;

/// `true` when VST3 hosting is compiled in (feature `vst3`).
pub const AVAILABLE: bool = cfg!(feature = "vst3");

/// The error every VST3 entry point returns without the `vst3` feature.
pub fn unsupported() -> SuperbError {
    SuperbError::Unsupported("VST3 hosting is not implemented; only CLAP plugins can be loaded (see docs/primitives/plugins.md)".into())
}

/// Loads the first audio effect class of a `.vst3` bundle (the first
/// audio class if none says it is an effect). Without the `vst3` feature,
/// always fails with [`unsupported`].
pub fn load(path: impl AsRef<Path>) -> Result<Box<dyn PluginInstance>> {
    #[cfg(feature = "vst3")]
    {
        let module = Vst3Module::load(path.as_ref())?;
        let classes = module.descriptors();
        let class = classes
            .iter()
            .find(|d| d.is_audio_effect())
            .or_else(|| classes.first())
            .ok_or_else(|| {
                SuperbError::Message(format!("{}: no audio class", path.as_ref().display()))
            })?;
        Ok(Box::new(module.instantiate(&class.id)?))
    }
    #[cfg(not(feature = "vst3"))]
    {
        let _ = path.as_ref();
        Err(unsupported())
    }
}

/// Loads the class of a `.vst3` bundle whose class id, as 32 hex digits,
/// is `id` ([`PluginDescriptor::id`] of a VST3 plugin).
#[cfg(feature = "vst3")]
pub fn load_class(path: impl AsRef<Path>, id: &str) -> Result<Box<dyn PluginInstance>> {
    Ok(Box::new(Vst3Module::load(path)?.instantiate(id)?))
}

/// The audio classes of a `.vst3` bundle, as descriptors (format `Vst3`,
/// `id` the class id in hex, `features` from the VST3 sub-categories:
/// `Fx` is `audio-effect`, `Instrument` is `instrument`).
#[cfg(feature = "vst3")]
pub fn descriptors(path: impl AsRef<Path>) -> Result<Vec<PluginDescriptor>> {
    Ok(Vst3Module::load(path)?.descriptors())
}

#[cfg(all(test, not(feature = "vst3")))]
mod tests {
    use super::*;

    #[test]
    fn everything_is_unsupported() {
        let err = load("/nonexistent/plugin.vst3").err().unwrap();
        assert!(err.to_string().contains("VST3"));
        assert_eq!(err, unsupported());
    }
}

#[cfg(all(test, feature = "vst3"))]
mod tests {
    use super::test_bundle::{bundle, CLASS};
    use super::*;
    use crate::primitives::buffers::PlanarBuffer;
    use crate::primitives::graph::nodes::ConstantNode;
    use crate::primitives::graph::{
        live_pair, BlockTime, GraphEditor, ProcessContext, ProcessStatus,
    };
    use crate::primitives::midi::MidiEventBuffer;
    use crate::primitives::plugins::scan::scan_directory;
    use crate::primitives::plugins::{AudioPortLayout, ParamChange, PluginFormat, PluginNode};
    use crate::primitives::realtime::assert_no_alloc;
    use crate::primitives::realtime::spsc::Producer;
    use crate::primitives::realtime::thread::with_rt;
    use crate::primitives::SampleRate;

    const R: SampleRate = SampleRate::HZ_48K;
    const GAIN: u32 = 0;

    fn ctx(midi: &MidiEventBuffer, frames: usize) -> ProcessContext<'_> {
        ProcessContext {
            sample_rate: R,
            frames,
            time: BlockTime {
                rolling: true,
                ..BlockTime::free_running()
            },
            midi,
            input_is_silent: false,
            input: None,
        }
    }

    fn ramp(frames: usize) -> PlanarBuffer {
        let mut b = PlanarBuffer::new(2, frames);
        for ch in 0..2 {
            for (f, s) in b.channel_mut(ch).iter_mut().enumerate() {
                *s = (f as f32 + 1.0) * if ch == 0 { 1.0 } else { -1.0 };
            }
        }
        b
    }

    fn render(plugin: &mut dyn PluginInstance, frames: usize) -> (PlanarBuffer, PlanarBuffer) {
        let midi = MidiEventBuffer::with_capacity(0);
        let input = ramp(frames);
        let mut output = PlanarBuffer::new(2, frames);
        assert_eq!(
            plugin.process(&ctx(&midi, frames), &input, &mut output),
            ProcessStatus::Normal
        );
        (input, output)
    }

    #[test]
    fn the_test_plugin_is_scanned_and_described() {
        let bundle = bundle();
        let report = scan_directory(bundle.parent().unwrap(), PluginFormat::Vst3).unwrap();
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        assert_eq!(
            report.plugins.len(),
            1,
            "the controller class is not listed"
        );
        let found = &report.plugins[0];
        assert_eq!(found.format, PluginFormat::Vst3);
        assert_eq!(found.id, CLASS);
        assert_eq!(found.name, "Superb Test Gain");
        assert_eq!(found.vendor, "Superb");
        assert_eq!(found.version, "1.0.0");
        assert_eq!(found.features, ["audio-effect", "stereo"]);
        assert!(found.is_audio_effect());
        assert_eq!(found.path, bundle);
        assert_eq!(descriptors(&bundle).unwrap(), report.plugins);
        let module = Vst3Module::load(&bundle).unwrap();
        assert_eq!(module.path(), bundle.as_path());
        assert!(format!("{module:?}").contains("classes: 1"));
        assert!(module
            .instantiate("00000000000000000000000000000000")
            .is_err());
        assert!(module.instantiate("gain").is_err());
        assert!(load(&bundle).is_ok(), "the first effect class");
    }

    #[test]
    fn a_parameter_set_before_any_block_is_in_the_saved_state() {
        let mut plugin = load_class(bundle(), CLASS).unwrap();
        plugin.set_param(GAIN, 0.25).unwrap();
        // No block has run: the save flushes the change to the processor.
        let state = plugin.save_state().unwrap();
        assert!(!plugin.is_active(), "left inactive as it was");
        let mut fresh = load_class(bundle(), CLASS).unwrap();
        fresh.load_state(&state).unwrap();
        assert_eq!(fresh.param_value(GAIN).unwrap(), 0.25);
        // And the plugin still plays from where it was set.
        plugin.activate(R, 16).unwrap();
        let midi = MidiEventBuffer::with_capacity(0);
        let mut input = PlanarBuffer::new(2, 16);
        input.fill(1.0);
        let mut output = PlanarBuffer::new(2, 16);
        plugin.process(&ctx(&midi, 16), &input, &mut output);
        assert!((output.channel(0)[15] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn restart_flags_reach_the_control_handle_as_requests() {
        use crate::primitives::plugins::PluginRequests;
        use vst3::Steinberg::Vst::RestartFlags_ as F;
        let plugin = Vst3Module::load(bundle())
            .unwrap()
            .instantiate(CLASS)
            .unwrap();
        let control = plugin.control().unwrap();
        assert!(!control.take_requests().any());
        plugin.raise_restart_for_test(F::kParamValuesChanged);
        assert_eq!(
            control.take_requests(),
            PluginRequests {
                reload: false,
                values: true
            }
        );
        for flag in [
            F::kReloadComponent,
            F::kIoChanged,
            F::kLatencyChanged,
            F::kParamTitlesChanged,
            F::kParamIDMappingChanged,
        ] {
            plugin.raise_restart_for_test(flag);
            assert!(control.take_requests().reload, "flag {flag}");
        }
        plugin.raise_restart_for_test(F::kMidiCCAssignmentChanged);
        assert!(!control.take_requests().any(), "nothing to act on");
    }

    #[test]
    fn parameters_are_plain_and_land_on_their_frame() {
        let mut plugin = load_class(bundle(), CLASS).unwrap();
        assert_eq!(
            plugin.ports(),
            AudioPortLayout {
                inputs: 2,
                outputs: 2
            }
        );
        let params = plugin.params().to_vec();
        assert_eq!(params.len(), 1);
        let gain = &params[0];
        assert_eq!((gain.id.raw(), gain.name.as_str()), (GAIN, "Gain"));
        assert_eq!(
            (gain.min, gain.max, gain.default),
            (0.0, 2.0, 1.0),
            "plain units"
        );
        assert!(gain.automatable && !gain.stepped && !gain.hidden && !gain.bypass);
        assert_eq!(plugin.param_value(GAIN).unwrap(), 1.0);
        assert!(plugin.param_value(9).is_err());
        assert!(plugin.set_param(9, 1.0).is_err());

        // Set while inactive: read back at once, heard from the first block.
        plugin.set_param(GAIN, 0.5).unwrap();
        assert_eq!(plugin.param_value(GAIN).unwrap(), 0.5);
        let midi = MidiEventBuffer::with_capacity(0);
        let mut out = PlanarBuffer::new(2, 64);
        let inactive = plugin.process(&ctx(&midi, 64), &ramp(64), &mut out);
        assert_eq!(
            inactive,
            ProcessStatus::Silent,
            "nothing runs until activated"
        );
        plugin.activate(R, 64).unwrap();
        assert!(plugin.is_active());
        assert_eq!(plugin.latency_frames(), 32);
        let (input, output) = render(plugin.as_mut(), 64);
        for ch in 0..2 {
            for (o, i) in output.channel(ch).iter().zip(input.channel(ch)) {
                assert_eq!(*o, i * 0.5);
            }
        }
        // A change 16 frames into the block lands there.
        plugin.set_param_at(GAIN, 2.0, 16).unwrap();
        let (input, output) = render(plugin.as_mut(), 64);
        for f in 0..64 {
            let expected = input.channel(0)[f] * if f < 16 { 0.5 } else { 2.0 };
            assert_eq!(output.channel(0)[f], expected, "frame {f}");
        }
        assert_eq!(plugin.param_value(GAIN).unwrap(), 2.0);
        // Past the end of the block lands on its last frame.
        plugin.set_param_at(GAIN, 1.0, 1_000).unwrap();
        let (input, output) = render(plugin.as_mut(), 64);
        assert_eq!(output.channel(0)[62], input.channel(0)[62] * 2.0);
        assert_eq!(output.channel(0)[63], input.channel(0)[63]);
        plugin.reset();
        plugin.deactivate();
        assert!(!plugin.is_active());
        let mut seen = Vec::new();
        plugin.drain_changes(&mut |c| seen.push(c));
        assert!(seen.is_empty(), "the plugin changed nothing itself");
    }

    #[test]
    fn state_round_trips_and_the_control_handle_reads_beside_the_instance() {
        let mut a = load_class(bundle(), CLASS).unwrap();
        a.activate(R, 32).unwrap();
        a.set_param(GAIN, 1.5).unwrap();
        render(a.as_mut(), 32);
        let state = a.save_state().unwrap();
        let control = a.control().unwrap();
        assert_eq!(control.param_value(GAIN).unwrap(), 1.5);
        assert_eq!(control.save_state().unwrap(), state);

        let mut b = load_class(bundle(), CLASS).unwrap();
        assert_eq!(b.param_value(GAIN).unwrap(), 1.0);
        b.load_state(&state).unwrap();
        assert_eq!(b.param_value(GAIN).unwrap(), 1.5, "the controller followed");
        b.activate(R, 32).unwrap();
        let (input, output) = render(b.as_mut(), 32);
        assert_eq!(output.channel(1)[5], input.channel(1)[5] * 1.5);
        assert!(b.load_state(b"not this plugin's state").is_err());
        assert_eq!(
            b.param_value(GAIN).unwrap(),
            1.5,
            "a refused state changes nothing"
        );

        // Loaded through the handle while the instance is elsewhere.
        let c = load_class(bundle(), CLASS).unwrap();
        let handle = c.control().unwrap();
        handle.load_state(&state).unwrap();
        assert_eq!(c.param_value(GAIN).unwrap(), 1.5);
        drop(a);
        assert!(control.param_value(GAIN).is_err(), "the instance is gone");
        assert!(control.save_state().is_err());
        assert!(control.load_state(&state).is_err());
        drop(c);
        assert!(handle.param_value(GAIN).is_err());
    }

    #[test]
    fn processing_never_allocates() {
        let mut plugin = load_class(bundle(), CLASS).unwrap();
        plugin.activate(R, 64).unwrap();
        let midi = MidiEventBuffer::with_capacity(0);
        let input = ramp(64);
        let mut output = PlanarBuffer::new(2, 64);
        render(plugin.as_mut(), 64);
        with_rt(|| {
            assert_no_alloc(|| {
                for i in 0..16 {
                    plugin
                        .set_param_at(GAIN, (i % 4) as f64 * 0.5, i * 3)
                        .unwrap();
                    plugin.process(&ctx(&midi, 64), &input, &mut output);
                    plugin.drain_changes(&mut |_| {});
                }
            });
        });
        assert_eq!(plugin.param_value(GAIN).unwrap(), 1.5);
    }

    /// Publishes `constant → plugin node → output` and returns the node's
    /// parameter queue.
    fn publish(editor: &mut GraphEditor, mut node: PluginNode) -> Producer<ParamChange> {
        let params = node.take_param_sender().unwrap();
        let graph = editor.graph_mut();
        let source = graph.add_node(Box::new(ConstantNode::new(1.0, 2)));
        let plugin = graph.add_node(Box::new(node));
        graph.connect(source, plugin).unwrap();
        graph.set_output(plugin).unwrap();
        editor.publish().unwrap();
        params
    }

    #[test]
    fn the_instance_crosses_graph_swaps_without_allocating() {
        const KEY: u64 = 3;
        let ports = AudioPortLayout {
            inputs: 2,
            outputs: 2,
        };
        let (mut editor, mut live) = live_pair();
        editor.configure(R, 64);
        let midi = MidiEventBuffer::with_capacity(0);
        let plugin = load_class(bundle(), CLASS).unwrap();
        let mut params = publish(&mut editor, PluginNode::new(plugin).carried_as(KEY));
        params.push(ParamChange::new(GAIN, 0.25)).unwrap();
        let mut time = BlockTime::free_running();
        live.process(time, 64, &midi, None).unwrap();
        time = time.advanced_by(64, R);
        assert_eq!(live.output().channel(0), &[0.25; 64]);
        for round in 0..3 {
            publish(
                &mut editor,
                PluginNode::adopting(KEY, "Superb Test Gain", ports, 32),
            );
            with_rt(|| {
                assert_no_alloc(|| {
                    for _ in 0..4 {
                        live.process(time, 64, &midi, None).unwrap();
                        time = time.advanced_by(64, R);
                        assert!(live.output().channel(0).iter().all(|&s| s == 0.25));
                    }
                });
            });
            editor.try_reclaim();
            assert_eq!(live.swap_count(), round + 2);
        }
    }

    fn note(on: bool, frame: u32) -> MidiEventBuffer {
        use crate::primitives::midi::{MidiChannel, MidiEvent, MidiMessage};
        let channel = MidiChannel::new(0).unwrap();
        let message = if on {
            MidiMessage::note_on(channel, 60, 100)
        } else {
            MidiMessage::note_off(channel, 60, 0)
        };
        let mut midi = MidiEventBuffer::with_capacity(1);
        midi.push(MidiEvent {
            frame,
            message: message.unwrap(),
        })
        .unwrap();
        midi
    }

    /// `examples/plugins/drive`, a `dsp::Effect` exported with `Fx`, hosted
    /// as an effect: an input bus, and the input changed in place.
    #[test]
    fn the_exported_drive_effect_processes_its_input() {
        let bundle = super::test_bundle::drive_bundle();
        let found = descriptors(&bundle).unwrap();
        let drive = &found[0];
        assert_eq!(drive.name, "Drive");
        assert!(drive.is_audio_effect() && !drive.is_instrument());
        let mut plugin = load_class(&bundle, &drive.id).unwrap();
        assert_eq!(
            plugin.ports(),
            AudioPortLayout {
                inputs: 2,
                outputs: 2
            }
        );
        plugin.activate(R, 64).unwrap();
        let none = MidiEventBuffer::with_capacity(0);
        let mut input = PlanarBuffer::new(2, 64);
        input.fill(0.25);
        let mut out = PlanarBuffer::new(2, 64);
        plugin.process(&ctx(&none, 64), &input, &mut out);
        let driven = (0.25f32 * 10f32.powf(12.0 / 20.0)).tanh();
        assert!(
            (out.channel(0)[10] - driven).abs() < 1e-4,
            "{}",
            out.channel(0)[10]
        );
        let drive = plugin.params()[0].id.raw();
        plugin.set_param(drive, 0.0).unwrap();
        // The drive glides to a new setting over 20 ms (no click): wait it out.
        for _ in 0..20 {
            plugin.process(&ctx(&none, 64), &input, &mut out);
        }
        assert!(
            (out.channel(1)[10] - 0.25f32.tanh()).abs() < 1e-4,
            "no drive"
        );
    }

    /// The website's plugin (`examples/plugins/subtractive`, made with
    /// `export_vst3!`) hosted here: described, played, released, saved.
    #[test]
    fn the_exported_subtractive_synth_plays_through_the_host() {
        let bundle = super::test_bundle::sub_bundle();
        let found = descriptors(&bundle).unwrap();
        assert_eq!(found.len(), 1);
        let sub = &found[0];
        assert_eq!(
            (sub.name.as_str(), sub.vendor.as_str(), sub.version.as_str()),
            ("Sub", "Superb", "0.1.0")
        );
        assert!(sub.is_instrument() && !sub.is_audio_effect());
        assert_eq!(sub.id.len(), 32);

        let mut plugin = load_class(&bundle, &sub.id).unwrap();
        assert_eq!(
            plugin.ports(),
            AudioPortLayout {
                inputs: 0,
                outputs: 2
            }
        );
        // Its own parameters; the rest are hidden MIDI controller mappings.
        let names: Vec<&str> = plugin
            .params()
            .iter()
            .filter(|p| !p.hidden)
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["Cutoff", "Release"]);
        let cutoff = &plugin.params()[0];
        assert_eq!((cutoff.min, cutoff.max), (20.0, 20_000.0), "plain Hz");
        assert!((cutoff.default - 1_200.0).abs() < 0.01);

        plugin.activate(R, 64).unwrap();
        let none = MidiEventBuffer::with_capacity(0);
        let input = PlanarBuffer::new(0, 64);
        let mut out = PlanarBuffer::new(2, 64);
        plugin.process(&ctx(&none, 64), &input, &mut out);
        assert!(
            out.channel(0).iter().all(|&s| s == 0.0),
            "silent until a note"
        );
        plugin.process(&ctx(&note(true, 16), 64), &input, &mut out);
        assert!(out.channel(0)[..16].iter().all(|&s| s == 0.0));
        assert!(
            out.channel(0)[16..].iter().any(|&s| s != 0.0),
            "the note starts on its frame"
        );
        assert_eq!(out.channel(0), out.channel(1));

        // Parameters by their stable ids, not their places.
        let (cutoff, release) = (plugin.params()[0].id.raw(), plugin.params()[1].id.raw());
        // No release time: the note-off silences it at once.
        plugin.set_param(release, 0.0).unwrap();
        plugin.process(&ctx(&none, 64), &input, &mut out);
        assert_eq!(plugin.param_value(release).unwrap(), 0.0);
        plugin.process(&ctx(&note(false, 0), 64), &input, &mut out);
        plugin.process(&ctx(&none, 64), &input, &mut out);
        assert!(out.channel(0).iter().all(|&s| s == 0.0), "released");

        // State is the parameters, in plain units.
        plugin.set_param(cutoff, 440.0).unwrap();
        plugin.process(&ctx(&none, 64), &input, &mut out);
        let state = plugin.save_state().unwrap();
        let mut other = load_class(&bundle, &sub.id).unwrap();
        other.load_state(&state).unwrap();
        assert!((other.param_value(cutoff).unwrap() - 440.0).abs() < 0.01);
        assert_eq!(other.param_value(release).unwrap(), 0.0);
        assert_eq!(
            other.save_state().unwrap(),
            state,
            "getState after setState gives the same state back"
        );
        // The restored instance plays with the restored values: no release.
        other.activate(R, 64).unwrap();
        other.process(&ctx(&note(true, 0), 64), &input, &mut out);
        assert!(out.channel(0).iter().any(|&s| s != 0.0));
        other.process(&ctx(&note(false, 0), 64), &input, &mut out);
        other.process(&ctx(&none, 64), &input, &mut out);
        assert!(out.channel(0).iter().all(|&s| s == 0.0), "released at once");
        other.deactivate();
        plugin.deactivate();
    }
}
