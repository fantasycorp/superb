# Architecture

How Superb is put together, and the rules every module follows.

You do not need this page to use Superb; it is for understanding the
engine or changing it. If the DAW words are new to you, read
[Terminology](TERMINOLOGY.md) first. [Build a DAW](daw/index.md) covers the flows.

## Four modules

```text
 superb::daw       sessions, tracks, clips, mixing, recording
    │  └── daw::plugins loads plugins; daw::primitives is what the flows are made of
    ▼
 superb::plugin    writing an instrument or effect, exporting it as VST3, AU and CLAP
    │  └── plugin::react opens its editor
    ▼
 superb::ui        draws React screens natively, for either
    ▼
 superb::audio     buffers, graph, MIDI, transport, analysis, devices, files
```

Each uses only what is below it. `tests/layers.rs` fails if `plugin`, `ui`
or `audio` names `daw`, so a plugin never carries a DAW inside it. The rest
of this page is mostly about `daw` and `audio`.

## The big picture

A DAW has two very different jobs. One is **memory**: what the session
remembers, its tracks, clips, tempo and routing, edited by a person on a
UI thread that may take its time and saved to a file. The other is an
**engine**: a callback the audio hardware fires every few milliseconds
that must fill the next buffer before the deadline, every time, without
ever waiting. Superb keeps the two apart
and connects them deliberately.

```text
 daw: flows (free functions over a Session)
 session · track · clip · marker · transport · send · insert · plugins · midi · record · metronome · export · devices
 ─────────────────────────────────────────────────────────────────────
 daw::primitives and audio
   memory side (UI thread)             engine side (audio thread)

   session ── Memory: tracks, clips    io         EngineHandle ◄─queues─► AudioThread
   undo    ── history                  io         Engine, offline render, WAV, devices
                  session::steps::rebuild ───► mixer      strips, buses, sends, inserts
   automation ─► Arc<AtomicF32> ─────► graph      nodes, schedule, live swap
                                       plugins    PluginNode, CLAP and VST3 hosts
                                       transport  playhead, tempo map
                                       midi       events per block
                                       buffers    planar f32 blocks
                                       realtime   queues, atomics, proofs
                                       (root)     time, IDs, errors
```

`session`, `undo`, `automation`, `mixer` and `plugins` are
`daw::primitives`; the rest is `audio`. Neither ever imports a flow. Flows
import both and each other, and all of them work on the `Session`.

Three more modules in `daw` sit beside the flows. None is needed to use them:

| module | is | feature |
|---|---|---|
| `sequence` | writing notes as text; it returns plain `MidiNote`s | |
| `state`, `bridge` | what a screen shows and the commands it sends: `state` for a Rust UI, `bridge` for a React one | `bridge` |

## The Session

`Session` (`src/daw/session/mod.rs`) is the one thing a program works on: a
plain record of the `Memory` (what gets saved), its `UndoStack`, the
`AudioCache`, the `EngineHandle` control handle, the `AudioThread` (until a
device takes it), the live controls of the last mixer that was built
(`MixerHandles`: one strip handle per track and bus, one per send, keyed
by the memory's ids) and the recording in progress. It has constructors and
nothing else. Flow verbs take `&mut Session` so a call does not need seven
arguments; steps take the fields they need, so a program can assemble its
own verb.

## The two-thread contract

Every type that runs on the audio thread follows the same shape:

1. **`prepare(sample_rate, max_frames)`** runs on the control thread. It may
   allocate: buffers, schedules, delay lines, plugin activation.
2. **`process(...)`** runs on the audio thread once per block. It must not
   allocate, block or lock, and it never processes more frames than
   `prepare` was told.

This is not a convention but a tested property. `audio::realtime`
provides a counting global allocator, and the integration tests under
`tests/` run hundreds of blocks under it, moving parameters and swapping
graphs, and fail on a single heap operation.

Data crosses the thread boundary in exactly three ways:

* **Parameters** are `Arc<AtomicF32>` or `AtomicBool` handles. The UI
  stores, the audio thread loads once per block and ramps to the new value
  so nothing clicks.
* **Events** (MIDI, transport commands, plugin parameter changes, captured
  audio blocks) travel through the wait-free single-producer
  single-consumer queue in `audio::realtime::spsc`. Queues are
  allocated once; a full queue refuses and counts, never blocks.
* **Structure** (nodes and edges) never changes under a running graph.
  The control side builds and prepares a whole new graph, publishes it,
  and the audio side swaps it in between two blocks with a pointer
  exchange (`audio::graph::live`). The retired graph travels back
  over a second queue and is freed on the control thread, so nothing is
  ever dropped on the audio thread.

## From session to sound

1. **`daw::primitives::session`** holds the `Memory` as plain data: tracks
   (audio, MIDI or bus) with their state (volume, pan, mute, solo, arm,
   monitor, input), clips on tracks, markers, a tempo map, loop range, routing
   (each track's output bus and its sends) and insert chains (effect,
   state, preset). It knows nothing about audio
   threads, so it can be cloned, saved as JSON and undone freely. Edits go
   through `daw::primitives::undo` commands, which restore removed objects under
   their original IDs so the UI's handles stay valid.
2. **`session::steps::rebuild`** turns the memory into a mixer and hands
   it to the engine. Structural flows call it; its steps are public:
   * `build_mixer` makes a strip per track and a bus per bus track with
     the track's volume, pan, mute and solo, routes each output where the
     memory says, adds a send per send in the memory, and attaches one source
     node per audible clip: `BufferPlayerNode` for audio held in memory,
     `ScheduledSynthNode` for MIDI notes converted through the tempo map,
     plus a synth for every monitoring MIDI track, a tap on the
     engine's live input for every monitoring audio track, and the
     metronome's click on the master. It returns
     the `MixerHandles` the control side keeps, keyed by the memory's ids (the
     mixer has its own id namespace, which the flows never see).
   * `publish` prepares the mixer's graph and sends it to the engine.
3. **`daw::primitives::mixer`** builds the mixer out of graph nodes: every
   track is an input summing node, an insert chain, and a strip node
   (volume, pan, mute/solo, meter); buses are the same; sends are gain nodes tapped
   before or after the fader.
4. **`audio::graph`** compiles the nodes into a topological schedule,
   propagates silence so idle branches cost nothing, delays shorter parallel
   paths so everything stays time-aligned, and routes MIDI to the nodes
   that asked for it.
5. **`Engine::live`** (`audio::io`) is the running engine: an
   `EngineHandle` on the control side (commands, graph publishing, software
   MIDI, position and state atomics) and an `AudioThread` on the audio
   side, which applies commands, drains MIDI, renders a block through
   `Engine` and publishes the position. `session::steps::render_blocks`
   ticks the thread by hand; `devices::output` moves it into a device
   callback.
6. **`audio::io::Engine`** owns a `Transport` and a processor. Each
   block it advances the playhead, splits the block at loop wraps, delivers
   queued MIDI at sample-accurate frames, runs the processor and copies the
   result out. `offline::render` drives a private engine for `export`.

Recording runs the other way: the audio input (`devices::input`, or any
producer) fills a capture queue, a collector thread (or `record::collect`,
for a queue you fill yourself) moves blocks into memory on the control
thread, and
`record::stop` writes each track's audio as a WAV file into the session
folder, keeps it in memory, and places one clip per armed track as a
single undo step.

## Rules of the house

These decisions are load-bearing. Change them only on purpose, and update
this page when you do.

**Time.** Audio time is an integer number of samples (`i64`, signed so
pre-roll exists). Musical time is `f64` beats, and a beat is a quarter
note whatever the meter (a 6/8 bar is three beats), as in Logic and
Cubase; meter changes start on bars and change numbering, grid and click
accents, never the audio's place in time. Only `TempoMap` converts
between them. Tempo ramps are linear in bpm over beats and integrated in
closed form so beats and seconds round-trip exactly.

**Buffers.** The graph works in planar `f32` (one slice per channel).
Buffers have a capacity and an active frame count; shrinking is free,
growing is an error. Interleaved buffers exist only at the device and file
boundary.

**Graph.** Every node has one input bus and one output bus. Several
producers feeding a node are summed. Channel-count mismatches follow one
rule: mono fans out, multi-channel folds to mono by averaging, otherwise
the common channels map one to one. Silence is a status a node returns,
not a scan of its buffer, and silent producers are skipped downstream.
Cycles are rejected when an edge is added. Latency compensation is computed
in `prepare` after nodes are prepared (a plugin may only know its latency
then), and it delays edges, never a node's own buffers.

**MIDI.** MIDI edges are a separate edge set from audio edges. With no
MIDI edges the block's events are broadcast to every node; once any edge
exists only its targets see them. External MIDI is placed by timestamp on
the engine's stream clock; a producer on a different clock is clamped into
the block rather than dropped. Hardware MIDI input (midir) and audio
callbacks (cpal) use different clocks today, so hardware MIDI lands at
block resolution until a bridge re-stamps it.

**Mixer.** Tracks default to a constant-power pan law (−3 dB at centre,
right for mono sources); buses and the master default to balance (unity at
centre, right for stereo material). Solo is a shared counter: a track is
heard if nothing is soloed or it is soloed itself; buses ignore solo.
Inserts sit between the input node and the strip node; pre-fader sends
tap after the last insert.

**Live engine.** Commands and graphs go one way, position and transport
state come back as atomics. A seek that no block has applied yet is
already the position the handle reports, so the playhead is never read
back as the place it just left. The tempo map travels like a graph: a rebuild
sends the memory's whole map and the audio thread hands the old one back
to be freed, so a tempo or meter change never allocates there. Captured
audio enters the same way: a
`LiveInput` attached by command, pulled into a ring before each block and
handed to every node as `ProcessContext::input`, so monitoring is a node
on the strip and nothing locks. Incoming MIDI leaves the same way while a
recording captures it: stamped with the transport position and queued
for the control side to turn into notes. A published graph must be prepared for the engine's
sample rate and block size or it is rejected, never re-prepared on the
audio thread. The swap queue holds two graphs; `session::steps::rebuild` reclaims
retired graphs before building and, while the audio thread is still owned
by the `Session`, applies the swap itself so repeated rebuilds never back
up. While a device drives it, a burst of edits in one go waits for the
queue to empty, one graph per block, instead of failing. The device
stream holds the audio thread behind a lock it only ever tries, never
waits on, so the control side can take the thread back (`LiveOutput::stop`)
to go offline or move to another device without losing the engine. When a device drives it, the audio thread publishes where and when
the transport began rolling on the device clock (`RollStart`, at the
block's playback instant); captured blocks carry their capture instant, so
a recording that lines its first frame up with the roll start has taken
the buffers in and out back without a setting.

**Automation.** Envelope edits allocate and belong on the control thread.
The read path evaluates into atomics or a caller's scratch buffer without
touching the heap. Modes are Off, Read, Touch, Latch and Write; when the
transport is stopped every mode is a no-op in both directions.

**Undo.** History is a linear stack of steps; a step is one command, a
coalesced run of same-key commands, or a group. Commands capture the
previous state in `apply`, not at construction, so redo after other edits
is still correct. A failed revert clears the whole history because the
memory state is unknown. The clean (saved) state is a depth index that
becomes unreachable if the saved step is coalesced onto or discarded.
Flows add one convention on top: state (mute, solo, arm, monitor, input,
send on/off, looping) is not an edit. It changes the memory directly and tells
the history its saved point is gone (`UndoStack::mark_dirty`), so it is
saved but never undone. Volume and pan are state in the memory but
continuous, so they go through the history and coalesce.

**Memory.** The memory is plain data with no `Arc` handles and no audio
types. Each object's settable fields sit under one `state` field
(`TrackState`, `ClipState`, `SendState`, `InsertState`). IDs come from one per-session counter and are never reused. The
file format is a separate primitive-only snapshot with a format version,
not the in-memory types, and old fields load with defaults. Routing is
validated in the memory (targets must be buses, bus chains may not form
a cycle), and removing a bus detaches what fed it instead of failing.

**Files.** A session is a folder from its creation: `memory.json` beside `audio/`,
where recordings land as 32-bit float WAV at the session's rate, named
`<track> <n>.wav`; clips refer to them by relative path. Undoing a
recording deletes the files it wrote; nothing else does. The MPL-2.0 decoder is imported from exactly one source file and
returns Superb types only; a default-feature test scans the crate for stray
mentions. Decoding is whole-file and lenient: a truncated file yields the
frames it has, a corrupt packet is skipped, an unrecognised container is
an error. Writing is WAV only.

**Plugins.** Hosted plugins enter a graph only as `PluginNode`, so
scheduling, silence, MIDI routing and latency compensation treat them like
built-ins. FFI is confined to the hosts, the plugin exporters and the
renderer (CONTRIBUTING.md lists the modules), and every unsafe block
states its invariant. The CLAP host is tested against an in-process plugin
and the VST3 host against a fixture plugin the tests build. `start_processing` is deferred to the
first `process` and `stop_processing` to `deactivate`. The memory stores
an `Insert` per effect: which one, its parameter values and a plugin's
saved preset. `session::steps::rebuild` builds the built-in effects
(`graph::dynamics`) onto their strips with those values; the `insert`
flow edits them.

**Plugins in a session.** A plugin insert is loaded once, by
`Session::plugin_loader`, and its instance then lives in the running
mixer. A rebuild does not load it again. The new mixer gets a
`PluginNode::adopting` under the insert's id, and when the audio thread
swaps the graphs it moves the instance from the old node to the new one
(`Node::carry`, `AudioGraph::adopt_from`): a pointer move between two
blocks, with no allocation, no lock and no block of dry signal, proven by
`tests/plugin_handover_no_alloc.rs`. The control side keeps a
`session::plugins::LoadedPlugin`: the descriptor, the parameters, and a
`PluginControl`, the plugin's main-thread side, through which a value is
read and the state saved while the instance processes. A parameter goes
to the plugin through its node's queue, as a `ParamChange` that lands on
a frame inside the block (CLAP events are timed; the host keeps its
event list in time order without allocating). What the plugin changes
itself comes back on a second queue, which travels with the instance
across hand-overs: `plugins::changes` reads it, and puts each value into
the memory as an edit. `session::save` writes each plugin's state to
`plugins/<insert id>.state`, beside `memory.json` and not inside it. An instance whose insert is no
longer in the mixer is left in the retired graph and freed with it on
the control thread, after its state has been written into the memory.

**Rebuild.** A rebuild builds a whole new mixer and swaps it in; it never
edits the running one. That keeps the audio thread's contract simple at
the cost of resetting meters and the built-in effects' envelopes. Plugin
instances are the exception: they are handed from the old mixer to the
new one at the swap. A pan law set on a live strip is carried over to the track's
new strip; nothing else set on a handle alone is. Structural edits trigger it themselves: at once while a device
drives the engine, otherwise at the next start or render. Level edits and
state changes do not rebuild because they go to the live handles directly.

**Features.** Nothing is on by default. `plugin` turns on plugin export and
`daw` the DAW with its CLAP host; hardware (`devices`, `midi-io`), the
copyleft decoder (`files`), VST3 hosting (`vst3`) and every screen feature
(`bridge`, `ui`, `ui-render`, `ui-wasm`) are opt-in on top, so
`cargo test --features daw` needs nothing but Rust.

## Where does new code go?

| you want to add | it belongs in |
|---|---|
| a new kind of processor (effect, generator) | a `Node` impl, in `audio::graph::nodes` if general, otherwise in your app |
| a new mixer feature (VCA groups) | `daw::primitives::mixer`, built from graph nodes |
| something the session remembers | `daw::primitives::session` (plain data) plus a command in `daw::primitives::session::commands` |
| a new audio file format | `audio::io::files`, keeping any copyleft crate inside `decode.rs` |
| a new audio or MIDI backend | `audio::io::device` or `audio::midi::input`, behind a feature |
| a plugin format to load | a `PluginInstance` impl in `daw::primitives::plugins` |
| a plugin format to export | a module in `plugin`, behind its own `*-export` feature |
| a building block for writing sound | `plugin`, if it holds no DAW idea |
| an everyday task made of several primitive calls | a verb in the matching flow, with its steps in `steps` and a "Made of:" list |
| a new thing or task (say, comping) | a new flow module in `src/daw/`, plus a doc in `docs/daw/` and an example |
| a shared type or tool (time type, queue) | the `audio` root or `audio::realtime` |

## Not there yet

[../DESIGN.md](../DESIGN.md) is the one list of what is not built and the
order to build it in. ARA 2 plugin support is designed in
[../ARA2_DESIGN.md](../ARA2_DESIGN.md) and follows the plugins flow.
