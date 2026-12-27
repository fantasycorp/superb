# Superb

An open-source Rust SDK for building a digital audio workstation (DAW) and audio plugins. Apache-2.0 OR MIT.

## What you can build

| to build | use | start here |
|---|---|---|
| a DAW, or any program that plays, records or mixes | the `superb` crate | [Quick start: play a session](docs/quick-start.md#play-a-session) |
| a VST3, Audio Unit or CLAP plugin | the `superb` command | [Quick start: make a plugin](docs/quick-start.md#make-a-plugin) |
| a screen for either, in React | `@fantasycorp/superb` | [Quick start: add a screen](docs/quick-start.md#add-a-screen) |

They work together or alone. The crate needs no UI, and draws nothing
unless you turn a UI feature on.

## In a few lines

```sh
cargo add superb
```

```rust
use superb::prelude::*;
use superb::sequence;

fn main() -> Result<()> {
    let mut session = session::new()?;                             // a scratch folder, 48 kHz
    let bass = track::add(&mut session, "Bass", TrackKind::Midi)?;
    track::instrument(&mut session, bass, Instrument::Subtractive)?;   // the built-in synth
    let riff = sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?;     // eighth notes
    clip::add(&mut session, bass, riff, TimePosition::ZERO)?;
    track::volume(&mut session, bass, -6.0)?;

    transport::start(&mut session)?;
    let audio = session::steps::render_blocks(&mut session, 100)?;  // no sound card needed
    println!("peak {:.3}", audio.peak());
    Ok(())
}
```

To hear it, turn on the `devices` feature and call
`devices::output(&mut session, None)?` before `transport::start`.

## How it is organised

**Flows** are modules named after what you work with: `session`, `track`,
`clip`, `marker`, `transport`, `send`, `insert`, `plugin`, `midi`,
`record`, `metronome`, `export` and `devices`. Each is a set of plain
functions that take a `Session` and do a whole job. Start with these.

**Primitives**, under `superb::primitives`, are the engine the flows are
made of: buffers, the processing graph, the mixer, undo, plugin hosting.
Every flow function's docs list the primitives it calls, so you can call
them yourself when a flow is not quite what you want.

**`superb::dsp`** is for writing sound: an instrument or an effect, once,
for your own sessions and for every plugin format.

## Documentation

| page | what it answers |
|---|---|
| [Quick start](docs/quick-start.md) | how do I get something running? |
| [Find a function](docs/tasks.md) | which function does this job? |
| [Flows](docs/flows.md) | how do I work with sessions, tracks, clips and the rest? |
| [Plugins](docs/plugins/index.md) | how do I write, test and ship a plugin? |
| [Command line](docs/cli.md) | what does `superb bundle` (or `dev`, `setup` …) do? |
| [React UI](docs/react/index.md) | how do I build a screen? |
| [Primitives](docs/primitives.md) | how does each part of the engine behave? |
| [Architecture](docs/ARCHITECTURE.md) | why is it built this way? |
| [Terminology](docs/TERMINOLOGY.md) | what does this DAW word mean? |
| [Examples](examples/README.md) | can I see a whole program? |
| [Not built yet](DESIGN.md) | what is missing, and what comes next? |

Every signature is on [docs.rs](https://docs.rs/superb). On the
documentation site, `/llms.txt` is an index for an agent and
`/llms-full.txt` is every page in one file.

## Cargo features

Only `clap` is on by default, so the crate builds and tests with nothing
but Rust.

| feature | turns on |
|---|---|
| **Hardware and files** | |
| `devices` | audio inputs and outputs (cpal) |
| `midi-io` | hardware MIDI inputs (midir) |
| `hardware` | both of the above |
| `files` | reading AIFF, FLAC, ALAC, MP3, AAC, Ogg Vorbis, CAF and Matroska as well as WAV; resampling. Includes one MPL-2.0 dependency |
| **Hosting plugins** | |
| `clap` (default) | CLAP plugins in a session |
| `vst3` | VST3 plugins in a session |
| **Making plugins** | |
| `vst3-export`, `au-export`, `clap-export` | the formats `export_plugin!` writes |
| **Screens** | |
| `bridge` | a session's state and commands for a React screen |
| `ui` | React in a native window or a plugin editor; needs [`superb setup`](docs/cli.md#superb-setup) |
| `ui-render` | the renderer alone, to a PNG |
| `ui-wasm` | the renderer on a browser canvas |
| `geometry` | timeline pixel maths, for a UI written in Rust |

You need Rust 1.95 or newer. On Debian or Ubuntu, `devices` and `midi-io`
also need `pkg-config libasound2-dev`, and `ui` needs `libfontconfig1-dev`.

## Safe on the audio thread

Everything on the audio path is allocated before it runs. `process` never
allocates, locks or waits, and tests under `tests/` prove it with a
counting allocator, including while parameters move and the mixer is
swapped under a running engine.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) has the checks and the rules. All code
here is original work written for Superb.

## Licence

Apache-2.0 OR MIT, at your option. Default dependencies are Apache-2.0,
MIT or ISC. The one MPL-2.0 dependency, the symphonia decoder, is behind
the `files` feature and used from a single source file.
