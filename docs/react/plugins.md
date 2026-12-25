# Build and Ship a Plugin

Write the sound once in Rust with `superb::dsp`, draw its editor in React
with Tailwind classes, and ship it as VST3, Audio Unit and CLAP, for
Logic, Ableton Live, Bitwig, Reaper, Cubase and any other host. `superb`
does the building, bundling, signing and checking.

## Setup, once

```sh
cargo install superb-cli
superb setup    # builds Hermes, the JavaScript engine editors run in, into ~/.superb/hermes
```

The install gives you the `superb` command (`cargo superb` does the same).
You need Rust, and [Bun](https://bun.sh) for the React editor. `setup`
needs CMake and Ninja and takes a few minutes; on macOS it builds Hermes
for both Apple silicon and Intel.

## A new plugin

```sh
superb plugin new "Tape Drive" --vendor "Acme Audio"
cd tape-drive
superb dev       # the editor in a window, reloaded on every save
superb dev --ableton   # the same, inside Ableton Live (macOS)
superb bundle    # Tape Drive.vst3, .component and .clap in target/bundles
superb install   # copies them where hosts look, then runs auval
```

`--instrument` makes a synth instead of an effect, and `--note-effect` an
arpeggiator that sends notes. `--vendor` is the maker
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

### Building a compressor or a limiter

`superb::dsp` has the parts dynamics processors are made of, the same ones
Superb's own compressor and limiter run. Use them as they are and write only
what makes yours different.

| part | what it does |
|---|---|
| `Detector` | hears how loud all the channels are together, as `Level::Peak` or `Level::Rms` |
| `GainCurve` | threshold, ratio and knee: how many dB to take off, for a compressor (`compress`) or a gate (`expand`) |
| `Ballistics` | attack and release: how fast the gain follows |
| `Lookahead` | delays the audio so the gain is down before a peak arrives; reports its latency |
| `TruePeakMeter` | hears the peaks between samples |
| `Highpass`, `Bandpass` | choose what the detector listens to: ignore the bass, or hear only an "s" |
| `DryWet` | blends the original back in, lined up with a late wet side |

The heart of a compressor, for each frame `i`:

```rust,ignore
let level = self.detector.next(planes.iter().map(|plane| plane[i]), Level::Peak, release, p.rate);
let reduction = self.gain.next(curve.compress(level), attack, release, p.rate);
let gain = db_to_linear(makeup - reduction);
planes.iter_mut().for_each(|plane| plane[i] *= gain);
```

To key it from a side chain, set `Effect::SIDECHAIN` and give the detector
the side chain's samples. `examples/plugins/compressor` is a whole plugin
made this way, and the docs of `Lookahead` have a whole limiter.

### Sending notes: an arpeggiator

A note effect takes notes and sends notes. Write a `NoteEffect` and export
it as `NoteFx<YourType>`; `Info::note_effect` names it.

| part | what it does |
|---|---|
| `HeldNotes` | the keys that are down, in the order played (`played`) and from low to high (`sorted`) |
| `StepClock` | the steps that fall in this stretch of the block, on the host's own grid while it plays, through tempo changes, seeks and loops; it runs on by itself while the host is stopped |
| `NoteGate` | plays a note for a number of frames and ends it on time, however many blocks later |
| `NoteOutput` | where the notes go: note-ons, note-offs, controllers, pitch bend and pressure, each at its frame |

```rust,ignore
impl NoteEffect for Arp {
    // Each incoming event, at its frame.
    fn event(&mut self, event: Event, _: &Params, out: &mut NoteOutput) {
        if !self.held.hear(&event) {
            out.send(event); // not a key: the mod wheel, pitch bend
        }
    }

    // The frames up to the next event.
    fn process(&mut self, frames: usize, p: &Params, out: &mut NoteOutput) {
        for step in self.clock.steps(0.25, frames, p) { // sixteenths
            let keys = self.held.sorted();
            if !keys.is_empty() {
                let note = keys[self.position % keys.len()];
                self.gate.play(step.frame, note, step.frames * 0.5, out);
                self.position += 1;
            }
        }
        self.gate.run(frames, out);
    }
}
```

No note is left hanging. `NoteOutput` keeps track of what is sounding and
always has room for its note-offs, and everything ends when the host resets
the plugin, bypasses the Audio Unit, sends "all notes off", or the plugin
panics. When the host stops, the notes sent from `process` end; those sent
from `event` wait for their key. `examples/plugins/arpeggiator` is a whole
plugin made this way.

An instrument or an effect can send notes too: implement `Processor`'s
`note_output` and `process_notes`.

Where hosts put one:

- **Audio Unit**: a MIDI effect (`aumi`), in Logic's MIDI FX slot.
- **CLAP**: a note effect, with a note input, a note output and no audio.
- **VST3** has no such category. It is listed as an instrument with a
  silent audio output, on a track of its own; send that track's MIDI to the
  instrument that should play.

### Showing gain reduction

An effect names the values its editor can show as meters, and says where
each one is after every block:

```rust,ignore
const METERS: &[&str] = &["reduction"];

fn meter(&self, _index: usize) -> f32 {
    self.gain.value()  // dB, from Ballistics
}
```

`superb` writes them into `params.gen.ts` beside the parameters, and
`<Meter>` draws one natively, with no React render per frame:

```tsx
import { meters, params } from "./params.gen";

<Meter meter={meters.reduction} max={20} from="top" className="w-3 h-36" />
```

Any number works: an envelope, an LFO, an input level. A meter shows the
value as of the plugin's last block, and rests at 0 when the host stops
running the plugin or bypasses the Audio Unit.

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
| `<Meter meter={…} max={20} from="top" />` | one of the plugin's own meters (`METERS`), such as gain reduction, as a bar from `min` to `max` |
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
an instrument or a note effect. Each rebuild reloads the editor in place.

A change to the Rust (`src/`, `examples/`, `Cargo.toml`, `build.rs`) builds
the plugin again, writes `params.gen.ts` from its `PARAMS` and opens the
window anew, so a parameter added in Rust is in the editor's table a few
seconds after the save. A build that fails prints the error and leaves the
window as it was (on Windows it closes until the next build works). Closing
the window ends the command.

`superb dev --ableton` does the same inside Ableton Live: it installs a
debug build into your plugin folders and opens Live. Add the plugin to a
track and open its editor; each save in `ui/` reloads it in place. A
change to the Rust is built and installed again by itself, but Live keeps
the build it loaded until you remove the plugin from the track and add it
again (or reopen Live): no DAW swaps a loaded plugin's code.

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
VST3 and CLAP hosts and plays audio through it. (A note effect is run, but
the notes it sends are not checked.)

A release build ships the editor as Hermes bytecode: `superb bundle`
compiles `ui/dist/editor.js` to `ui/dist/editor.hbc` with `hermesc` (built
by `superb setup`), and `editor_js!()` embeds that. Nothing is parsed when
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
needs Avid's SDK and signing), Windows installers. A Superb session does not
take the notes a plugin sends yet, so a note effect has no place in one.
