# Plugin framework: one processor, built in or exported

Status: **design sketch, not built.** First written 2026-12-14 against the working
tree at `9ed2917` plus the uncommitted typed-ID work (`PluginParamId`, `Pitch`,
`AudioKey` and friends). **Rewritten Dec 14, 2026, 9:33 PM CT** for Joe's change
of direction: VST3, Audio Units and ARA 2 instead of CLAP. Nothing here changes
code. Anything marked **(guess)** is my estimate or a belief I did not verify;
check it before building on it. Sizes are for one person who knows the code:
**S** is up to 3 days, **M** about a week, **L** two to three weeks, **XL** more.

> **Re-planned Dec 15, 2026:** [showcase.md](showcase.md) reorders the
> phases below around the website's two programs (an Ableton-style DAW
> and a VST3 synth): a voice-level authoring kit (`superb::dsp`), instruments
> as track sources, then VST3 export, with the crate split moved last.
> Sections 3 to 6 still describe the target shape underneath.

## Decisions

Decided by Joe on Dec 14, 2026.

1. **Audience: both** plugin authors and DAW builders. `superb-core` and
   `superb-plugin` are a public API for outside authors, not only a way to
   export Superb's own effects, so they get the same polish (docs, examples,
   no-alloc test helpers) as the flow verbs.
2. ~~**clack-host is accepted**, pre-1.0 and all, and replaces the hand-written
   CLAP host.~~ **Superseded, Dec 14, 2026, 9:33 PM CT:** Joe does not really
   care about CLAP. The clack-host swap and CLAP export are dropped. The
   hand-written CLAP host (`plugins/clap/mod.rs`) stays as it is, low priority;
   at most the dropped main-thread and restart requests get a cheap fix, since
   that code already exists (5.4). The formats that matter are **VST3, Audio
   Units and ARA 2**.
3. **An instrument is a track's source** (`Track::instrument`), not the first
   insert of the chain (5.3).
4. **Session file format changes are OK**, so `Effect::Builtin(id)` and the
   instrument field can be added. Old files must still load; see 3.3 and 5.3.

5. **VST3 parameters are in plain units** (Dec 14, 2026, 9:45 PM CT). A hosted
   VST3 plugin's parameters are exposed and stored in the plugin's real units,
   converted with `IEditController::normalizedParamToPlain` /
   `plainParamToNormalized`, not as VST3's normalised 0..1 values. This matches
   how built-ins store dB and ms and keeps saved sessions format-neutral (10).

Follows from the direction change (not separately confirmed by Joe): Superb's
own `Processor`/`Control` trait is the centre, and **each plugin format is an
adapter to it**, on the host side (a hosted plugin becomes a `Processor`) and on
the export side (a `Plugin` becomes a VST3 or AU). Priority order: VST3 hosting
and export, then AU, then ARA 2 on top of VST3 and AU.

## 1. Why, and what the code looks like today

The goal is the JUCE model: write an audio processor once, then either put it
in a Superb-hosted DAW as a built-in insert or export it as a plugin, VST3
first, then Audio Units, with ARA 2 for plugins that read whole clips.

Reading the tree, Superb already has **three** callback traits and none of them
is the one you want:

| trait | where | what it is |
|---|---|---|
| `Node` | `src/primitives/graph/node.rs` | What the graph schedules. `process(ctx, &PlanarBuffer, &mut PlanarBuffer)`. One input bus, one output bus. MIDI arrives only as `ctx.midi`. **No parameters, no MIDI out, no state.** |
| `BlockProcessor` | same file | A generator that owns its output buffer. Not related to plugins. |
| `PluginInstance` + `PluginControl` | `src/primitives/plugins/model.rs` (lines ~254-330) | A hosted plugin: descriptor, ports, params (`u32` ids), `set_param_at`, `drain_changes`, activate/deactivate, `process`, latency, state bytes, and a main-thread handle for when the instance has been handed to the audio thread. |

So the processor trait is mostly `PluginInstance` with the format specifics
removed and the built-in effects made to fit it. `PluginNode`
(`src/primitives/plugins/node.rs`) is already the adapter from `PluginInstance`
to `Node` and already owns the hard parts: the parameter SPSC queue, the change
queue back to the control thread, the bypass flag, the latency atomic and the
`carry` handover that moves a live instance from one mixer to the next.

### What the review found, confirmed in the code

- **Instruments are refused.** `src/session/plugins.rs:137` (in `load`) returns
  `Unsupported` unless the plugin's main input and output channel counts both
  equal the track's. A monitoring MIDI track gets `MonoSynthNode`
  (`session/steps.rs:474`) and clips get `ScheduledSynthNode` (`steps.rs:448`).
- **VST3 is a stub.** `src/primitives/plugins/vst3.rs` returns `unsupported()`
  and `AVAILABLE = false`. `PluginFormat::Vst3` exists (`model.rs:17`), the
  scanner already knows VST3 search paths and `.vst3` bundles (`scan.rs:47`,
  `75`, `118`), but `scan.rs`'s `load_descriptors` only loads CLAP, and
  `default_loader` (`session/plugins.rs:35`) refuses `PluginFormat::Vst3`.
- **CLAP host gaps (low priority now).** `host_get_extension`
  (`plugins/clap/mod.rs:442`) returns null, and `HostRequests` /
  `ClapPlugin::take_requests` / `on_main_thread` have no caller outside
  `clap/mod.rs`, so a plugin's `request_callback` / `request_restart` is ignored.
- No AU, no ARA. `DESIGN.md` and `CONTRIBUTING.md` rule out GPL dependencies (so
  not `vst3-sys`).

## 2. Goals and non-goals

Goals

1. One trait (`Processor`) that a built-in effect, a user's own DSP and a hosted
   third-party plugin all implement. The graph sees one kind of insert.
2. A **core crate** with no I/O, no session, no devices, no files, that compiles
   into a plugin `cdylib` without dragging cpal/midir/symphonia/serde_json along.
3. Export any `Plugin` as **VST3** with one macro, then as an **Audio Unit**;
   host VST3 and AU plugins through the same `Processor` trait.
4. ARA 2 on top: host ARA plugins (Melodyne) and export ARA plugins, through
   VST3 and AU.
5. Parameters declared once, with stable ids, ranges, units and text conversion,
   usable by the host UI, automation, the saved session and the exported plugin.
6. Sample-accurate parameter and note events; latency, tail and state reported
   properly.
7. Keep the real-time contract: `activate` may allocate, `process` never does,
   and the existing no-alloc tests (`tests/plugin_handover_no_alloc.rs`,
   `realtime::alloc`) apply to every processor.
8. Existing sessions and the public `superb::primitives::*` paths keep working
   (facade re-exports; see 4.3).

Non-goals (first version)

- **Plugin GUIs.** Exported plugins get the host's generic parameter UI. Hosting
  third-party editors is the separate "a plugin's window" item in `DESIGN.md`.
- f64 processing, in-place processing, surround/ambisonic layouts, MPE and
  per-note expressions (the MIDI type is MIDI 1.0 only).
- **CLAP export**, and any rework of the CLAP host beyond the cheap request fix.
- LV2, and AAX (Pro Tools): AAX needs Avid's SDK under its own terms
  **(guess: not reviewed)**. See open questions.
- A no_std core. (guess: not worth it; `Vec` and `Arc` are fine in `activate`.)
- Making the *engine* (graph, mixer, transport, session) available to plugins.

## 3. The processor trait (draft)

All of this is a sketch to argue about. Names are placeholders.

### 3.1 Three things that must not be left out

1. **Borrowed audio views, not `PlanarBuffer`.** `PlanarBuffer`
   (`buffers/planar.rs`) owns a `Vec<f32>`. A VST3 or AU host hands the plugin
   its own memory, so a trait that takes `&PlanarBuffer` forces the exported
   plugin to copy every block in and out. The trait takes slice views
   (`planes()` / `planes_mut()` already exist on `PlanarBuffer`, so the host
   side costs nothing).
2. **Audio-thread half and control half are separate objects.** Superb already
   hands the instance to the audio thread and keeps a `PluginControl` for the
   main thread. VST3 splits a plugin into a processor component and an edit
   controller, and AU has a render thread beside its main-thread properties, so
   the same split fits every format. So: `Processor` is the audio half;
   `Control` is the main-thread half and is `PluginControl` grown up.
3. **Parameter values live in a framework-owned table**, not inside the
   processor. That is what lets the main thread read a value while the audio
   thread runs, lets the wrapper do plain↔normalised mapping for VST3 (VST3
   automation is normalised 0..1), and replaces the five hand-written `*Params`
   atomics structs of the built-in effects.

### 3.2 Types

```rust
// superb-core::processor  (everything below is draft)

/// Static facts about a plugin. Replaces the format-independent half of
/// PluginDescriptor; the host's PluginDescriptor becomes
/// { format, path, info: PluginInfo }.
pub struct PluginInfo {
    pub id: &'static str,        // reverse-DNS, stable forever: the saved-session key
    pub name: &'static str,
    pub vendor: &'static str,
    pub version: &'static str,
    pub url: &'static str,
    pub kind: Kind,              // Effect | Instrument | NoteEffect | Analyzer
    pub features: &'static [&'static str], // mapped to VST3 subcategories / AU types
    /// VST3 class id: 16 bytes, derived once from `id` and never changed,
    /// because hosts and sessions key on it. AU gets type/subtype/manufacturer
    /// codes the same way (4 ASCII chars each).
    pub vst3_cid: [u8; 16],
}

/// Bus layout. AudioPortLayout { inputs, outputs } survives as
/// PortLayout::main_channels() for the Session code that only needs that.
pub struct PortLayout {
    pub audio_in:  Vec<AudioPort>,   // [0] is the main bus
    pub audio_out: Vec<AudioPort>,
    pub note_in:   bool,             // takes MIDI / notes
    pub note_out:  bool,             // produces MIDI / notes
}
pub struct AudioPort { pub name: &'static str, pub channels: u32, pub role: PortRole /* Main | Sidechain */ }

/// One parameter. id reuses PluginParamId (plugins/model.rs, a u32 newtype);
/// it is also the VST3 ParamID and the AU parameter id, so no mapping table.
/// Built-in effects keep their saved ids: EffectParam::id() (1..=13, "Fixed:
/// session files hold it") becomes the PluginParamId.
pub struct ParamSpec {
    pub id: PluginParamId,
    pub name: &'static str,
    pub module: &'static str,        // "Filter/Envelope", empty for none
    pub unit: Unit,                  // None | Db | Hz | Ms | Percent | Semitones | ...
    pub min: f64, pub max: f64, pub default: f64,
    pub curve: Curve,                // Linear | Log | Power(f32); needed for VST3's 0..1 values
    pub kind: ParamKind,             // Continuous | Stepped(u32) | Enum(&'static [&'static str]) | Toggle
    pub flags: ParamFlags,           // AUTOMATABLE | HIDDEN | READONLY | BYPASS
}
// ParamInfo (the owned-String form hosts already use) = ParamSpec::to_info().
// ParamSpec also gives value_to_text / text_to_value: this closes the
// "A parameter's value as text" gap in DESIGN.md for built-ins.

/// Plain values, lock-free: one AtomicU64 (f64 bits) per spec, indexed in
/// declaration order. Shared by Arc between the audio and control sides.
pub struct ParamTable { /* specs, values, id -> index */ }
impl ParamTable {
    pub fn get(&self, id: PluginParamId) -> Option<f64>;
    pub fn set(&self, id: PluginParamId, plain: f64) -> bool;   // clamps; false for unknown ids
    pub fn handle(&self, id: PluginParamId) -> Option<ParamHandle>; // index cached once, O(1) on the audio thread
}

/// What a block carries. Replaces (ProcessContext, &PlanarBuffer, &mut PlanarBuffer).
pub struct Process<'a> {
    pub sample_rate: SampleRate,
    pub frames: usize,
    pub time: &'a BlockTime,          // existing struct (graph/context.rs), moved as is
    pub audio: AudioIo<'a>,
    pub events: Events<'a>,
    pub params: &'a ParamTable,
}
pub struct AudioIo<'a> {
    pub inputs:  &'a [InBus<'a>],            // empty for instruments
    pub outputs: &'a mut [OutBus<'a>],       // lifetimes to be worked out
}
pub struct InBus<'a>  { pub planes: &'a [&'a [f32]], pub silent: bool }   // silent = today's ctx.input_is_silent
pub struct OutBus<'a> { pub planes: &'a mut [&'a mut [f32]] }

pub struct Events<'a> {
    pub midi:   &'a MidiEventBuffer,   // existing, frame-sorted (primitives/midi/event.rs)
    pub params: &'a [ParamChange],     // existing, frame-sorted (plugins/model.rs)
    pub out:    &'a mut EventSink,     // MIDI out + PluginChange {Value, Touched, Released}
}
impl<'a> Events<'a> {
    /// Merged, frame-ordered view of midi and params.
    pub fn iter(&self) -> impl Iterator<Item = (u32, Event<'a>)>;
    /// Splits the block at every event frame, for sample-accurate DSP.
    pub fn segments(&self, frames: usize) -> Segments<'a>;
}
pub enum Event<'a> { Midi(&'a MidiMessage), Param(&'a ParamChange) }

pub enum Status { Normal, Silent, Tail(u32) }   // ProcessStatus {Normal, Silent} + Tail
pub enum Tail   { None, Frames(u32), Infinite }

pub struct ActivateConfig { pub sample_rate: SampleRate, pub max_frames: usize, pub ports: PortLayout }

/// The audio half. Object-safe and Send, so a Box<dyn Processor> can sit in a graph.
pub trait Processor: Send {
    /// May allocate. Called before the first process and again after a restart.
    fn activate(&mut self, cfg: &ActivateConfig) -> Result<()>;
    fn deactivate(&mut self) {}
    /// Clears voices, delay lines, envelopes. No allocation.
    fn reset(&mut self) {}
    /// Never allocates, locks or blocks. Reads p.params for current values;
    /// events carry the sample-accurate changes.
    fn process(&mut self, p: &mut Process<'_>) -> Status;
    fn latency_frames(&self) -> u32 { 0 }
    fn tail(&self) -> Tail { Tail::None }
    /// Taken on the control thread *before* the processor is handed over.
    fn control(&self) -> Arc<dyn Control>;
    fn describe(&self) -> &Description;        // info + ports + params, for hosted use
}

/// The control half: today's PluginControl plus the parameter table and the
/// "tell the host something changed" flags.
pub trait Control: Send + Sync {
    fn params(&self) -> &ParamTable;
    /// Whole state as bytes: a small versioned header, the parameter values,
    /// then whatever save_extra wrote. Built-in effects need nothing more.
    fn save_state(&self, out: &mut Vec<u8>) -> Result<()>;
    fn load_state(&self, bytes: &[u8]) -> Result<()>;
    /// Bits the processor raised since the last call: LATENCY, PARAMS_INFO,
    /// PORTS, TAIL, STATE_DIRTY. The host's pump (5.3) reads this.
    fn take_changes(&self) -> ChangeFlags;
}

/// What you implement to write a plugin. Static, so not object-safe; the
/// exporter (superb-plugin) and the built-in registry both take a P: Plugin.
pub trait Plugin: Sized + 'static {
    type Processor: Processor;
    fn describe() -> Description;     // PluginInfo + PortLayout + Vec<ParamSpec>
    fn create(host: &HostContext) -> Self::Processor;
}
/// Handed to create(): lets a processor ask the host for things (restart,
/// rescan, state dirty) from the main thread. In Superb's host this feeds the
/// pump; in an exported plugin it calls the format's host callbacks
/// (VST3 IComponentHandler::restartComponent, AU property listeners).
pub struct HostContext { /* opaque */ }
```

Notes on the choices:

- **Param events are delivered *and* the table is updated** by the wrapper
  before `process`. A processor that does not care about sample accuracy just
  reads `p.params` once per block; one that does uses `events.segments()`.
- **Extra state.** A processor with state beyond its parameters (sampler zones,
  a wavetable) puts it behind its own `Arc` and exposes it through `Control`.
  Nothing on the audio thread is touched by a main-thread save. This is why
  `PluginControl` exists today.
- **ARA is not part of `Processor`.** ARA is a second interface beside the
  block-by-block one (see `ARA2_DESIGN.md`). It gets its own traits, an
  `AraDocument` on the host side and an `AraPlugin` on the export side, that a
  `Plugin` may also implement (phase 9).
- **Why `Processor` is not `Node`.** `Node` stays the graph's scheduling trait
  (channels, `carry`, one in / one out bus today). A `Processor` is *inside* a
  node. Collapsing them would put graph concepts (`carry`, `NodeChannels`) into
  the crate a plugin links.

### 3.3 How the built-in effects implement it

The five dynamics effects (`graph/dynamics.rs`: `Compressor`, `Limiter`, `Gate`,
`DeEsser`, `Leveler`) are already ordinary DSP structs. Today each is a `Node`
holding an `Arc<CompressorParams>` of atomics, and the control thread reaches
them through the `InsertParams` enum in **`src/session/mod.rs:312`**, built by
`InsertParams::node` at line 330, and written by
`commands::set_insert_param(insert, param.id(), value)` (`insert.rs:123`). Port
plan, per effect:

1. Declare the parameters as `ParamSpec`s using the **existing**
   `EffectParam::id()` numbers, so saved sessions (`InsertState::params`,
   keyed by that `u32`) load unchanged.
2. Replace `Arc<CompressorParams>` with reads from `p.params` (cache a
   `ParamHandle` per parameter in `activate`). The DSP body stays as it is.
3. Replace `impl Node for Compressor` with `impl Processor for Compressor`
   (buffers become views; `ctx.input_is_silent` becomes `InBus::silent`).
4. `impl Plugin for CompressorPlugin` gives the `PluginInfo`
   (`dev.superb.compressor` is a placeholder id) and the specs.

After that the Superb-side `InsertParams` enum disappears for these effects:
setting a parameter is `ParamTable::set`, and the same compressor can be exported
with `export_vst3!(CompressorPlugin)`. That is the dogfooding test.

The persisted `Effect` enum (`primitives/session/insert.rs:47`) does not need to
change at first: it becomes a thin lookup into a registry of built-in `Plugin`s.
Adding a user's own *in-process* processor as an insert needs
`Effect::Builtin(String)` plus a registry on the Session. Joe has agreed to the
file-format change (Decisions, 4).

**Format migration.** `InsertSnapshot` (`primitives/session/snapshot.rs:156`)
stores the effect as `effect: Option<Effect>`, and files older than the
built-ins still load through the legacy `format`/`path`/`plugin` fields. So:

- **Old files still load.** Nothing that exists today changes shape, and the
  five built-in variants and their parameter ids stay as they are.
- **`FORMAT_VERSION` goes from 1 to 2** at the first format change. Loading
  refuses newer versions (`snapshot.rs:495`), so an older Superb says "format
  version 2 is newer than supported" instead of failing on an unknown variant.
- **An unknown built-in id** loads, and the insert is passed through with a
  `Warning`, rather than failing the load. **(guess: best behaviour; open
  question 10.)**

Simple nodes that are not effects (`SineNode`, `ClickNode`, `BufferPlayerNode`,
`LiveInputNode`, …) stay `Node`s in `nodes.rs`.

## 4. Crate split

### 4.1 The module map

Real paths, with line counts from `wc -l`. "core" is the crate I have been
calling `superb-core` (the name is a guess; `superb-dsp` is the other candidate).

| today | goes to | note |
|---|---|---|
| `src/primitives/buffers/` (1237) | core | Unchanged. `PlanarBuffer` stays (the host side uses it); add a borrowed-view type. |
| `src/primitives/realtime/` (1185): `spsc`, `atomic`, `budget`, `thread`, `alloc` | core | **Two unsafe modules (`spsc`, `alloc`) move with it.** Keep `CountingAllocator` / `assert_no_alloc` public for plugin authors' tests, maybe behind `test-util`. |
| `src/primitives/midi/` `event`, `message`, `channel`, `pitch`, `timing` (about 1.5k) | core | `pitch.rs` is new and uncommitted (typed IDs). |
| `src/primitives/midi/input.rs` (midir, feature `midi-io`) | **stays in superb** | **Hard part:** `midi/mod.rs` has `#[cfg(feature = "midi-io")]` at lines 52 and 60 and uses `SuperbError::Device`. The module is split across crates; `superb::primitives::midi` re-exports core's and adds `input`. |
| `src/primitives/analysis/` (1180) | core | Needed by the Limiter (true peak). |
| `src/primitives/graph/dynamics.rs` (1387), `delay.rs` | core, as `Processor`s | See 3.3. |
| `src/primitives/graph/context.rs`: `BlockTime`, `ProcessContext` | `BlockTime` to core; `ProcessContext` stays | **Hard part:** `BlockTime::from_transport(&Transport, &Segment)` ties `graph` to `transport`. It becomes a free function in superb. |
| `src/primitives/graph/{node,audio_graph,live,nodes}.rs` (about 4.3k) | superb | `Node` stays here. |
| `src/primitives/plugins/model.rs`: `PluginParamId`, `ParamInfo`, `ParamChange`, `PluginChange`, format-neutral `PluginDescriptor` | core | |
| `plugins/model.rs`: `PluginInstance`, `PluginControl` | superb, **kept through Step 1 and the VST3 work**, then a deprecated shim | Step 1 implements `PluginInstance` for VST3; the trait change comes later (8). |
| `src/primitives/plugins/node.rs` (664): `PluginNode` | superb, later `ProcessorNode` | Wraps `Box<dyn Processor>` once the trait exists. |
| `src/primitives/plugins/clap/mod.rs` (1716) and `test_plugin.rs` (671) | superb, **kept as is** | Low priority. Optional cheap request fix (5.4). |
| `src/primitives/plugins/{scan.rs, vst3.rs}` | superb | `vst3.rs` becomes the VST3 host (Step 1). Bundle discovery stays hand-written. |
| new `src/primitives/plugins/au/` | superb | AU host, macOS only (phase 6). |
| new `src/primitives/plugins/ara/` | superb | ARA document side (phase 8), as `ARA2_DESIGN.md` proposes. |
| `src/primitives/{time,rate,ids}.rs` | core | Move `SampleRate`, `TimePosition`, `BeatPosition`, `TimeSignature`, `RawId` + `NodeId`. |
| `src/primitives/error.rs` (245), `progress.rs` | see 4.2 | |
| `src/primitives/{transport,mixer,session,undo,automation}/` | superb | `mixer` does not block the split. |
| `src/primitives/io/` (5896) | superb | cpal/midir/symphonia live here. |
| `src/{session,record,*.rs}` flows | superb | Changed: `session/plugins.rs`, `session/steps.rs`. |

The dependency graph among the primitives, computed from the `use` lines
(non-test code), is acyclic and layered:

```text
analysis   -> buffers
automation -> realtime
midi       -> realtime
graph      -> buffers midi realtime analysis transport(1 use: from_transport)
mixer      -> buffers realtime graph midi
plugins    -> buffers realtime graph midi
io         -> buffers realtime graph midi transport
session    -> mixer transport undo io(atomic writes only) plugins(PluginFormat, PluginDescriptor)
```

Roughly 8 to 9k lines of the 35k in `primitives` end up in core **(estimate)**.

### 4.2 The surprising couplings

- **`SuperbError` is welded to I/O.** Core-bound code returns it, but it also has
  `Io{path: PathBuf,…}`, `DeviceNotFound`, `Device(String)`,
  `MissingAudio{key: AudioKey}` and `Cancelled`, and `AudioKey` lives in
  `primitives/io/cache.rs`. (a) **cheap, recommended:** move `SuperbError` and
  `AudioKey` into core whole. (b) **pure:** a `CoreError` plus
  `From<CoreError> for SuperbError`, a breaking change.
- **The saved-session format depends on the built-in effect set.** `Effect` is a
  closed serde enum (`primitives/session/insert.rs:47`), and the construction of
  its nodes (`InsertParams::node`) is in the flow layer (`src/session/mod.rs:330`).
- **Three parameter paths.** Built-ins: atomics + `InsertParams`. Hosted
  plugins: `ParamChange` over an SPSC queue + `PluginChange` back. Automation:
  `Arc<AtomicF32>` into the mixer. The `ParamTable` is meant to be the one.
- **`PluginInstance` is already format-neutral enough for VST3.** Its
  `param_value`/`set_param` take plain `f64` values and `u32` ids, its state is
  bytes, and `control()` gives the main-thread handle. A VST3 host can implement
  it directly (Step 1), which is why VST3 hosting does not need the new trait.
- **A restart cannot happen where the instance lives.** A plugin asking for a
  restart (CLAP `request_restart`, VST3 `restartComponent` with
  `kLatencyChanged`/`kReloadComponent`) needs main-thread deactivate/activate,
  but the instance is on the audio thread. `PluginNode::prepare` already
  deactivates and re-activates an adopted instance, so a restart can be a mixer
  rebuild that carries the instance through.

### 4.3 Workspace and Cargo layout

Keep the `superb` package at the repository root and add members beside it:

```text
Cargo.toml                   [package] superb  +  [workspace] members = ["crates/*", "xtask", "examples/plugins/*", "tests/fixtures/*"]
src/                         superb (engine, host incl. VST3/AU/ARA hosting, session, flows)
crates/superb-core/          processor trait, params, events, buffers, midi types, realtime, analysis, dynamics
crates/superb-plugin/        export_vst3! (later export_au!), format wrappers
examples/plugins/gain/       cdylib: smallest possible plugin
examples/plugins/compressor/ cdylib: the built-in compressor, exported
tests/fixtures/vst3-test-plugin/  cdylib: Superb's own VST3 plugin used to test the host (Step 1)
xtask/                       cargo xtask bundle: VST3 bundle layout per OS, later .component
```

The root `Cargo.toml` ends with an empty `[workspace]` table; that becomes the
real table. Before the split (Step 1), the fixture can live at
`tests/fixtures/vst3-test-plugin/` with its own `[workspace]` so it is not built
by the main `cargo test`.

Compatibility: `superb::primitives::{buffers, realtime, midi, analysis}` become
`pub use superb_core::…` re-exports. `scripts/reference.py` reads `src/` and will
need a second root.

Feature flags

| crate | feature | meaning |
|---|---|---|
| superb-core | `serde` (default) | derives on ids, `PluginInfo`, `ParamSpec` |
| superb-core | `test-util` | `CountingAllocator` / `assert_no_alloc` |
| superb-plugin | `vst3` (default) | VST3 export |
| superb-plugin | `au` | AU export, macOS |
| superb-plugin | `ara` | ARA 2 plugin side |
| superb | `devices`, `midi-io`, `hardware`, `files` | unchanged |
| superb | `clap` (default today) | CLAP hosting, unchanged; consider making it opt-in later (open question) |
| superb | `vst3` | VST3 hosting (Step 1); candidate for default once it works |
| superb | `au` | AU hosting, macOS |
| superb | `ara` | ARA 2 host side |

`superb-core` never depends on cpal, midir, symphonia, rubato, or serde_json.
**Unsafe policy:** `CONTRIBUTING.md` allows exactly three modules to opt out of
`deny(unsafe_code)`. The VST3 host, VST3 export, AU and ARA all need FFI, so
the list grows and CONTRIBUTING has to name each new module
(`plugins::vst3`, `plugins::au`, `plugins::ara`, and the export crate).

## 5. Host side: formats as adapters

### 5.1 One adapter per format

Each hosted format implements the same contract, first `PluginInstance` (Step 1,
as CLAP does today), later `Processor` + `Control`:

- **VST3:** `HostedVst3`. Parameter changes become `IParameterChanges` /
  `IParamValueQueue` points at a sample offset; notes become `Event::kNoteOnEvent`
  / `kNoteOffEvent`; output parameter edits and gestures arrive through the
  host's `IComponentHandler` and map to `PluginChange::{Value, Touched, Released}`;
  `restartComponent` flags map to `Control::take_changes`; state is
  `IComponent::getState`/`setState` through an `IBStream`.
- **AU:** `HostedAu`. Rendering is pull-based (`AudioUnitRender` with an input
  callback), so the adapter supplies the input block in the callback. Parameter
  automation is `AudioUnitScheduleParameters`; MIDI goes through
  `MusicDeviceMIDIEvent` for instruments.
- **CLAP:** unchanged, wrapped later like the others.

`PluginNode` needs only a type change when `PluginInstance` becomes `Processor`;
the SPSC queues, bypass, latency atomic and `carry` are already right.

### 5.2 VST3 bindings: the `vst3` crate or hand-written interfaces

Two allowed routes (never `vst3-sys`, GPL):

- **The `vst3` crate** (coupler-rs/vst3-rs), 0.3.0, MIT OR Apache-2.0. Raw
  bindings generated from the SDK headers, with `ComPtr`/`ComWrapper` helpers
  for holding and implementing COM objects; its README says the bindings are
  unsafe and "no attempt is made to abstract over the VST 3 API itself". Since
  0.3.0 the generated bindings ship in the crate, "identical on Windows, macOS,
  and Linux", and users no longer supply the SDK. It serves both directions:
  crates.io lists 20 dependents, among them hosts (`vst3-host`, MIT) and plugin
  wrappers (`nice-plug`, `beamer-vst3`, …). Maintenance: last release
  2025-12-07; releases 0.1.0 (2023-08), 0.2.0 (2025-11), 0.3.0 (2025-12).
  Owner micahrj, the author of `clap-sys`.
- **Hand-written interfaces** declared from the MIT VST 3 SDK 3.8 specification,
  as `ARA2_DESIGN.md` already chose for ARA and `DESIGN.md` notes for VST3
  ("declared by hand from the specification"). More code, no dependency, and
  full control of the ABI.

**Recommendation:** use the `vst3` crate. It is permissively licensed, covers
host and plugin, and removes the risk of getting COM layouts, `tresult` values
and platform differences wrong by hand. It is pre-1.0 and moves rarely; pin
the exact version. The originality rule still applies: use the crate, do not
copy other projects' host code. If Joe prefers no dependency, the hand-written
route is the fallback and adds roughly a week **(guess)**.

### 5.3 The pump and instruments

- **Pump:** a flow verb (placeholder `plugin::service(&mut Session)`) that the
  application calls on its main-thread tick. It drains what each live plugin
  asked for: restart (mixer rebuild with the instance carried, 4.2), parameter
  rescan, latency change, state dirty. It is format-neutral, so VST3's
  `restartComponent` and AU's property-change notifications land in the same
  place. Anything the application should see becomes a `Warning` or event.
- **Instruments:** the refusal at `session/plugins.rs:137` stays for inserts;
  add the plugin as a *track source* (decided): `Track::instrument:
  Option<PluginRef>` in `primitives/session/track.rs`, saved with the track as a
  new optional `TrackSnapshot` field (`#[serde(default)]`), so old files still
  load; the first write bumps `FORMAT_VERSION` to 2 (3.3). Meaningful on a
  `TrackKind::Midi` track. `build_mixer` in `session/steps.rs` feeds it the
  track's MIDI the way it feeds `MonoSynthNode` (`steps.rs:474`) and
  `ScheduledSynthNode` (`steps.rs:448`), through the graph's `MidiEdge`.

### 5.4 CLAP: keep, maybe fix cheaply

Keep `plugins/clap/mod.rs` as is. The cheap fix: `LoadedPlugin` already keeps the
main-thread `PluginControl`; give `PluginControl` two defaulted methods,
`take_requests()` and `on_main_thread()`, implement them for `ClapControl` by
forwarding to the existing `ClapPlugin` methods, and call them from the pump.
This is optional and low priority (phase 2). Answering host extensions
(`host_get_extension`) is not planned.

### 5.5 Audio Units (macOS)

**What Apple provides.** Apple says "AUv2 is in maintenance mode, and it's
recommended that you adopt the AUv3 API for new development", and provides
bridging both ways: an AUv3-API host "still retain[s] your ability to host AUv2
audio units", and an AUv2-API host can load AUv3 extensions with
`AudioComponentInstantiate` when the component has `requiresAsyncInstantiation`.
AUv2 units load in-process; AUv3 units "are loaded out-of-process by default",
and on macOS can be asked to load in-process.

**Bindings.** `objc2-audio-toolbox` 0.3.2 (Zlib OR Apache-2.0 OR MIT) exposes
both APIs: the AUv2 C functions (`AudioComponentFindNext`,
`AudioComponentInstanceNew`, `AudioComponentInstantiate`, `AudioUnitRender`,
`AudioUnitSetProperty`, …) and the AUv3 Objective-C classes (`AUAudioUnit`,
`AUAudioUnitBus`, `AUParameterTree`, `AUAudioUnitFactory`). `coreaudio-sys`
0.2.18 (MIT) is the bindgen alternative. `audiotoolbox` 0.6.0 (MIT OR
Apache-2.0) wraps AudioToolbox through a Swift bridge, which adds a Swift
toolchain to the build; not recommended.

**Hosting recommendation: the AUv2 C API, plus `AudioComponentInstantiate` for
AUv3 components that require it.** Reasons: it is plain C, so the FFI is the
same shape as the CLAP host; rendering is the synchronous `AudioUnitRender`,
which fits a block-driven engine; and through Apple's bridge it still reaches
AUv3 units. The AUv3 Objective-C API (`AUAudioUnit.renderBlock`) is the
alternative if out-of-process AUv3 or its parameter tree turns out to matter.

**Export recommendation: AUv2 first.** An AUv2 plugin is a `.component` bundle
whose factory returns an `AudioComponentPlugInInterface` (a C struct of function
pointers), which Rust can implement directly. An AUv3 plugin is an app
extension: an Objective-C `AUAudioUnit` subclass and `AUAudioUnitFactory`,
packaged in an `.appex` inside a containing app, code-signed. AUv3 matters for
Logic on iPad and sandboxed hosts **(guess)**; desktop hosts still load AUv2
**(guess: confirm against current Logic)**. Existing Rust AU export crates are
framework-specific: `manguebyte-au` 0.2.0 (MIT OR Apache-2.0, "Builds Audio
Units (version 2)"), `beamer-au` 0.2.4 (MIT), `truce-au` 7.0.2 (AUv3, under the
"Truce License", which is not plain MIT/Apache), `plugframe-glue` (C/C++ glue),
`mkapk-au` (GPL-3.0, excluded). None is a general-purpose library to depend on,
so Superb writes its own AUv2 wrapper; they are useful only as references for
behaviour, not for code (originality rule).

### 5.6 ARA 2

**Licence confirmed:** Celemony publishes the ARA SDK under Apache 2.0. The
`ARA_SDK` README says it "is copyright (c) 2012-2025, Celemony Software GmbH,
and published under the Apache License, Version 2.0"; `ARA_API/LICENSE.txt` and
`ARA_Library/LICENSE.txt` are the Apache 2.0 text; `ARA_API`'s README adds that
implementing the API "does *not* make that software a 'derived work'". One
caveat from `ARA_SDK/NOTICE.txt`: the SDK's optional installers pull in other
code, including "a subset of the VST3 SDK … available under the Propritary
Steinberg VST3 License or alternatively under the General Public License (GPL)
Version 3" and Apple sample code under a custom licence. That notice predates
VST3's MIT relicence **(guess)**, but it does not matter if Superb declares the
ARA C interface itself and vendors none of the SDK. `ARA2_DESIGN.md` already
plans that, and plans ARA through CLAP first; with CLAP low priority, **ARA goes
through VST3 first, then AU**, using `ARAVST3.h` / `ARAAudioUnit.h`.

A Rust option exists: `ara2-bridge` 0.3.0 and its `-sys`, `-host`, `-plugin`,
`-companion` crates (MIT OR Apache-2.0 on crates.io; the repository LICENSE file
is Apache 2.0), described as "Rust infrastructure for authoring ARA 2.3 hosts
and plug-ins", covering host and plug-in runtimes and "CLAP, VST3, and Audio
Unit v2 companions". It is young (published July 2026, a few hundred to a few
thousand downloads). Worth a spike, but the default remains Superb's own
declarations, per `ARA2_DESIGN.md`.

Scope: hosting first (Melodyne and similar), because that is what a DAW built on
Superb needs; exporting ARA plugins after, since it needs the document model
inside the exported plugin. The `Processor` trait is unchanged; ARA adds
`AraDocument` (host) and `AraPlugin` (export).

## 6. Export: superb-plugin

```rust
// A plugin author's whole crate (Cargo.toml: crate-type = ["cdylib"]):
use superb_core::prelude::*;

struct Gain { gain: ParamHandle }
impl Processor for Gain { /* process(): p.audio.outputs[0] = inputs[0] * 10^(gain/20) */ }

struct GainPlugin;
impl Plugin for GainPlugin {
    type Processor = Gain;
    fn describe() -> Description { /* PluginInfo, stereo in/out, one ParamSpec */ }
    fn create(_: &HostContext) -> Gain { /* ... */ }
}

superb_plugin::export_vst3!(GainPlugin);
```

`export_vst3!` emits the VST3 module entry points (`GetPluginFactory`, and
`bundleEntry`/`bundleExit` on macOS or `ModuleEntry`/`ModuleExit` on Linux) for a
generic wrapper that implements, through the `vst3` crate's `ComWrapper`:

| VST3 side | built from |
|---|---|
| `IPluginFactory` / `PClassInfo` (class id, category, subcategory) | `P::describe().info`, including `vst3_cid` |
| `IComponent` + `IAudioProcessor` (buses, `setupProcessing`, `setActive`, `process`, latency, tail) | `PortLayout`, `Processor` |
| `IEditController` (parameters, normalised↔plain, text) | `ParamTable`, `ParamSpec` curves |
| `IConnectionPoint` messages between component and controller | parameter-table updates |
| `IComponent::getState` / `setState`, `IEditController::setComponentState` | `Control::save_state` / `load_state` |
| events: `IEventList` notes, `IParameterChanges` | `Events` |

Per block the wrapper turns the host's `ProcessData` into `Process` with plane
slices pointing at the host's buffers (no copy, 3.1), converts normalised
parameter points to plain values, calls `process`, and writes output parameter
changes and events back. Queues are allocated in `setupProcessing`.

**AU export** (later) is `export_au!(GainPlugin)` producing the AUv2 factory
(5.5). **clap-wrapper note:** free-audio/clap-wrapper wraps a CLAP plugin as
VST3, AUv2 and standalone, and is MIT (its `LICENSE` is the MIT text). The Rust
crate `clap-wrapper` 0.18.0 (blepfx/clap-wrapper-rs, MIT OR Apache-2.0) builds it
for Rust plugins. It is not used here: it needs a CLAP plugin first, and CLAP is
no longer a target.

## 7. Licensing

Verified on Dec 14, 2026:

| what | licence | source |
|---|---|---|
| VST 3 SDK, from 3.8 | MIT; GPL and proprietary licensing "no longer available"; trademark use optional but regulated | https://steinbergmedia.github.io/vst3_dev_portal/pages/VST+3+Licensing/VST3+License.html ; SDK `LICENSE.txt`: https://raw.githubusercontent.com/steinbergmedia/vst3sdk/master/LICENSE.txt |
| `vst3` crate 0.3.0 | MIT OR Apache-2.0 | https://crates.io/crates/vst3 ; https://github.com/coupler-rs/vst3-rs |
| ARA SDK / ARA API | Apache 2.0 | https://github.com/Celemony/ARA_SDK (README, NOTICE.txt) ; https://github.com/Celemony/ARA_API (LICENSE.txt) |
| `ara2-bridge` 0.3.0 | MIT OR Apache-2.0 (crates.io); repo LICENSE Apache 2.0 | https://crates.io/crates/ara2-bridge ; https://github.com/entrepeneur4lyf/ara2-bridge |
| `objc2-audio-toolbox` 0.3.2 | Zlib OR Apache-2.0 OR MIT | https://crates.io/crates/objc2-audio-toolbox |
| `coreaudio-sys` 0.2.18 | MIT | https://crates.io/crates/coreaudio-sys |
| clap-wrapper (C++) | MIT | https://raw.githubusercontent.com/free-audio/clap-wrapper/main/LICENSE |
| `clap-wrapper` crate 0.18.0 | MIT OR Apache-2.0 | https://crates.io/crates/clap-wrapper |

- **Never `vst3-sys` (GPL-3.0)**, and not `mkapk-au` (GPL-3.0).
- `CONTRIBUTING.md` forbids copying or closely paraphrasing other projects'
  code. Using a crate as a dependency is fine; copying its examples is not.
- VST3 **export** needs its own line in `DESIGN.md` and `CONTRIBUTING.md`: the
  earlier review covered hosting. Trademark rules apply if the VST name or logo
  is shown. AU needs a review of Apple's terms for implementing the Audio Unit
  interface **(guess: Apple publishes the interfaces in its SDK headers; not
  checked)**. ARA is recorded as Apache-2.0 in `ARA2_DESIGN.md`.
- A plugin built on `superb-core` + `superb-plugin` stays permissive all the way
  down, so authors can ship it closed source. **No copyleft in default features
  of core or plugin.** symphonia (MPL-2.0) stays in `superb`'s `files` feature.

## 8. Phased plan

Each phase leaves the tree green. Sizes are guesses.

| # | phase | what | size |
|---|---|---|---|
| 1 | **VST3 hosting, effects** | **Step 1, section 10.** `vst3` crate behind a `vst3` feature; load, scan, instantiate, buses, parameters, process, latency, state; `default_loader` routes VST3; own test plugin fixture. | L |
| 2 | Pump, VST3 instruments, optional CLAP fix | Format-neutral `plugin::service` verb; `Track::instrument` and `steps.rs` wiring for VST3 (and CLAP); `FORMAT_VERSION` 1 → 2 with a test that version 1 files load. Optional: forward CLAP requests through `PluginControl` (5.4). | M |
| 3 | Extract `superb-core` + `Processor`/`Control` trait | Workspace, core move with re-exports, trait and `ParamTable`, `HostedVst3` and the CLAP instance adapted, `PluginNode` → `ProcessorNode`, `PluginInstance` deprecated. | L + L |
| 4 | Port the built-in effects | Compressor first, then the rest; saved ids preserved; `InsertParams` removed for them; registry and `Effect::Builtin(id)`. | M-L |
| 5 | **VST3 export** | `superb-plugin` with `export_vst3!`, `examples/plugins/gain`, `xtask bundle`, load the exported plugin back into Superb's own VST3 host in a test; then export the Compressor. Public docs for plugin authors (Decisions, 1). | L |
| 6 | AU hosting (macOS) | AUv2 C API + async instantiation for AUv3, through `objc2-audio-toolbox`; `PluginFormat::AudioUnit`; scan `.component`; instruments. | L |
| 7 | AU export (AUv2) | `export_au!`, `.component` bundle, `auval` check. | L |
| 8 | ARA 2 hosting | Through VST3, then AU; follow `ARA2_DESIGN.md`'s build order, with its CLAP-first spike replaced by VST3. | XL |
| 9 | ARA 2 export | `AraPlugin` beside `Plugin`, VST3 companion, then AU. | XL |
| 10 | Later | GUI story, multi-bus/sidechain, MPE, AUv3 export. | XL |

Total to "a processor runs built in and as VST3": phases 1-5, roughly 9 to 13
weeks **(guess)**. Through AU export: add about 4 to 6 weeks **(guess)**.

**Core and trait before or after VST3 hosting? After.** Reasons:

1. Step 1 can implement the existing `PluginInstance`, which is already
   format-neutral (4.2). VST3 hosting gains nothing from the split.
2. The trait's shape should be checked against a second real format before it
   is frozen. CLAP shaped `PluginInstance`; VST3 adds normalised parameters,
   the component/controller split and `restartComponent`. Designing the trait
   after Step 1 avoids reshaping it during the split.
3. The split is the widest, most merge-conflict-prone change; doing it once,
   after the uncommitted typed-ID work and Step 1 have landed, is cheaper.
4. Export (phase 5) does need the trait and core, so both come before it.

## 9. Open questions for Joe

Resolved: audience, instruments, session format (Dec 14); clack-host
(superseded 9:33 PM CT).

1. **Crate names and count.** `superb-core` / `superb-plugin` / `superb`, or
   `superb-dsp`? Lockstep publishing acceptable?
2. **Keep `superb` at the repo root** (my recommendation) or move to `crates/superb`?
3. **`SuperbError`:** move into core whole (4.2 a) or split a `CoreError` (b)?
4. **VST3 bindings:** the `vst3` crate (my recommendation, 5.2) or hand-written
   interfaces from the MIT SDK spec?
5. **Parameters:** framework-owned plain↔normalised curves and text conversion?
   Rename `PluginParamId` to `ParamId`?
6. **Scope of the first trait:** sidechain/multi-bus and MIDI out in v1, or
   defer both? MIDI 1.0 only?
7. **GUI:** generic host UI only for exported plugins at launch, or an editor path?
8. **Platforms for VST3 export:** macOS, Windows and Linux from the start, or
   macOS first? Signing and notarisation are out of scope in this draft.
9. **Stability:** may the trait break between 0.x releases?
10. **Unknown built-in ids:** pass through with a `Warning` (my suggestion), or
    refuse the load?
11. **AU hosting API:** AUv2 C API plus async instantiation (my recommendation,
    5.5), or the AUv3 Objective-C API?
12. **AU export:** AUv2 `.component` first (my recommendation), and is AUv3
    export needed at all (iPad, sandboxed hosts)?
13. **ARA scope:** hosting only at first (my recommendation), or export too?
    Which ARA plugins must work (Melodyne only, or also others)? Use
    `ara2-bridge` or write our own declarations?
14. **AAX / Pro Tools, LV2:** out of scope? (My assumption: yes.)
15. **CLAP:** keep the `clap` feature on by default, and is the cheap request
    fix (5.4) wanted?
16. **Step 1 scope:** effects only, with instruments in phase 2 (my
    recommendation), or include instruments?

## 10. Step 1: VST3 hosting for effects

### Goal

A VST3 **effect** installed on the machine can be found by `plugin::scan`, added
as an insert with the existing `plugin` flow, process audio in the mixer with
sample-accurate parameter changes, have its parameters read and set, have its
state saved and restored with the session, and survive mixer rebuilds through
the existing handover. It goes through the same `PluginInstance` /
`PluginLoader` path CLAP effects use today, behind a new `vst3` feature. Not in
Step 1: instruments, editors, sidechains, multiple buses, ARA, the pump, the
new `Processor` trait, the crate split.

### Files and modules

| path | change |
|---|---|
| `Cargo.toml` | `vst3 = ["dep:vst3"]` feature (off by default at first); `vst3 = { version = "=0.3.0", optional = true }`. |
| `src/primitives/plugins/vst3.rs` | Becomes `src/primitives/plugins/vst3/mod.rs`; the stub's `AVAILABLE`, `unsupported` and `load` keep their names and signatures so existing doctests keep compiling (they assert the stub only when the feature is off). |
| `src/primitives/plugins/vst3/bundle.rs` | New. Find the binary inside a `.vst3` bundle, `dlopen` it (reuse `libloading`, already a `clap` dependency; make it available to `vst3` too), call the module entry, get `IPluginFactory`, list classes. |
| `src/primitives/plugins/vst3/module.rs` | New. `Vst3Module`: loaded library + factory, kept alive while instances exist (like `ClapBundle`). |
| `src/primitives/plugins/vst3/instance.rs` | New. `Vst3Plugin`: `IComponent` + `IAudioProcessor` + `IEditController`, implements `PluginInstance`. |
| `src/primitives/plugins/vst3/host.rs` | New. Host-side COM objects via `ComWrapper`: `IHostApplication`, `IComponentHandler` (parameter edits, gestures, `restartComponent` flags recorded for later), `IBStream` over `Vec<u8>`, `IParameterChanges`/`IParamValueQueue`, `IEventList`. |
| `src/primitives/plugins/vst3/test_plugin/` or fixture | See test plan. |
| `src/primitives/plugins/mod.rs` | `#[cfg(feature = "vst3")] #[allow(unsafe_code)] pub mod vst3;` instead of the always-on stub; keep the stub compiled when the feature is off. |
| `src/primitives/plugins/scan.rs` | `load_descriptors` dispatches on format: VST3 bundles go to `vst3::descriptors` when the feature is on; the VST3 scan test that expects an error (`scan.rs:211`) is updated for the feature. |
| `src/session/plugins.rs` | `default_loader`: `PluginFormat::Vst3 => vst3::load_class(&plugin.path, &plugin.id)` when the feature is on. The insert check at line 137 stays (effects only). |
| `src/plugin.rs`, `examples/flows/plugin_insert.rs` | Docs mention VST3; the example gains a `required-features` variant or stays CLAP. |
| `CONTRIBUTING.md` | Add `plugins::vst3` to the modules allowed to use `unsafe`. |
| `CHANGELOG.md`, `DESIGN.md`, `docs/primitives/plugins.md` | Record the feature and the VST3 hosting licence line. |

### Key types and signatures (draft)

```rust
// src/primitives/plugins/vst3/mod.rs
pub const AVAILABLE: bool = cfg!(feature = "vst3");
pub fn unsupported() -> SuperbError;
/// Loads the first audio-effect class of a bundle (kept for the stub's API).
pub fn load(path: impl AsRef<Path>) -> Result<Box<dyn PluginInstance>>;
/// Loads the class whose VST3 class id, as 32 hex digits, is `id`.
pub fn load_class(path: impl AsRef<Path>, id: &str) -> Result<Box<dyn PluginInstance>>;
/// Classes in a bundle, as descriptors (format Vst3, id = class id hex).
pub fn descriptors(path: impl AsRef<Path>) -> Result<Vec<PluginDescriptor>>;

// bundle.rs
/// Binary inside a bundle: macOS `Contents/MacOS/<name>`, Windows
/// `Contents/x86_64-win/<name>.vst3`, Linux `Contents/x86_64-linux/<name>.so`;
/// an older Windows single-file `.vst3` is the binary itself. (Layout from the
/// VST3 spec; verify per OS.)
pub(crate) fn binary_path(bundle: &Path) -> Result<PathBuf>;

// module.rs
pub struct Vst3Module { /* library, factory, path */ }
impl Vst3Module {
    pub fn load(path: &Path) -> Result<Arc<Self>>;
    pub fn descriptors(&self) -> Vec<PluginDescriptor>;
    pub fn instantiate(self: &Arc<Self>, class_id: &str) -> Result<Vst3Plugin>;
}

// instance.rs
pub struct Vst3Plugin { /* module, component, processor, controller, queues, buffers */ }
impl PluginInstance for Vst3Plugin { /* ... */ }
impl Vst3Plugin {
    pub fn take_restart_flags(&self) -> RestartFlags; // recorded now, used by the pump in phase 2
}
```

`PluginRef::id` is a `String`; for VST3 it holds the 128-bit class id as 32 hex
digits, which is stable across versions of the plugin.

Mapping to `PluginInstance`:

- **Lifecycle:** create component → `initialize(host_application)` → get the
  controller (same object, or a separate class through
  `IComponent::getControllerClassId`, connected with `IConnectionPoint`) →
  `setComponentState` is not needed at load → `setupProcessing` → activate buses
  → `setActive(true)` → `setProcessing(true)`. `activate`/`deactivate` map onto
  these.
- **Buses:** read `getBusCount`/`getBusInfo` for audio input and output; report
  the main buses' channel counts as `AudioPortLayout`. Extra buses are left
  inactive in Step 1.
- **Parameters (decided, Decisions 5):** `IEditController::getParameterCount` /
  `getParameterInfo` → `ParamInfo`, with `min`/`max`/`default` in **plain
  units**: `normalizedParamToPlain(id, 0.0)`, `(id, 1.0)` and
  `(id, defaultNormalizedValue)`. `param_value` returns
  `normalizedParamToPlain(getParamNormalized)`; `set_param`/`set_param_at` take
  plain values and convert with `plainParamToNormalized` before queuing, so the
  audio thread only moves normalised points into `IParameterChanges`. Saved
  sessions (`InsertState::params`) hold plain values. `set_param_at` queues a
  change with its frame.
- **Process:** build `ProcessData` with input/output `AudioBusBuffers` pointing
  at the `PlanarBuffer` planes (copy into preallocated pointer tables),
  `ProcessContext` from `BlockTime` (tempo, position, playing state), input
  parameter changes and events sorted by sample offset. Output parameter
  changes and `IComponentHandler` edits go to `drain_changes`. Everything is
  preallocated in `activate`; `process` must not allocate.
- **Latency:** `IAudioProcessor::getLatencySamples`.
- **State:** `getState`/`setState` through the `IBStream`, then
  `IEditController::setComponentState` with the same bytes, as VST3 requires.
  `control()` returns a `Vst3Control` that reads parameters and saves state from
  the main thread; restoring state while processing is deferred to the pump
  phase if it needs the audio thread stopped **(guess)**.

### How it fits the existing plugins module

`PluginInstance` and `PluginNode` do not change. `PluginLoader` already takes a
`&PluginRef` with a format, so VST3 is one more match arm in `default_loader`.
`LoadedPlugin`, handover (`PluginNode::adopting`, `carry`), state files
(`plugins/<insert id>.state`) and `plugin::changes` work unchanged because they
only use the trait. The session file already stores `PluginFormat::Vst3`.

### Test plan

- **Unit tests without any plugin:** bundle binary-path resolution for each OS
  layout (with fake directories), class-id hex round trip, UTF-16 string
  conversion, `IBStream` read/write/seek, parameter queue ordering by sample
  offset.
- **Superb's own test plugin, built in CI:** a small VST3 effect (stereo gain,
  one parameter, fixed latency, small state) written for this repo as a
  `cdylib` in `tests/fixtures/vst3-test-plugin/`, using the `vst3` crate, in the
  spirit of `clap/test_plugin.rs` but as a real shared library. The test builds
  it (`cargo build --manifest-path tests/fixtures/vst3-test-plugin/Cargo.toml`),
  assembles a `.vst3` bundle in a temp directory with the right layout, and
  runs: scan finds it, load, descriptor and ports, parameter list, set/get,
  process a block and check the gain, sample-accurate change mid-block, state
  round trip, latency, handover through a rebuild, and no allocation in
  `process` (`assert_no_alloc`, as in `tests/plugin_handover_no_alloc.rs`).
  Because it is Superb's own code, CI needs no third-party download.
- **A real, freely available plugin, run by hand or in a manual job:**
  Steinberg's own SDK examples **AGain** and **ADelay**, which the SDK builds
  with CMake ("Check the folder `public.sdk/samples/vst/again`"), under the
  SDK's MIT licence from 3.8. Also useful: the SDK's *VST3 Host Checker* and
  *AGain Sample Accurate*. For a widely used third-party plugin, Surge XT is free to download, but it is GPL-3.0 **(guess: check)**; hosting it for testing
  is fine, redistributing it with the repo is not. Melodyne is not free and is
  for the ARA phase.
- Steinberg also ships a `validator` tool, but it checks plugins, not hosts, so it is not used here.
- Full suite: `cargo test --features vst3`, `cargo clippy --features vst3`,
  `cargo fmt --all -- --check`, `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
  --features vst3`, plus the default-feature suite unchanged.

### Definition of done

1. With `--features vst3`, a VST3 effect is scanned, loaded through
   `default_loader`, placed as an insert, heard, automated within a block, saved
   and reopened with its state, and kept across rebuilds.
2. Without the feature, behaviour and the stub's messages are unchanged.
3. The fixture-based tests pass on macOS, and on Linux and Windows if those are
   in scope (open question 8); no-alloc test passes.
4. AGain and ADelay from the Steinberg SDK load and process in a manual check.
5. Docs, CHANGELOG, CONTRIBUTING unsafe list and DESIGN.md updated.

### Size

**L**: about two to three weeks. COM lifetime and controller handling are the
bulk; the session side is small because the trait already exists.

### Risks

- **COM reference counting and object lifetime**, especially separate
  component and controller, and a plugin that crashes on a wrong call order.
- **Threading:** controller calls on the main thread, `process` on the audio
  thread; `IComponentHandler` may be called from either.
- **Plain-unit conversion** calls the controller (`plainParamToNormalized`),
  which VST3 defines as a main-thread call; queued changes should be converted
  before they reach the audio thread, and a plugin with an odd mapping could
  round-trip imperfectly.
- **Bundle layouts** differ per OS, and old Windows single-file `.vst3` exist.
- **Plugins that allocate or lock in `process`** are their bug, but can break
  the no-alloc test if it measures the whole call; test with the fixture.
- **Crashes in third-party plugins** take the host down; out-of-process hosting
  is out of scope.
- **The `vst3` crate is pre-1.0**; pin `=0.3.0`.

### Status (2026-12-14): implemented, with these changes to the plan

Step 1 is in `src/primitives/plugins/vst3/` behind the `vst3` feature. Where
the plan above turned out wrong or vague, the code does this instead:

- **Layout:** `vst3` stays one always-compiled module (`vst3/mod.rs`), which
  is the old stub without the feature and may use `unsafe` only with it
  (`cfg_attr`). Module entry and exit, and the factory, live in `module.rs`;
  `bundle.rs` only finds the binary. The feature also pulls `libloading`
  (ISC), as CLAP does.
- **`setComponentState` is called at load**, with the processor's
  `getState`, so the controller shows the processor's values (the SDK's
  AGain Sample Accurate starts its processor's gain at 0 while the
  controller's default is 1; real hosts sync it the same way).
- **Plain-unit conversion on the audio thread:** `set_param_at`, the
  plugin's output parameter changes and controller edits convert on the
  audio thread, because `PluginInstance` has no main-thread step before
  `process`. The SDK's mappings are pure, so this works with every plugin
  tried; a per-parameter cache filled on the main thread is the fix if a
  plugin needs it.
- **Controller edits** (`performEdit` with its `beginEdit`/`endEdit`) go
  through a bounded queue, become `PluginChange`s, and are sent to the
  processor at the start of the next block.
- **State format:** `SV3S`, then the processor's bytes, then the
  controller's, each with a 64-bit length; bytes without the header load as
  processor state alone.
- **The host makes `IMessage` / `IAttributeList`** (`IHostApplication::createInstance`),
  which processor–controller connections need.
- **`reset`** is `setProcessing(false)` then `(true)`; **`restartComponent`**
  flags are recorded (`take_restart_flags`) and not acted on.
- **Tests** are unit tests inside the crate (`vst3/mod.rs`, `scan.rs`,
  `plugin.rs`), so the no-alloc check reuses the test binary's
  `CountingAllocator`; the fixture is built by the tests into
  `target/vst3-test-plugin`.
- **Manual check (macOS, SDK 3.8.1):** ADelay and AGain Sample Accurate,
  built with `SMTG_ENABLE_VSTGUI_SUPPORT=OFF`, load, process, take a
  sample-accurate change and round-trip state. Plain AGain needs VSTGUI and
  was not built. The SDK's "Advanced Tutorial" class in the AGain Sample
  Accurate bundle refuses its own saved state (its `getState` writes a double,
  its `setState` first reads a count); that is the sample's bug.
- **Since (Dec 15):** a parameter set while inactive is flushed to the
  processor with a zero-sample block before a save; instruments are track
  sources; `restartComponent` reaches `plugin::service`.
- **Not yet:** extra buses get silence;
  a component with no controller is refused; Linux and Windows paths are
  written from the spec but not yet compiled or run.
