# Examples

Whole programs to run and copy. The comments explain the Rust and the DAW idea side by side.

From a copy of the repository:

```sh
git clone https://github.com/fantasycorp/superb
cd superb
cargo run --example new_session
```

They run without a sound card unless the *run* column names a feature
such as `devices`.

| looking for | go to |
|---|---|
| a small DAW, a plugin, a React app | [Whole apps and plugins](#whole-apps-and-plugins) |
| one job, such as recording or bouncing | [Flows](#flows) |
| the engine on its own | [Primitives](#primitives) |

## Whole apps and plugins

| example | uses | shows | run |
|---|---|---|---|
| [`daw`](daw/main.rs) | `prelude`, `sequence` | the DAW on the website: two synth tracks, clips written as notes, a compressor, looped through the sound card until you press Enter | `cargo run --example daw --features devices` |
| [`daw/ui.tsx`](daw/ui.tsx) | `@fantasycorp/superb` | the React screen on the website: transport, timeline, mixer, devices, a theme switch | copy it into [your app](../docs/react/run.md) |
| [`react_window`](ui/react_window.rs) | `superb::ui::app` | a DAW in a native window | `cd packages/react && bun install && bun run bundle:hermes`, then `cargo run --example react_window --features ui,bridge,devices,geometry` |
| [`tauri`](tauri/src/main.rs) | `tauri-plugin-superb` | the same DAW in a Tauri app | `cd examples/tauri/ui && bun install && bun run build`, then `cd .. && cargo run` |
| [`plugins/subtractive`](plugins/subtractive/src/lib.rs) | `dsp::Voice`, `export_plugin!` | the synth on the website, as VST3, Audio Unit and CLAP | `superb install examples/plugins/subtractive` |
| [`plugins/drive`](plugins/drive/src/lib.rs) | `dsp::Effect`, presets | a drive effect with no editor | `superb install examples/plugins/drive` |
| [`plugins/drive-ui`](plugins/drive-ui) | `superb::ui`, `@fantasycorp/superb` | the drive with a React editor: knobs, presets, a meter | `superb dev examples/plugins/drive-ui` |
| [`plugins/compressor`](plugins/compressor/src/lib.rs) | `dsp::Detector`, `GainCurve`, `Ballistics`, `Effect::METERS` | a bus compressor made from the dynamics parts, with a side chain and a React editor that shows its gain reduction | `superb dev examples/plugins/compressor` |
| [`plugins/arpeggiator`](plugins/arpeggiator/src/lib.rs) | `dsp::NoteEffect`, `HeldNotes`, `StepClock`, `NoteGate` | an arpeggiator that sends its notes to the DAW, on the song's grid, with no editor | `superb install examples/plugins/arpeggiator` |

`superb` is the [command line](../docs/cli.md): `cargo install superb-cli`,
then `superb setup`. `react_window` needs `superb setup` too.

## Flows

One per flow module, in the order you would use them to make a session.

| example | flow | shows | run |
|---|---|---|---|
| `new_session` | `session`, `track`, `clip` | tracks, an audio clip from memory, a MIDI clip, tempo, marker, undo/redo, save and open | `cargo run --example new_session` |
| `play_session` | `transport` | start, offline blocks, playhead, seek, loop, stop, rewind; device output with `devices` | `cargo run --example play_session` |
| `mix_session` | `track`, `send` | a volume drag as one undo step, pan, mute, solo, a bus with sends, routing, meters | `cargo run --example mix_session` |
| `insert_chain` | `insert` | a compressor on a track, parameters heard at once, the gain-reduction meter, bypass, a limiter on the master, undo, save and open | `cargo run --example insert_chain` |
| `plugin_insert` | `plugin` | scan for CLAP plugins, put one on a track, list and set its parameters, a rebuild that keeps it running, its state saved and reopened | `cargo run --example plugin_insert` |
| `plugin_window` | `plugin` | an installed plugin's own window inside yours, with winit: attach, resize, its timer, and what it reports when a knob is turned; heard with `devices` | `cargo run --example plugin_window` |
| `midi_keys` | `midi` | a monitoring MIDI track, notes and a chord, release, any message; ports with `midi-io` | `cargo run --example midi_keys` |
| `metronome_count_in` | `metronome` | the click while playing, a one-bar count-in before a recording, the clip starting at the punch-in | `cargo run --example metronome_count_in` |
| `record_take` | `record` | arm, punch in, a recording from a synthetic microphone, clips, undo; a real input with `devices` | `cargo run --example record_take` |
| `export_session` | `export` | bounce the session and a range; resample with `files` | `cargo run --example export_session` |
| `bounce_stems` | `export`, `session` | where files go (`Root`, `Layout`), a bounce into `bounces/`, a stem set with its manifest | `cargo run --example bounce_stems` |
| `session_steps` | `session::steps` | build the mixer from a `Memory` by hand (strips, a bus, a send, the live controls) and render it through an offline engine | `cargo run --example session_steps` |
| `list_devices` | `devices` | audio devices with the default marked; MIDI ports with `midi-io` | `cargo run --example list_devices --features devices` |

## Primitives

| example | primitive | shows | run |
|---|---|---|---|
| `sine_through_graph` | `graph`, `mixer`, `io` | sine → mixer → WAV with a looping transport | `cargo run --example sine_through_graph` |
| `automation_gain_ramp` | `automation` | sample-accurate envelope into an `AtomicF32` | `cargo run --example automation_gain_ramp` |
| `live_graph_edit` | `graph::live` | swap graphs while a block loop keeps running | `cargo run --example live_graph_edit` |
| `transport_tempo_map` | `transport` | tempo and meter changes, bars/beats, loop segments | `cargo run --example transport_tempo_map` |
| `realtime_queue` | `realtime` | SPSC queue and atomics between a UI and an audio thread | `cargo run --example realtime_queue` |
| `midi_route` | `midi`, `graph` | MIDI edges and a sample-accurate queued note | `cargo run --example midi_route` |
| `midi_monitor` | `midi::input` | print hardware MIDI for ten seconds | `cargo run --example midi_monitor --features midi-io` |
| `play_sine_device` | `io::device` | a sine on the default output device, with load stats | `cargo run --example play_sine_device --features devices` |
| `decode_bounce` | `io::files` | bounce → decode → resample → export | `cargo run --example decode_bounce --features files` |
| `session_undo` | `session`, `undo` | undoable edits to a `Memory`, JSON save and load | `cargo run --example session_undo` |
| `clap_host_scan` | `plugins::clap` | scan and instantiate a CLAP plugin, render offline | `cargo run --example clap_host_scan -- [dir ...] [--id …]` |
| `measure_loudness` | `analysis` | peak, RMS and true peak; LUFS momentary, short-term, integrated; normalising to -16 LUFS; lining two recordings up; finding silence | `cargo run --example measure_loudness` |

## The renderer

| example | shows | run |
|---|---|---|
| [`ui_offscreen`](ui/offscreen.rs) | a screen drawn to a PNG | `cargo run --example ui_offscreen --features ui-render` |
| [`ui_effects`](ui/effects.rs) | gradients, shadows and transforms, to a PNG | `cargo run --example ui_effects --features ui-render` |
| [`ui_window`](ui/window.rs) | a window drawn from Rust, with no React | `cargo run --example ui_window --features ui` |
| [`react`](ui/react.rs) | a React screen drawn to a PNG | `cargo run --example react --features ui,bridge,devices,geometry` |
