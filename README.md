# Superb

An open-source Rust SDK with two jobs: making audio plugins, and building a digital audio workstation (DAW). Apache-2.0 OR MIT.

| | make a plugin | build a DAW |
|---|---|---|
| you get | a VST3, Audio Unit and CLAP from one source | sessions, tracks, clips, a mixer, recording |
| start | `superb plugin new "Tape Drive"` | `superb daw new "My DAW"` |
| add it yourself | `cargo add superb --features plugin` | `cargo add superb --features daw` |
| Rust | `use superb::plugin::*;` | `use superb::daw::*;` |
| React | `@fantasycorp/superb/plugin` | `@fantasycorp/superb/daw` |
| read | [Make a plugin](docs/plugin/index.md) | [Build a DAW](docs/daw/index.md) |

The [`superb` command](docs/cli.md) makes, previews and packs both. React
is optional: neither side draws anything unless you turn a screen on.

## Make a plugin

```sh
cargo add superb --features plugin
```

```rust
use superb::plugin::*;

#[derive(Default)]
struct Drive;

impl Effect for Drive {
    const PARAMS: &[Param] = &[Param::db("Drive", 12.0)];

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        let [drive] = p.values();
        let gain = db_to_linear(drive);
        for plane in planes {
            plane.iter_mut().for_each(|x| *x = (*x * gain).tanh());
        }
    }
}

export_plugin!(Fx<Drive>);   // VST3, Audio Unit and CLAP
```

`superb install` builds it and puts it where your DAW looks.

## Build a DAW

```sh
cargo add superb --features daw
```

```rust
use superb::daw::*;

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

To hear it, add the `devices` feature and call
`devices::output(&mut session, None)?` before `transport::start`.

## How it is organised

| module | is |
|---|---|
| `superb::plugin` | writing sound once and exporting it in every plugin format |
| `superb::daw` | one module per thing you work with: `session`, `track`, `clip`, `transport`, `record` and the rest. `daw::plugins` loads other people's plugins; `daw::primitives` is what it is all made of |
| `superb::audio` | the engine under both: buffers, the real-time graph, MIDI, devices, files |
| `superb::ui` | the renderer that draws React screens natively, for either |

`daw` can use `plugin`: an effect you wrote also goes on a track. `plugin`
never uses `daw`, so a plugin does not carry a DAW inside it.

## Documentation

| page | what it answers |
|---|---|
| [Quick start](docs/quick-start.md) | how do I get something running? |
| [Find a function](docs/tasks.md) | which DAW function does this job? |
| [Make a plugin](docs/plugin/index.md) | how do I write, test and ship a plugin? |
| [Build a DAW](docs/daw/index.md) | how do I work with sessions, tracks, clips and the rest? |
| [Command line](docs/cli.md) | what does `superb bundle` (or `dev`, `setup` …) do? |
| [React UI](docs/react/index.md) | how do I build a screen? |
| [Audio engine](docs/audio/index.md) | how does each part of the engine behave? |
| [Architecture](docs/ARCHITECTURE.md) | why is it built this way? |
| [Terminology](docs/TERMINOLOGY.md) | what does this DAW word mean? |
| [Examples](examples/README.md) | can I see a whole program? |
| [Not built yet](DESIGN.md) | what is missing, and what comes next? |

Every signature is on [docs.rs](https://docs.rs/superb). On the
documentation site, `/llms.txt` is an index for an agent and
`/llms-full.txt` is every page in one file.

## Cargo features

None is on by default. Turn on the one for what you are making, then what
it needs.

| feature | turns on |
|---|---|
| **Make a plugin** | |
| `plugin` | `export_plugin!` in every format; `vst3-export`, `au-export` and `clap-export` are one each |
| **Build a DAW** | |
| `daw` | `superb::daw`, hosting CLAP plugins |
| `vst3` | hosting VST3 plugins too |
| `bridge` | a session's state and commands for a React screen |
| `geometry` | timeline pixel maths, for a UI written in Rust |
| **Hardware and files** | |
| `devices` | audio inputs and outputs (cpal) |
| `midi-io` | hardware MIDI inputs (midir) |
| `hardware` | both of the above |
| `files` | reading AIFF, FLAC, ALAC, MP3, AAC, Ogg Vorbis, CAF and Matroska as well as WAV; resampling. Includes one MPL-2.0 dependency |
| **Screens** | |
| `ui` | React in a native window or a plugin editor; needs [`superb setup`](docs/cli.md#superb-setup) |
| `ui-render` | the renderer alone, to a PNG |
| `ui-wasm` | the renderer on a browser canvas |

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

Apache-2.0 OR MIT, at your option. Dependencies are Apache-2.0, MIT or
ISC but one. The one MPL-2.0 dependency, the symphonia decoder, is behind
the `files` feature and used from a single source file.
