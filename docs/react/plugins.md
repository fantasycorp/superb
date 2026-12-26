# Build and Ship a Plugin

Write the sound once in Rust with `superb::dsp`, draw its editor in React
with Tailwind classes, and ship it as VST3, Audio Unit and CLAP, for
Logic, Ableton Live, Bitwig, Reaper, Cubase and any other host. `superb`
does the building, bundling, signing and checking.

## Setup, once

```sh
cargo install superb-cli
superb setup    # gets Hermes, the JavaScript engine editors run in, into ~/.superb/hermes
```

The install gives you the `superb` command (`cargo superb` does the same).
You need Rust, and [Bun](https://bun.sh) for the React editor.

On macOS `setup` downloads Hermes ready-made (7 MB), for Apple silicon and
Intel, and checks it is the expected file. Where there is no download it
builds Hermes instead, which needs Git, CMake and Ninja and takes a few
minutes; `superb setup --from-source` does that on macOS too. Either way
the Hermes a plugin carries runs on macOS 11 and later.

## A new plugin

```sh
superb plugin new "Tape Drive" --vendor "Acme Audio"
cd tape-drive
superb dev       # the editor in a window, reloaded on every save
superb dev --ableton   # try it inside Ableton Live (macOS)
superb bundle    # Tape Drive.vst3, .component and .clap in target/bundles
superb install   # copies them where hosts look, then runs auval
```

`--instrument` makes a synth instead of an effect. `--vendor` is the maker
name DAWs show and group the plugin under (and the start of its id,
`com.acmeaudio.tape_drive`); leave it out and it is "Your Company", to
change before you ship.

What it makes:

```text
tape-drive/
  Cargo.toml          cdylib + lib, superb with the export features
  src/lib.rs          the processor, its parameters and presets, export_plugin!
  examples/dev.rs     the editor in a window, with a test signal running
  ui/
    package.json      @fantasycorp/superb and the superb-editor bundler
    editor.tsx        the editor
    params.gen.ts     the parameters, written by superb from src/lib.rs
```

## The sound: `src/lib.rs`

```rust
use superb::dsp::*;

#[derive(Default)]
pub struct TapeDrive {
    gain: Smooth,
}

impl Effect for TapeDrive {
    const PARAMS: &[Param] = &[
        Param::db("Drive", 12.0).range(0.0, 36.0).id("drive"),
        Param::toggle("Hiss", false).id("hiss"),
    ];
    const PRESETS: &[Preset] = &[Preset::new("Warm", &[("drive", 8.0)])];

    fn info() -> Info {
        Info::effect("Tape Drive", "com.acme.tape-drive")
            .vendor("Acme Audio")
            .au(*b"Acme", *b"tpdr")
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        let [drive, _hiss] = p.values();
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

pub fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    superb::ui::plugin::editor(superb::editor_js!())
        .size(420, 220)
        .view(host)
}

export_plugin!(Fx<TapeDrive>, editor = editor);
```

- **Parameters** are in their own units (dB, Hz, ms). `Param::toggle`,
  `Param::choice` and `Param::int` are stepped, so hosts show switches and
  lists. `.id("drive")` gives a parameter a key that stays the same when you
  rename or reorder parameters: hosts store automation and sessions by it,
  so set one before the first release and never change it.
- **Presets** name values by key; parameters a preset leaves out keep their
  defaults. Hosts list them as factory presets.
- **`Smooth`** glides a value to its target, so a host jumping a parameter
  does not click.
- **`p.transport`** has the host's tempo, position in quarter notes, bar,
  time signature, loop and whether it is playing. **`p.midi`** has the mod
  wheel, sustain, pitch bend and every controller for an instrument.
- **`Info::au(manufacturer, subtype)`** sets the four-letter codes Logic
  knows an Audio Unit by. Pick a manufacturer code with at least one capital
  letter that nobody else uses, and keep both codes forever.
- A processor that panics goes silent instead of taking the host down with
  it; the editor says so.

## The editor: `ui/editor.tsx`

```tsx
import { createRoot, Knob, Meter, ParamControl, Presets, Text, ThemeProvider, themes, usePlugin, View } from "@fantasycorp/superb";
import { params } from "./params.gen";

function Editor() {
  const plugin = usePlugin();
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 bg-background p-3 gap-3">
        <View className="flex-row items-center justify-between">
          <Text className="text-sm font-semibold">{plugin.name}</Text>
          <Presets />
        </View>
        <View className="flex-row items-center gap-5">
          <Knob param={params.drive} />
          <ParamControl param={params.hiss} />
          <Meter className="h-28" />
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<Editor />);
```

`params.gen.ts` is written by `superb bundle` and `dev` from the
plugin's `PARAMS`, so a renamed or removed parameter is a type error in the
editor, not a knob that silently does nothing.

| | what it is |
|---|---|
| `usePlugin()` | the plugin: name, vendor, every parameter with its value and display text, presets, whether it panicked |
| `useParam(key \| name \| index \| params.x)` | one parameter with `begin`, `set`, `setNormalized`, `end`, `reset` for your own controls |
| `usePresets()` | preset names, the current one, `load(index)` |
| `<Knob param={…} />` | a knob for a parameter: drag, wheel, arrow keys; the value text is the plugin's own |
| `<ParamControl param={…} />` | the right control for a parameter: a switch, a list button or a knob |
| `<ParamControls />` | every parameter, for a first version |
| `<Presets />` | ‹ name › preset stepper |
| `<Meter />` | the plugin's output level, drawn natively at display rate |
| `<PluginError />` | nothing, until the processor panics: then a notice that it stopped |
| `<Image source frames frame />` | one frame of a filmstrip, for rendered knobs and lamps |
| `<Path d viewBox fill stroke />` | a vector shape from SVG path data |

A control drag is one gesture: `begin`, any number of `set`, `end`. Hosts
record it as one automation pass and one undo step. Host automation and
preset changes show up in the editor on their own.

A custom control:

```tsx
function Bypass() {
  const p = useParam("bypass");
  const on = p.value >= 0.5;
  return (
    <Pressable onPress={() => { p.begin(); p.set(on ? 0 : 1); p.end(); }} className={cn("size-6 rounded-full", on ? "bg-primary" : "bg-muted")} />
  );
}
```

Styling is Tailwind itself: `superb-editor` compiles the classes your
editor uses, and a `ui/tailwind.css` (your `@theme`, `@utility`) is picked
up when it's there. [Styling](styling.md) says what the native renderer
draws and which variants work.

## The dev loop

`superb dev` runs `superb-editor dev` (rebuilds `ui/dist/editor.js`
on save) and opens the editor in a window of its own with a test signal
playing through the plugin: a tone through an effect, an arpeggio through
an instrument. Each rebuild reloads the editor in place.

A change to the Rust (`src/`, `examples/`, `Cargo.toml`, `build.rs`) builds
the plugin again, writes `params.gen.ts` from its `PARAMS` and opens the
window anew, so a parameter added in Rust is in the editor's table a few
seconds after the save. A build that fails prints the error and leaves the
window as it was (on Windows it closes until the next build works). Closing
the window ends the command.

`superb dev --ableton` is for trying the plugin inside Ableton Live: it
installs a debug build into your plugin folders and opens Live. Add the
plugin to a track and open its editor; each save in `ui/` reloads it in
place. After a Rust change, quit Live and run the command again: Live keeps
the first build it loaded until it quits, so removing the plugin and adding
it again, or rescanning, is not enough.

In any other host, a debug build (`superb install --debug`) runs the editor
from `ui/dist/editor.js` on disk, where `editor_js!()` found it, instead of
the copy built in. With `bun run dev` running in `ui/`, saving reloads the
editor inside Logic or Live too. Release builds only ever use the built-in
copy, which is bytecode (see Shipping).

## Testing

`cargo test` runs the plugin's own tests, with nothing to set up beyond
`superb setup`. The plugin embeds the built editor, so in a fresh checkout
build it once first (`superb dev` and `superb bundle` do too):

```sh
(cd ui && bun install && bun run build)
cargo test
```

## Shipping

`superb bundle` builds a release, makes each format's bundle, copies
Hermes into it, signs it, then loads each bundle back through Superb's own
VST3 and CLAP hosts and plays audio through it.

A release build ships the editor as Hermes bytecode: `superb bundle`
compiles `ui/dist/editor.js` to `ui/dist/editor.hbc` with `hermesc` (from
`superb setup`), and `editor_js!()` embeds that. Nothing is parsed when
the editor opens (Drive UI's starts in about 1.5 ms instead of 50), and the
bundle carries the runtime-only Hermes, a megabyte smaller per
architecture. That Hermes cannot compile JavaScript, so an editor that
calls `eval` or `new Function` works in debug builds only. A plain
`cargo build --release` needs `editor.hbc` there too: run `superb bundle`,
or `hermesc -emit-binary -O -g1 -block-scoping -Xes6-class -out
ui/dist/editor.hbc ui/dist/editor.js`.

On macOS:

```sh
superb bundle --universal --sign "Developer ID Application: Acme Audio (TEAMID)" --notarize acme
```

- `--universal` builds for Apple silicon and Intel in one binary.
- `--sign` signs with your Developer ID and the hardened runtime. Without
  it bundles are signed ad hoc, which is enough on your own machine.
- `--notarize PROFILE` sends each bundle to Apple and staples the ticket.
  Make the profile once with
  `xcrun notarytool store-credentials acme --apple-id … --team-id …`.

`superb validate path/to/Bundle.vst3 …` runs the format's own
validator where it is installed: `pluginval` for VST3, `clap-validator` for
CLAP, `auval` for an installed Audio Unit.

Bundles are self-contained: about 15 MB with an editor (most of it Hermes),
under 1 MB without one.

## Formats

| format | hosts | built on |
|---|---|---|
| VST3 | Live, Cubase, Bitwig, Reaper, Studio One, FL Studio | macOS, Windows, Linux |
| Audio Unit (v2) | Logic, GarageBand, Live, MainStage | macOS |
| CLAP | Bitwig, Reaper, Studio One | macOS, Windows, Linux |

Not yet: AUv3 (needed for iOS and Logic on iPad), AAX (Pro Tools, which
needs Avid's SDK and signing), Windows installers.
