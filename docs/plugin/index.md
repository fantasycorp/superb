# Make a plugin

Write a sound once in Rust, draw its editor in React, and ship it as VST3, Audio Unit and CLAP.

| step | page |
|---|---|
| 1. Make one and run it | this page |
| 2. Write the sound: parameters, presets, effects, instruments | [Sound](sound.md) |
| 3. Draw the editor | [Editor](editor.md) |
| 4. Test, sign and give it to people | [Ship](ship.md) |

[Command line](../cli.md) has every `superb` command and option.

Everything here is in `superb::plugin` and `@fantasycorp/superb/plugin`. To
load someone else's plugin into your own DAW, you want
[`daw::plugins`](../daw/plugins.md), with an s, instead.

## Make one

Once per machine, with Rust and [Bun](https://bun.sh) installed:

```sh
cargo install superb-cli
superb setup
```

Then:

```sh
superb plugin new "Tape Drive" --vendor "Acme Audio"    # an effect
cd tape-drive
superb dev
```

Add `--instrument` for a synth that plays notes, or `--note-effect` for an
arpeggiator that sends them.

`--vendor` is the maker's name DAWs show. It also starts the plugin's id
(`com.acmeaudio.tape_drive`), which hosts save in projects, so choose it
before your first release and keep it.

## What it makes

```text
tape-drive/
  Cargo.toml          a library DAWs can load, with superb and its `plugin` feature
  src/lib.rs          the sound: parameters, presets, and one export_plugin! line
  examples/dev.rs     what superb dev runs: the editor in a window
  ui/
    package.json      @fantasycorp/superb and React
    editor.tsx        the editor
    params.gen.ts     your parameters, written for you from src/lib.rs
```

You edit `src/lib.rs` and `ui/editor.tsx`. The rest looks after itself.

## The loop

1. Run `superb dev`. The editor opens, with a test sound playing through it.
2. Save `ui/editor.tsx`: the editor reloads in place.
3. Save `src/lib.rs`: the plugin is built again and the window reopens. A
   parameter you added is now in `params.gen.ts`, ready for the editor.
4. Run `superb install` to try it in a DAW, or `superb dev --ableton` to
   keep editing the screen inside Ableton Live.

## Without a React editor

A plugin does not need one. Hosts then show their own plain controls, the
bundle is under 1 MB, and you need neither Bun nor `superb setup`.

`Cargo.toml`:

```toml
[package]
name = "tape-drive"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib", "lib"]

[dependencies]
superb = { version = "0.7", features = ["plugin"] }
```

`src/lib.rs`, the whole plugin:

```rust
use superb::plugin::*;

#[derive(Default)]
pub struct Drive {
    gain: Smooth,
}

impl Effect for Drive {
    const PARAMS: &[Param] = &[Param::db("Drive", 12.0).range(0.0, 36.0).id("drive")];

    fn info() -> Info {
        Info::effect("Tape Drive", "com.acmeaudio.tape_drive").vendor("Acme Audio")
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        let [drive] = p.values();
        let target = 10f32.powf(drive / 20.0);
        let frames = planes.first().map_or(0, |plane| plane.len());
        for i in 0..frames {
            let gain = self.gain.next(target, 20.0, p.rate);
            for plane in planes.iter_mut() {
                plane[i] = (plane[i] * gain).tanh();
            }
        }
    }
}

export_plugin!(Fx<Drive>);
```

`superb bundle` and `superb install` work on it as on any other.

## Where it runs

| | macOS | Windows | Linux |
|---|---|---|---|
| VST3 | yes | yes | yes |
| CLAP | yes | yes | yes |
| Audio Unit (v2) | yes | | |
| a React editor in the plugin | yes | not yet | not yet |

The export code is tested on all three. Whole bundles are built, loaded
and validated on macOS only, so try yours in a DAW on the others before you
rely on it. AAX (Pro Tools), AUv3 and
installers are [not built yet](../../DESIGN.md).

Whole plugins to read: [`subtractive`](../../examples/plugins/subtractive/src/lib.rs)
(a synth), [`drive`](../../examples/plugins/drive/src/lib.rs) (an effect),
[`drive-ui`](../../examples/plugins/drive-ui) (the effect with an editor),
[`compressor`](../../examples/plugins/compressor/src/lib.rs) (a bus
compressor whose editor shows its gain reduction) and
[`arpeggiator`](../../examples/plugins/arpeggiator/src/lib.rs) (a note
effect).
