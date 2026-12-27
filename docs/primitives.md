# Primitives

The engine, module by module: what each does, which thread it runs on, and what it does not do.

Most programs only need the [flows](flows.md). Come here when a flow is not
quite what you want, or to build on the engine directly.

| page | in DAW terms | holds |
|---|---|---|
| [buffers](primitives/buffers.md) | audio buffers | blocks of samples, gain and decibel helpers |
| [realtime](primitives/realtime.md) | talking to the audio thread | wait-free queue, atomic floats, allocation counting, load meter |
| [transport](primitives/transport.md) | the transport bar | play state, playhead, tempo and meter map, loop range |
| [midi](primitives/midi.md) | MIDI | messages, events per block, hardware inputs |
| [graph](primitives/graph.md) | the signal path | the `Node` trait, scheduling, latency compensation, live swaps |
| [dynamics](primitives/dynamics.md) | dynamics | compressor, limiter, gate, de-esser, leveler |
| [mixer](primitives/mixer.md) | the mixer | tracks, buses, sends, inserts, pan laws, meters |
| [automation](primitives/automation.md) | automation | envelopes; read, touch, latch and write |
| [analysis](primitives/analysis.md) | meters and loudness | true peak, LUFS, lining recordings up, silence |
| [undo](primitives/undo.md) | undo history | an undo stack with groups and merging |
| [session](primitives/session.md) | what a session remembers | `Memory`: tracks, clips, routing, tempo; saving and loading |
| [plugins](primitives/plugins.md) | the plugin host | CLAP and VST3 plugins as graph nodes |
| [io](primitives/io.md) | engine, devices, files | the block loop, offline render, WAV, decoding, device streams |

The rest of this page is the root module, `superb::primitives`: the types
the others share.

## Purpose

The root of `superb::primitives` is the bottom of the engine: every other
module depends on it, and it depends on nothing else in the crate. Everything
here is `Copy`-friendly (except the `SuperbError` variants that carry a
path, a name or a message) and safe to touch on the audio thread — it defines the vocabulary
(time, sample rates, IDs, errors) that the rest of the SDK builds on, but does
no scheduling, buffering or I/O itself.

## Key types

* `SampleRate` — validated integer Hz (`1_000..=1_536_000`), with `f64` and
  seconds/samples conversion helpers.
* `TimePosition` / `TimeDuration` — signed, integer sample-accurate audio-domain
  position/duration (signed so pre-roll is representable).
* `BeatPosition` / `BeatDuration` — musical position/duration in quarter notes
  (`f64`); independent of sample rate.
* `TimeSignature` — validated `numerator/denominator` meter with `bar_length`
  and `beat_length` helpers.
* `IdGenerator` / `TrackId`, `BusId`, `SendId`, `NodeId`, `PortId`, `ClipId`,
  `MarkerId`, `ParamId`, `InsertId` — monotonic `u64` newtype IDs, `0`
  reserved as "invalid". `RawId` is that `u64`.
* `SuperbError` / `Result<T>` — the shared error enum used across the SDK.
  `SuperbError::Cancelled` is what a long operation returns when its
  `Progress` was cancelled.
* `Progress` — a cloneable handle a long operation (a bounce, a stem set,
  an import, a plugin scan) reports to and any thread can cancel through:
  `done()` of `total()` in the operation's own units, `fraction()`,
  `cancel()`. Clones share one operation.

## Usage

```rust
use superb::primitives::{SampleRate, TimePosition, BeatPosition};

let rate = SampleRate::new(48_000).unwrap();
let half_second = TimePosition::from_seconds(0.5, rate);
assert_eq!(half_second.samples(), 24_000);
assert_eq!(half_second.to_seconds(rate), 0.5);

// Beats are independent of sample rate; the tempo map in
// `primitives::transport` converts between the two domains.
let two_bars_of_4_4 = BeatPosition::new(8.0);
assert_eq!(two_bars_of_4_4.beats(), 8.0);
```

```rust
use superb::primitives::{IdGenerator, NodeId};

let gen = IdGenerator::new();
let a: NodeId = gen.next();
let b: NodeId = gen.next();
assert!(a.is_valid());
assert!(b > a);
```

## Real-time notes

Every type here is stack-only (`Vec`/`String`-free except
the `SuperbError` variants that carry a path or a message, which are only
ever constructed off the audio thread)
so arithmetic on `TimePosition`, `BeatPosition`, `SampleRate` etc. never
allocates. `IdGenerator::next_raw` is a single lock-free `AtomicU64::fetch_add`
(`src/primitives/ids.rs`, proven single-threaded and cross-thread by
`generator_is_monotonic_and_never_yields_invalid` and
`generator_is_unique_across_threads`), so IDs may be minted from any thread,
including the audio thread. There is no allocator dependency to prove
no-alloc against here — that guarantee is established downstream in
the `tests/graph_no_alloc.rs` integration test, which exercises these types
as part of a real process call.

## Limitations / next

* `TimePosition`/`TimeDuration` are `i64` samples — no explicit overflow
  checking beyond what `i64` arithmetic gives you.
* `BeatPosition`/`BeatDuration` are `f64`; no rational/tick-exact
  representation.
* Converting between the audio and musical domains requires a tempo map,
  which lives in `primitives::transport`, not here.
* `IdGenerator` never reuses IDs and has no persistence story of its own;
  `primitives::session` keeps its own ID counter and saves it with the memory.
