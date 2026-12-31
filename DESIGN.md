# Not built yet

What Superb does not do yet, and the order to build it in.

The largest gaps for someone choosing Superb today: automation in a
session, loop recording, hosting Audio Units, side chains into hosted
plugins, React editors in plugins and packed native-window apps on Windows
and Linux, and writing any file but WAV.

This is the one list. Each page under [Primitives](docs/audio/index.md)
ends with the limits of that module alone, and
[CHANGELOG.md](CHANGELOG.md) has what each release added.

Last updated: 2026-12-30.

## Build order

Each step says why it sits where it does. A step is done when it has a
flow verb with a "Made of:" line, a reference note in
`scripts/reference.py`, a page or a row in `docs/`, an example, and, on the
audio path, a no-alloc test.

| # | what | why here |
|---|---|---|
| 1 | Finish CLAP hosting | Effects and instruments work, are saved with the session and keep running across rebuilds. Their windows open too. What is left: the other host extensions a real plugin asks for, and trying third-party plugins. |
| 2 | Finish VST3 hosting | Effects, instruments and plugin windows work behind the `vst3` feature. What is left: side chains and extra buses, and trying third-party plugins on Windows and Linux. |
| 3 | Audio Units hosting | macOS only, through the system's AudioToolbox. Some plugins ship as nothing else there. Behind a feature, through the same flow. |
| 4 | Automation in the memory, with a flow | Envelopes exist as primitives, but the memory owns no lanes. Insert and plugin parameters are its targets, beside volume, pan and send level. For a plugin the pieces it stands on are in place: a `ParamChange` lands on a frame inside a block, and the plugin's gestures (`PluginChange::Touched`, `Released`) are heard for touch and latch. The order on load is fixed: the plugin's state file, then the memory's parameter values, then automation on top. A bounce's copy of a plugin must be driven by the same lanes. |
| 5 | Incremental mixer updates | A rebuild replaces the whole mixer. With plugins in it, a rebuild on every clip drag is expensive even when the instances are kept. |
| 6 | ARA 2 | A plugin reads whole clips and sends edits back. It needs the instances of step 1; it goes through CLAP first, then VST3 and AU. See [ARA2_DESIGN.md](ARA2_DESIGN.md). |
| 7 | Duplex streams, and MIDI on the audio clock | Hardware MIDI lands at block resolution, which is timing error in every MIDI recording. Input and output run as two streams on two clocks. |
| 8 | Loop recording | Builds on the recording that exists. Needs a model for recordings stacked on one range, and a word for them: TERMINOLOGY reserves "take". |
| 9 | MIDI ports per track, then Standard MIDI Files | Every connected port feeds every track today. Files are the way MIDI moves between programs. SysEx and MIDI Time Code are rarer and come last. |
| 10 | Encoders other than WAV, with dither | Bouncing to 16-bit truncates without dither. Any encoder has to pass the licence rule in CONTRIBUTING. |

Plugins come first by decision (2026-11-11). Every format goes through the
same flow: each is a `PluginInstance` with a `PluginControl`, made by
`Session::plugin_loader`.

## Everything not built

### Plugins and inserts

| item | state | notes |
|---|---|---|
| Instrument plugins on MIDI tracks | done (main buses) | A MIDI track has an instrument as its source (`track::instrument`, saved in format version 2). The built-in `Instrument::Subtractive` (`plugin::Subtractive`, eight voices) plays the track's clips and, while monitoring, its live MIDI through `plugin::InstrumentNode`. Its parameters are saved per track (`track::instrument_param`) and change live. Hosted VST3 / CLAP instruments (`Instrument::Plugin`) play the same way through `PluginInstrumentNode`, kept across rebuilds, saved per track (`plugins/<track id>.state`), parameters by plugin id; tested with the exported `Sub.vst3`. A MIDI track without an instrument keeps the `MonoSynthNode` / `ScheduledSynthNode` stand-ins. Not yet: more than the main output bus, MIDI out of the plugin. |
| Host extensions for CLAP | partial | The parameter values and gestures a plugin sends out are heard (`plugins::changes`). `params` is answered: a rescan reaches `plugins::service`, as does `request_restart`. `gui` and `timer-support` are answered. Still unanswered: `latency`, `audio-ports`, `thread-check`, `log`, and `posix-fd-support`, which plugin windows on Linux may need. |
| A parameter's value as text | not started | `ParamInfo` gives a range, not "3.2 kHz". CLAP's `value_to_text` is not called. |
| A plugin's window | done (embedded) | `plugins::create_editor` and `track::create_instrument_editor` give a `HostedEditor` to attach to a native window of the application's, for VST3 and CLAP. `plugins::service` runs a CLAP plugin's timers. Tried by hand on macOS only (2026-12-30), for CLAP with Superb's own plugins. Not yet: a plugin that can only float its own window, and a scale for windows on Windows and X11. |
| Plugins tested by hand | partial | The CLAP flow is tested against the host's in-process test plugin and a mock; no third-party CLAP plugin has been run through it. VST3: Steinberg's ADelay and AGain Sample Accurate (SDK 3.8.1, built locally) were loaded, processed, automated and round-tripped by hand on macOS (2026-12-14). |
| A plugin's latency after it changes | done, by reload | A plugin that says its latency changed (VST3 `kLatencyChanged`, CLAP `request_restart`) is reloaded from its state by `plugins::service` and the mixer rebuilt with the new latency. A reload is heavier than re-activating the same instance. |
| Plugin state held in memory | to revisit | Each plugin's state is a file of its own on disk (`plugins/<insert id>.state`), but the bytes of every plugin are also held in the memory, and in the undo history for a removed insert. Large plugins make that heavy. |
| A scan cache | not started | `plugins::scan` loads every bundle each time. |
| Live bypass for the built-in effects | not started | `insert::bypass` rebuilds the mixer without a built-in effect (a plugin is switched live). A bypass inside the node would need to keep the limiter's lookahead delay. |
| VST3 hosting | effects, instruments and windows (feature `vst3`) | `daw::primitives::plugins::vst3` hosts effects: scan, load by class id, main buses, sample-accurate parameters in plain units, note events, transport, latency, state with `setComponentState`, handover across rebuilds, no allocation in `process`. Licence reviewed 2026-11-11: MIT from SDK 3.8.0; the VST name and logo follow Steinberg's trademark rules. The interfaces come from the `vst3` crate (=0.3.0, MIT OR Apache-2.0), bindings generated from the SDK headers, rather than declared by hand (decided in docs/design/plugin-framework.md); the module may use `unsafe` and CONTRIBUTING names it. Tested with Superb's own test plugin (`tests/fixtures/vst3-test-plugin`) and by hand with the SDK's ADelay and AGain Sample Accurate. Instruments play as track sources; `restartComponent` is acted on by `plugins::service`. Not yet: side chains and extra buses, a parameter's value as text. |
| Packing a native-window app | macOS only | `superb bundle` makes a signed `.app` with Hermes inside. Windows and Linux need Hermes placed beside the program and an installer; until then, Tauri. |
| Plugin export | instruments, effects and note effects as VST3, Audio Unit v2 and CLAP (feature `plugin`) | `export_plugin!(Poly<Voice, N>)` or `export_plugin!(Fx<E>)` exports every format the crate's features enable (`plugin::vst3`, `plugin::au`, `plugin::clap`): MIDI in (notes, pitch bend, pressure, controllers, sustain), stereo out, an optional side chain, sample-accurate parameters in plain units known to hosts by stable ids, presets, host tempo and position, state, latency and tail; a processor that panics goes silent instead of taking the host down. Editors are `@fantasycorp/superb`, drawn natively by `superb::ui` (feature `ui`). `superb` (`crates/superb-cli`) scaffolds, builds, bundles (universal on macOS), signs, notarizes, installs and loads each bundle back to play it. Not yet: a React editor in a bundle on Windows or Linux (Hermes is packed into the bundle on macOS only), AUv3, AAX, Windows installers, a check in every commercial DAW. |
| Notes from a plugin in a session | not started | An exported plugin sends notes to its host (`plugin::NoteEffect`), but Superb's own hosts drop what a plugin sends, so a session refuses to load a note effect. `superb bundle` would need it too, to check them. |
| Audio Units hosting | not started | macOS only. AUv2 units load into the host's process; AUv3 units load out of process by default. Needs a module that may use `unsafe`, and a licence check of what it links before it lands. |
| ARA 2 | design only | [ARA2_DESIGN.md](ARA2_DESIGN.md). The ARA API is Apache-2.0 and has bindings for CLAP, VST3 and Audio Units. |

### Mixer and engine

| item | state | notes |
|---|---|---|
| Incremental mixer updates | not started | Clip gain, fades and mute rebuild the whole mixer; so does every undo, even of a fader, and every insert added, moved or bypassed, which resets the built-in effects' envelopes. Plugin instances are kept. |
| Pan law in the memory | not started | A pan law is set on the live strip. A rebuild carries it over, but it is not saved. |
| Multi-bus and sidechain nodes | not started | A node has one input bus and one output bus. |
| Flow for analysis | primitives only | `export::stems` reports loudness; the meters are otherwise yours to call. |

### Automation

| item | state | notes |
|---|---|---|
| Lanes owned by the session | not started | `daw::primitives::automation` has envelopes and modes; the memory stores none, per track or per clip. |
| Automation flow | not started | Add and edit points, modes, write from a moving control. |

### Tempo and time

| item | state | notes |
|---|---|---|
| Hardware MIDI on the audio clock | not started | `audio::midi::input` takes the backend's timestamps as they are. |

### MIDI

| item | state | notes |
|---|---|---|
| A port per track | not started | A track chooses a channel (`track::midi_channel`), not a port. |
| Standard MIDI Files | not started | Import and export, through the tempo map. |
| SysEx | not started | Messages are fixed-size on the audio path. |
| MIDI Time Code | not started | |

### Recording

| item | state | notes |
|---|---|---|
| Loop recording | not started | Punch in and out exist. |

### Devices

| item | state | notes |
|---|---|---|
| Duplex streams | not started | Input and output are separate streams; a recording lines them up by the device clock. |

### Files

| item | state | notes |
|---|---|---|
| Encoders other than WAV | not started | Writing is WAV only. |
| Dither | not started | `Bounce` defaults to 16-bit PCM, `Stems` to 24-bit. |

### The API itself

Found in review, not features.

| item | notes |
|---|---|
| `SendState::enabled`, `MetronomeState::enabled` | State switches are nouns (`mute`, `arm`, `bypass`); the verbs are `send::on` and `metronome::on`, the fields still say `enabled`. Renaming them touches both file formats. |
| The example `record_take` | The word is "recording". |
| `SuperbError::Message(String)` | About ten uses remain: a thread that panicked, a serialiser that failed, a plugin's own error. |

## How to build any of it

- Flows are free functions over `&mut Session`. Edits go through the undo
  history; state goes through `session::set_state` and never does.
- `prepare` may allocate, `process` never does. Until step 5, structure
  changes by building a whole mixer and swapping it in.
- Hardware and codecs stay behind features, off by default.
- Docs, example and tests land with the code. `docs/daw/<flow>.ref.md`
  is generated; every example in the Markdown is compiled by
  `cargo test --doc --features daw,plugin,hardware,files`.
