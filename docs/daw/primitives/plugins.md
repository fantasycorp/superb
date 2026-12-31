# daw::primitives::plugins

Hosting other people's plugins: one model for every format, a graph node, a CLAP host and a VST3 host.

This is the engine under the [`plugins` flow](../plugins.md), which is
the easier way to use plugins in a session. To write a plugin, see
[Plugins](../../plugin/index.md).

## Purpose

`daw::primitives::plugins` is built on `audio::graph`. It turns an
external plugin into a `superb::audio::graph::Node`, so a hosted effect or
instrument takes part in scheduling, silence propagation, MIDI routing and
latency compensation like any built-in node. CLAP is the default backend;
VST3 needs the `vst3` feature.

Third-party deps (all behind the `daw` feature): `clap-sys` 0.5
(MIT/Apache-2.0, plain FFI bindings to the CLAP ABI) and `libloading` 0.7
(ISC). Behind `vst3`: the `vst3` crate pinned `=0.3.0` (MIT OR Apache-2.0,
bindings generated from the VST 3 SDK headers, which are MIT from 3.8.0;
no SDK download needed) and the same `libloading`.

## Key types

* `PluginInstance` — the contract: `descriptor`, `ports`, `params`,
  `param_value`, `set_param` (queues for the next block, or flushes
  immediately while inactive), `set_param_at` (the same, on a frame
  inside the block), `activate`/`deactivate`/`is_active`, `reset`,
  `process`, `drain_changes` (what the plugin changed itself, after a
  block), `latency_frames`, `save_state`/`load_state`, `control()`
  for its main-thread side, and `has_editor`/`create_editor` for its
  window.
* `HostedEditor` — a plugin's own window content (VST3 and CLAP):
  `size`, `attach(EditorParent)` inside a native window of yours,
  `resize`, `set_resize_callback`, `detach`.
* `PluginControl` — what the control thread keeps once the instance is in
  a running graph: `param_value`, `save_state`, `load_state`,
  `create_editor`, and `service`, which gives the plugin its main-thread
  time (timers, a call back it asked for). CLAP lets these main-thread calls run beside `process`; `clap::ClapControl` makes
  them, and fails cleanly once the instance is dropped.
* `PluginDescriptor` (`format`, `id`, `name`, `vendor`, `version`,
  `features`, `path`; `is_instrument`/`is_audio_effect`), `ParamInfo`
  (`id`, `name`, `module`, `min`/`max`/`default`, `automatable`, `stepped`,
  `hidden`, `readonly`, `bypass`), `AudioPortLayout` (`inputs`/`outputs`
  channel counts of the main ports), `ParamChange` (`id`, `value`,
  `frame`: where in the block it lands; `ParamChange::new(id, value)` is
  the start of the block, `.at(frame)` places it), `PluginChange`
  (`Touched { id }`, `Value { id, value }`, `Released { id }`: what a
  plugin did to its own parameter).
* `PluginNode` — wraps `Box<dyn PluginInstance>` as a `Node`. `prepare`
  activates (a failure makes the node silent), `process` drains the
  wait-free parameter queue (`take_param_sender()` → `superb::audio::realtime::spsc`
  producer for the UI thread) then renders; `latency_frames` forwards the
  plugin's latency so the graph compensates it. After each block the
  node forwards the plugin's own changes to a second queue
  (`take_change_receiver()`), which belongs to the instance and so keeps
  delivering after a hand-over. `bypass_handle()` is a live bypass. `carried_as(key)` names the instance, and a node made with
  `adopting(key, name, ports, latency)` in the next graph takes it over
  when the graphs are swapped, so a plugin outlives a rebuild
  (`Node::carry`); `latency_handle()` tells the control side the latency
  to lay that graph out with.
* `clap::ClapBundle` — `load(path)` (`.clap` shared library, or a macOS
  bundle directory), `from_entry(&'static clap_plugin_entry, path)` for
  in-process plugins, `descriptors()`, `instantiate(id)`.
* `clap::ClapPlugin` — the `PluginInstance`; also `take_requests()` (the
  plugin's `request_restart` / `request_process` / `request_callback`
  flags), `on_main_thread()`, `last_process_status()`, `process_errors()`,
  `refresh_params()`.
* `scan::{default_search_paths, scan_directory, scan_default, ScanReport}`
  — platform paths plus `CLAP_PATH`/`VST3_PATH`; broken bundles are
  reported in `failures`, not fatal.
* `vst3::Vst3Module` (feature `vst3`) — `load(path)` (a `.vst3` bundle:
  `Contents/MacOS`, `Contents/<arch>-win` or `Contents/<arch>-linux`, or an
  old single-file `.vst3`), `descriptors()` (audio classes only, `id` = the
  class id as 32 hex digits, `features` from the sub-categories: `Fx` →
  `audio-effect`), `instantiate(id)`.
* `vst3::Vst3Plugin` — the `PluginInstance`; also `take_restart_flags()`
  (`restartComponent` bits, recorded only), `edits_dropped()`,
  `process_errors()`. `vst3::Vst3Control` is its `PluginControl`.
* `vst3::{load_class, descriptors, load}` — the short ways in;
  `AVAILABLE` is `cfg!(feature = "vst3")`, `unsupported()` the stub's error.

## Usage

```rust
use superb::audio::SampleRate;
use superb::audio::graph::nodes::SineNode;
use superb::audio::graph::AudioGraph;
use superb::daw::primitives::plugins::scan::{scan_default, ScanReport};
use superb::daw::primitives::plugins::{PluginFormat, PluginNode};

let report: ScanReport = scan_default(PluginFormat::Clap).unwrap();
if let Some(desc) = report.plugins.iter().find(|d| d.is_audio_effect()) {
    let bundle = superb::daw::primitives::plugins::clap::ClapBundle::load(&desc.path).unwrap();
    let plugin = bundle.instantiate(&desc.id).unwrap();
    let mut node = PluginNode::new(Box::new(plugin));
    let mut params = node.take_param_sender().unwrap(); // keep for the UI thread

    let mut graph = AudioGraph::new();
    let osc = graph.add_node(Box::new(SineNode::new(440.0, 0.5, 2)));
    let fx = graph.add_node(Box::new(node));
    graph.connect(osc, fx).unwrap();
    graph.set_output(fx).unwrap();
    graph.prepare(SampleRate::HZ_48K, 256).unwrap(); // activates the plugin
    let _ = params.push(superb::daw::primitives::plugins::ParamChange::new(0, 0.5));
}
```

`examples/clap_host_scan` (`cargo run --example clap_host_scan --features daw -- [dir] [--id id]`)
prints the scan, instantiates a plugin, lists its parameters and renders a
second of audio through it offline. It runs (and reports an empty scan)
on a machine with no plugins installed.

## How the CLAP host drives a plugin

1. **Load**: `libloading` maps the library, `clap_entry` is looked up,
   `clap_version_is_compatible` checked, `init(path)` called, and the
   `clap.plugin-factory` fetched. `deinit` runs when the last `Arc` to the
   bundle drops — instances hold one, so a bundle can never unload under a
   live plugin.
2. **Instantiate**: a `clap_host` (name/vendor/url/version, the `params`
   host extension, request flags recorded in atomics) is boxed so its
   address is stable; `create_plugin` + `init`; the `params`, `state`,
   `latency` and `audio-ports` extensions are queried once; parameter infos
   and the main port layout are read (stereo in/out is assumed when the
   ports extension is absent).
3. **Activate**: `activate(sample_rate, 1, max_frames)`; latency is read
   *after* activation as the spec requires. `start_processing` is deferred
   to the first `process` call and `stop_processing` to `deactivate`.
4. **Process** (allocation-free): parameter changes queued by `set_param`
   and `set_param_at` become `clap_event_param_value` events at their frames, the block's
   `MidiEventBuffer` becomes `clap_event_note` (note on/off) or
   `clap_event_midi` (everything else) events at their frame; channel
   pointer tables (pre-sized, ≤ 64 channels) and a `clap_event_transport`
   built from `BlockTime` (tempo, beat/second position, playing flag) are
   passed in one `clap_process`. Silent input sets `constant_mask`.
   `CLAP_PROCESS_ERROR` and `CLAP_PROCESS_SLEEP` map to
   `ProcessStatus::Silent`, everything else to `Normal`. The parameter
   values and gestures the plugin sends back are kept for `drain_changes`;
   its MIDI output is not.
5. **State**: `clap.state` `save`/`load` over `Vec<u8>`-backed
   `clap_ostream`/`clap_istream`.

Everything is verified against an **in-process test plugin**
(`src/daw/primitives/plugins/clap/test_plugin.rs`, `cfg(test)`): a stereo gain written directly
against `clap-sys` with a `params` extension (one automatable + one hidden
diagnostic parameter), `state`, `latency` (16 frames) and `audio-ports`. The
tests cover descriptor parsing, params/flush/process, MIDI conversion, host
request flags, state round trips, drop/destroy accounting, and a
`PluginNode` inside an `AudioGraph` with latency compensation. Loading a
real `.clap` from disk is exercised only for the failure paths (missing
file, non-library file, empty bundle directory) because CI has no plugins.

## How the VST3 host drives a plugin

1. **Load**: `libloading` maps the bundle's binary; the module entry is
   called (`bundleEntry` with a real `CFBundleRef` on macOS, `ModuleEntry`
   on Linux, `InitDll` on Windows) and `GetPluginFactory` read. The exit
   call runs when the last `Arc<Vst3Module>` drops; instances hold one.
2. **Instantiate**: the component is created and `initialize`d with the
   host's `IHostApplication` (which also makes `IMessage` /
   `IAttributeList` objects for processor–controller messages). The
   controller is the same object or its own class (`getControllerClassId`),
   then initialised and connected through `IConnectionPoint` both ways; it
   gets the processor's state (`setComponentState`) and an
   `IComponentHandler`. Main audio buses (and the first event bus) are
   activated; parameters are read in plain units.
3. **Activate**: `canProcessSampleSize(32)`, `setupProcessing` (realtime,
   max block), the bus pointer tables and silent / spill buffers are
   allocated, `setActive(true)`, then `getLatencySamples`.
   `setProcessing(true)` is deferred to the first `process` call.
4. **Process** (allocation-free): queued parameter changes go in a
   preallocated `IParameterChanges` (one queue per parameter, points in
   offset order, a change past the block on its last frame); note on/off
   go in an `IEventList` when the plugin has an event input; a
   `ProcessContext` comes from `BlockTime`. The plugin's output
   parameter changes and the controller's `performEdit` / `beginEdit` /
   `endEdit` become `PluginChange`s for `drain_changes`; an edit made in
   the controller is also sent to the processor at the next block.
5. **State**: one blob, `SV3S` + the processor's `getState` bytes + the
   controller's. Loading calls `setState`, then `setComponentState` with the
   same processor bytes, then the controller's `setState`. Bytes without the
   `SV3S` header are taken as processor state alone.
6. **Teardown**: deactivate, unset the handler, disconnect, `terminate`
   the controller and the component, release; then the module.

The tests use **Superb's own VST3 plugin**
(`tests/fixtures/vst3-test-plugin`, a stereo gain with one parameter whose
plain value is twice its normalised one, 32 frames of reported latency, 12
bytes of state, and a separate controller class). The tests build it with
cargo, lay it out as a bundle and cover scan, descriptors, plain
parameters, a change landing on its frame, state round trips (also through
`Vst3Control`), no allocation in `process`, handover across graph swaps,
and the session flow through `default_loader`.

## Real-time notes

`ClapPlugin::process` does not allocate: the event `Vec` (capacity
`EVENT_CAPACITY` = 1024) and the channel pointer `Vec`s are allocated at
instantiation and never grow (excess events are dropped, `set_param`
returns `CapacityExceeded`). `PluginNode::process` pops from an SPSC queue
and forwards. What the *plugin* does inside its `process` is its own
business — CLAP requires it to be RT-safe too.

`Vst3Plugin::process` does not allocate either: parameter queues, event
lists, bus tables and the change list are sized at instantiation or in
`activate`. VST3 calls `normalizedParamToPlain` / `plainParamToNormalized`
main-thread functions; the VST3 host also calls them from `set_param_at`
and `process` (they are pure mappings in SDK-based plugins).

Threading follows CLAP: `load`/`instantiate`/`activate`/`deactivate`/
`param_value`/`save_state`/`load_state`/`refresh_params` on the main
thread; `process`/`reset`/`set_param` on the audio thread once active.
`ClapPlugin: Send` (moved whole into the graph) — it is not `Sync`.

## Limitations / next

* **VST3 needs the `vst3` feature**; without it `vst3::AVAILABLE == false`
  and every call returns `vst3::unsupported()`. With it: effects as inserts
  and instruments as a track's source (`PluginInstrumentNode`), main buses
  only (side chains get silence), 32-bit float only. `restartComponent`
  flags reach `PluginControl::take_requests`. A parameter set while the
  plugin is inactive is flushed to the processor (a zero-sample block)
  before a save. Third-party plugins have been tried on macOS only.
* **Three CLAP host extensions.** `params`: a `rescan` is recorded and, with
  `request_restart`, reaches `PluginControl::take_requests` as
  `PluginRequests` (a session acts on them in `plugins::service`). `gui`: a
  window inside one of the application's, never a floating one.
  `timer-support`: timers run from `PluginControl::service`, so no faster
  than it is called. No thread checks, logging or `posix-fd-support` yet;
  a Linux plugin whose window waits on a file descriptor will not answer
  the mouse. No CLAP plugin from another maker has been tried.
  `process`/`callback` requests are
  recorded and readable through `ClapPlugin::take_requests`; the
  application acts on them.
* **Main ports only**: one input and one output port (index 0), 32-bit
  float; no sidechains, no 64-bit processing, no note ports for MIDI 2.
* **A plugin's MIDI output is not passed on.**
* `default_search_paths` follows the CLAP spec's conventions but does not
  read platform registries; `scan_directory` loads every bundle to read
  descriptors (no cache).
