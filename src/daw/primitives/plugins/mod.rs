//! # daw::primitives::plugins
//!
//! Plugin hosting.
//!
//! * [`PluginInstance`] — the format-agnostic contract a hosted plugin
//!   fulfils: descriptor, audio port layout, parameters, activate/process,
//!   latency, state. [`PluginDescriptor`] / [`ParamInfo`] describe it.
//! * [`PluginControl`] — the main-thread side of an instance that runs on
//!   the audio thread: read a parameter, save and restore the state.
//! * [`PluginNode`] — adapts any `Box<dyn PluginInstance>` to
//!   [`Node`](crate::audio::graph::Node), with a wait-free parameter queue so a UI
//!   thread can move plugin parameters while the graph runs.
//! * [`clap`] — a CLAP host built on the
//!   `clap-sys` bindings: load a `.clap` bundle (or an in-process entry),
//!   list descriptors, instantiate, and drive the plugin through the
//!   standard extensions (`params`, `state`, `latency`, `audio-ports`).
//! * [`scan`] — default search paths and directory scanning.
//! * [`vst3`] — VST3 effect hosting with the `vst3` feature (off by
//!   default), built on the `vst3` bindings: load a `.vst3` bundle, list its
//!   audio classes, instantiate one; parameters in plain units. Without the
//!   feature, a stub whose entry points report that instead of failing
//!   silently.
//!
//! Only `clap` and `vst3` (with its feature) contain `unsafe` code (FFI); the crate is
//! `deny(unsafe_op_in_unsafe_fn)` and every unsafe block states its
//! invariant.
//!
//! ```
//! use superb::audio::SampleRate;
//! use superb::audio::graph::nodes::SineNode;
//! use superb::audio::graph::{AudioGraph, BlockTime};
//! use superb::audio::midi::MidiEventBuffer;
//! use superb::daw::primitives::plugins::{ParamChange, PluginNode};
//!
//! # struct Gain { gain: f64, active: bool, desc: superb::daw::primitives::plugins::PluginDescriptor }
//! # impl superb::daw::primitives::plugins::PluginInstance for Gain {
//! #     fn descriptor(&self) -> &superb::daw::primitives::plugins::PluginDescriptor { &self.desc }
//! #     fn ports(&self) -> superb::daw::primitives::plugins::AudioPortLayout { superb::daw::primitives::plugins::AudioPortLayout { inputs: 1, outputs: 1 } }
//! #     fn params(&self) -> &[superb::daw::primitives::plugins::ParamInfo] { &[] }
//! #     fn param_value(&self, _id: u32) -> superb::audio::Result<f64> { Ok(self.gain) }
//! #     fn set_param(&mut self, _id: u32, v: f64) -> superb::audio::Result<()> { self.gain = v; Ok(()) }
//! #     fn activate(&mut self, _r: SampleRate, _m: usize) -> superb::audio::Result<()> { self.active = true; Ok(()) }
//! #     fn deactivate(&mut self) { self.active = false; }
//! #     fn is_active(&self) -> bool { self.active }
//! #     fn reset(&mut self) {}
//! #     fn process(&mut self, _c: &superb::audio::graph::ProcessContext<'_>, i: &superb::audio::buffers::PlanarBuffer, o: &mut superb::audio::buffers::PlanarBuffer) -> superb::audio::graph::ProcessStatus {
//! #         o.copy_from(i).unwrap(); o.apply_gain(self.gain as f32); superb::audio::graph::ProcessStatus::Normal }
//! #     fn latency_frames(&self) -> usize { 0 }
//! #     fn save_state(&mut self) -> superb::audio::Result<Vec<u8>> { Ok(Vec::new()) }
//! #     fn load_state(&mut self, _b: &[u8]) -> superb::audio::Result<()> { Ok(()) }
//! # }
//! # let instance = Box::new(Gain { gain: 1.0, active: false, desc: superb::daw::primitives::plugins::PluginDescriptor::new(superb::daw::primitives::plugins::PluginFormat::Clap, "x", "gain") });
//! // `instance` comes from `superb::daw::primitives::plugins::clap::ClapBundle::instantiate` (or any
//! // other `PluginInstance`); wrap it in a node and place it in the graph.
//! let mut node = PluginNode::new(instance);
//! let mut params = node.take_param_sender().unwrap();
//!
//! let mut graph = AudioGraph::new();
//! let osc = graph.add_node(Box::new(SineNode::new(440.0, 1.0, 1)));
//! let fx = graph.add_node(Box::new(node));
//! graph.connect(osc, fx).unwrap();
//! graph.set_output(fx).unwrap();
//! graph.prepare(SampleRate::HZ_48K, 256).unwrap();
//!
//! params.push(ParamChange::new(0, 0.5)).unwrap(); // from the UI thread
//! graph.process(BlockTime::free_running(), 256, &MidiEventBuffer::with_capacity(0), None).unwrap();
//! assert!(graph.output().peak() <= 0.5 + 1e-6);
//! ```

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

#[allow(unsafe_code)]
pub mod clap;
mod instrument;
mod model;
mod node;
pub mod scan;
#[cfg_attr(feature = "vst3", allow(unsafe_code))]
pub mod vst3;

pub use instrument::PluginInstrumentNode;
pub use model::{
    AudioPortLayout, EditorParent, HostedEditor, ParamChange, ParamInfo, PluginChange,
    PluginControl, PluginDescriptor, PluginFormat, PluginInstance, PluginParamId, PluginRequests,
};
pub use node::PluginNode;
