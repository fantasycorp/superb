# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

Superb is now plainly two things: `superb::plugin` makes a plugin and
`superb::daw` builds a DAW. Nothing works differently, but almost every
path has a new name.

### Changed

- **The crate has four modules**, each using only the ones after it: `daw`,
  `plugin`, `ui` and `audio`. A plugin never compiles the DAW. In your
  code:

  | before | now |
  |---|---|
  | `superb::prelude::*` | `superb::daw::*` |
  | `superb::dsp` | `superb::plugin` |
  | `superb::plugin` (loading plugins) | `superb::daw::plugins` |
  | `superb::session`, `track`, `clip` and the other flows | `superb::daw::session`, ... |
  | `superb::sequence`, `state`, `bridge` | `superb::daw::sequence`, ... |
  | `superb::primitives::{session, mixer, plugins, undo, automation}` | `superb::daw::primitives::...` |
  | `superb::primitives::{TrackId, ClipId, BusId, SendId, MarkerId, InsertId}` | `superb::daw::primitives::...` |
  | the rest of `superb::primitives` | `superb::audio` |
  | `superb::ui::app` | `superb::daw::app` |
  | `superb::ui::plugin` | `superb::plugin::react` |

  Watch `superb::plugin`: the name stayed and the meaning changed. It was
  loading plugins; it is now making them.
- **No feature is on by default.** A plugin asks for `plugin` (all three
  formats; `vst3-export`, `au-export` and `clap-export` are still there one
  by one) and a DAW for `daw`, which hosts CLAP plugins. The `clap` feature
  is gone: it is part of `daw`. `vst3`, `bridge` and `geometry` turn on
  `daw` themselves.

  | before | now |
  |---|---|
  | `superb = "0.6"` | `superb = { version = "0.7", features = ["daw"] }` |
  | `default-features = false, features = ["vst3-export", "au-export", "clap-export"]` | `features = ["plugin"]` |

- **`@fantasycorp/superb` has three entries.** What both kinds of screen
  share stays at `@fantasycorp/superb`. A plugin's `createRoot`, `usePlugin`,
  `useParam`, `ParamControl`, `Presets` and `PluginError` come from
  `@fantasycorp/superb/plugin`; a DAW's `createRoot`, `Transport`,
  `Arrangement`, `Mixer`, `DeviceChain` and session hooks from
  `@fantasycorp/superb/daw`. `Knob` is a plain knob in the first and bound
  to a parameter (`<Knob param>`) in `/plugin`. `@fantasycorp/superb/browser`
  is gone: `mountBrowser` is in `/daw`.
- `superb app new` is now `superb daw new`.
- `daw::*` does not bring `std::env::temp_dir`, as the prelude did.

### Added

- CLAP plugins open their own windows inside yours. `daw::plugins::has_editor`,
  `daw::plugins::create_editor` and `track::create_instrument_editor` now work for
  CLAP as they do for VST3, and the plugin can ask for another size.
- `daw::plugins::service` gives CLAP plugins their timers and the call back they ask
  for, which many need to draw. `PluginControl::service` does it without a
  session.
- The `plugin_window` example: an installed plugin's window inside a winit one.

### Fixed

- Two different Superb plugins can have their React editors open in one DAW
  (macOS). The second VST3 or CLAP editor used to stay empty, and the second
  Audio Unit could crash the DAW. Rebuild your plugins to get the fix.
- A bypassed Audio Unit instrument is silent and leaves no note hanging. A key
  or sustain pedal let go during the bypass used to sound on after it, and the
  output buffers were left as they were, with old samples in them. Bypass
  now ends every note; a key held through it sounds again when next played.

## [0.6.0] - 2026-12-29

Plugins can send notes, show their own meters, and be built from the parts
Superb's own dynamics are made of. `superb`, `superb-cli` and
`tauri-plugin-superb` are 0.6.0, and `@fantasycorp/superb` is 0.3.0.

To update, run `cargo install superb-cli`, set `superb = "0.6"` in your
`Cargo.toml`, and run `bun add @fantasycorp/superb@^0.3.0` where your editor
or screen is. Two changes can stop Rust code from compiling: a `match` on
`dsp::Kind` needs an arm for `NoteEffect`, and a `ui::HighRate` you build
yourself needs `values`.

### Added

- Plugins that send notes. A `dsp::NoteEffect` takes notes and sends notes
  through a `NoteOutput`; `NoteFx` makes it a `Processor`, exported as a
  VST3 with an event output bus, a CLAP note effect with a note output port
  and an Audio Unit MIDI processor (`aumi`). Every note sent is ended, also
  on a reset, bypass, stop or panic. Any `Processor` can send notes through
  the new `note_output` and `process_notes`; existing ones compile as they
  are. `superb plugin new --note-effect` starts one.

- The parts an arpeggiator is made of, in `superb::dsp`: `HeldNotes`,
  `StepClock` (steps on the host's grid) and `NoteGate` (note lengths).
  `examples/plugins/arpeggiator` is a plugin made from them.

- `Event::to_midi`, and `PluginDescriptor::is_note_effect`.

- A plugin's own meters: an `Effect` (or `Processor`) names values in
  `METERS` and answers `meter(index)` after each block, `superb` writes
  them to `params.gen.ts`, and `<Meter meter={meters.reduction} max={20}
  from="top" />` draws one in the editor. Superb's own dynamics publish
  their gain reduction this way. `EditorHost::{meters, meter}` read them
  in Rust, and `ui::HighRate` has a new field, `values`, for them.

- The parts dynamics processors are made of, public in `superb::dsp` for
  writing your own compressor, limiter, gate or ducker: `Detector` (peak or
  RMS `Level`), `GainCurve` (threshold, ratio, knee), `Ballistics` (attack,
  release), `Lookahead`, `Highpass`, `Bandpass` and `DryWet`, with
  `TruePeakMeter`, `db_to_linear` and `linear_to_db` beside them. Superb's
  own dynamics are rebuilt on them. `examples/plugins/compressor` is a
  plugin made from them.

### Changed

- `dsp::Kind` has a third variant, `NoteEffect`: a `match` on it needs one
  more arm.

- Audio Units with a `Param::choice` or `Param::toggle` pass `auval`: they
  claimed to turn any value into text and did not. A choice of two is now
  a list with its names, not a checkbox.

- The limiter holds a peak's full reduction until the peak is out; it used
  to start letting go one frame early (a change of a few thousandths of a
  dB). Moving the de-esser's frequency no longer clears its filter.

### Fixed

- An Audio Unit effect or instrument keeps the parameter changes made while
  it is bypassed. It came back with the old values while the host and the
  editor showed the new ones.

## [0.5.1] - 2026-12-28

One command makes a DAW with a window, and one opens it. `superb`,
`superb-cli` and `tauri-plugin-superb` are 0.5.1; only the `superb` command
changed. `@fantasycorp/superb` stays at 0.2.0.

To get it, run `cargo install superb-cli`.

### Added

- `superb app new "My DAW"` makes an app: a DAW with a React screen, whose
  session is kept in `~/superb/My DAW`. It is ready for `superb dev` and
  `superb bundle`.
- `superb dev` opens an app, and reloads its screen when a file in `ui/`
  is saved. After a Rust change it never closes the window, which may hold
  work: close it, and the app opens again with the change.

### Changed

- `superb plugin new` refuses a name with a quote, backslash, brace or
  angle bracket, which made a crate that did not compile.

## [0.5.0] - 2026-12-27

A program with a window can be given to people: `superb bundle` packs it as
a Mac app. Loop works without choosing a range first. `superb`,
`superb-cli` and `tauri-plugin-superb` are 0.5.0; `@fantasycorp/superb`
stays at 0.2.0.

To upgrade, set `superb` to `"0.5"` in `Cargo.toml` and run
`cargo install superb-cli`. No code changes are needed.

### Added

- `superb bundle` packs a program with a window (`superb::ui::app`) as a
  macOS app: `My DAW.app`, with Hermes inside, an icon, signed and, with
  `--notarize`, notarized. Its name, id and icon go under
  `[package.metadata.superb]` in `Cargo.toml`.
- A `superb::ui::app` window has a menu bar on macOS: About, Hide, Quit,
  Minimize and Close.

### Changed

- The documentation is reorganised around what you came to do: a quick
  start with three programs, a guide to making plugins, a page for every
  `superb` command, and a page on where a React screen runs. The task index
  moved from `docs/quick-start.md` to `docs/tasks.md`.

### Fixed

- Quitting a `superb::ui::app` program on macOS closes its window, so
  `App::run` returns and the session can be saved. Quitting from the Dock
  ended the program on the spot.
- `superb --version` prints the version; it was an error.
- `transport::looping`, and the Loop button of a React screen, loop the
  whole session when no loop range is set. They did nothing before, so the
  `daw`, `react_window` and `tauri` examples played once and went silent. A
  recording still runs past the end.

## [0.4.2] - 2026-12-26

Setting up for React editors on a Mac takes seconds, and plugins with one
load on older Macs. `superb`, `superb-cli` and `tauri-plugin-superb` are
0.4.2; `@fantasycorp/superb` stays at 0.2.0.

### Fixed

- Plugins with a React editor carry a Hermes that runs on macOS 11 and
  later. `superb setup` built it for the macOS of the machine it ran on, so
  such a plugin could fail to load on an older Mac. To ship the fixed one,
  run `cargo install superb-cli`, `superb setup` and `superb bundle` again.

### Changed

- `superb setup` downloads Hermes ready-made on macOS, in seconds and
  without Git, CMake or Ninja, and checks its SHA-256. Elsewhere, or when
  the download is not there, it builds it as before; `--from-source` builds
  it on macOS too.
- `superb dev --ableton` no longer rebuilds the plugin when the Rust
  changes. Live runs the first build it loaded until it quits, so the new
  one was never picked up, and the advice to remove the plugin and add it
  again was wrong. After a Rust change, quit Live and run the command
  again. The editor still reloads inside Live on save, and `superb dev`
  still rebuilds and reopens its own window.

## [0.4.1] - 2026-12-25

A fix for plugins and apps with a React editor. `superb`, `superb-cli` and
`tauri-plugin-superb` are 0.4.1; `@fantasycorp/superb` stays at 0.2.0.

### Fixed

- `cargo test` and `cargo run` work in a plugin or app that uses the `ui`
  feature. They stopped before running anything, with "Library not loaded:
  @rpath/libhermesvm.dylib", unless the library path was set by hand.

## [0.4.0] - 2026-12-23

One React app now runs in a native window, in Tauri and in a browser, and
plugin editors ship precompiled. `superb`, `superb-cli` and the new
`tauri-plugin-superb` are 0.4.0; `@fantasycorp/superb` is 0.2.0.

Upgrading from 0.3 takes changes to code that uses:

- `clip::notes`, `clip::write` or `track::add_instrument` (Removed, below);
- the `superb-ui` crate, now the `ui` feature of `superb`. `superb-ui`
  stays at 0.3.0 and works with `superb` 0.3 only;
- `ui::plugin::editor` or `editor_resizable`, now one builder;
- `superb-editor --format`, now `--web` for an ES module.

Reinstall the CLI (`cargo install superb-cli`) and run `superb setup` once
more, for the Hermes compiler release builds use.

### Added

- `superb::sequence`, a module beside the flows for writing notes:
  `sequence::notes("C2 . Eb2+G2 - Bb1", 0.5)` returns the `MidiNote`s
  `clip::add` takes. It knows no session, and the prelude leaves it out.
- `clip::add` takes samples: a `PlanarBuffer` made in code, or what
  `export::bounce` returned (bounce in place). The session keeps them as
  `audio/<track name>.wav`, written by `session::save`. It also takes what
  `session::import_audio` returned (`&take`), without `.key`.
  `clip::Content` is the type behind it.
- `MidiNote::new(beat, length, note)`: velocity 100, channel 0. The prelude
  has `PlanarBuffer`.
- `superb dev` follows the Rust too: a change builds the plugin again,
  writes `params.gen.ts` from its `PARAMS` and opens the window anew. A
  build that fails leaves the window as it was.
- `superb::ui::app(app_js!()).title("My DAW").size(1100, 720).run(session)`:
  a session in a native window drawn by a React app. It runs the app in
  Hermes, connects it to the session through `superb::bridge`, draws the
  meters and the playhead from the audio thread every frame, reloads the
  app in a debug build when its file changes, and returns the session when
  the window closes; an `AppError` says what failed and holds the session
  (`into_session`). `app_js!()` builds `ui/dist/app.js` into the program
  (features `ui` and `bridge`). The `react_window` example is now a few
  lines over it.
- Tauri: the new `tauri-plugin-superb` crate (outside the workspace, as
  Tauri's tree carries MPL-2.0 crates) serves a session to the webview,
  and `@fantasycorp/superb` connects to it by itself. `examples/tauri` is
  a whole app.
- `@fantasycorp/superb` in a browser or a webview: the package ships
  Superb's renderer compiled to WebAssembly (`pkg/`), bundlers pick its
  browser build through the `browser` export condition, and there
  `createRoot()` draws on a canvas filling the page (or
  `createRoot({ canvas })`) and shows the session of the Tauri app it runs
  in, or the one a `Link` reaches (`createRoot({ link })`).
  `superb-editor build --web` builds such a page.
- `superb dev --ableton` (macOS): installs a debug build, opens Ableton
  Live, reloads the editor inside Live on every save in `ui/`, and builds
  and installs again when the Rust changes. `superb dev` now writes
  `params.gen.ts` from the plugin before it opens the window.
- Plugin editors ship as Hermes bytecode. `superb bundle` compiles
  `ui/dist/editor.js` to `ui/dist/editor.hbc` with `hermesc`, a release
  build's `editor_js!()` embeds it, and the bundle carries the
  runtime-only Hermes (`libhermes_lean`) instead of `libhermesvm`: the
  editor opens without parsing (Drive UI: about 1.5 ms instead of 50) and
  a universal bundle is 3 MB smaller. Debug builds and `superb dev` still
  run the JavaScript and reload it. `superb setup` builds `hermesc` and
  the runtime-only Hermes too; run it again once.
  `ui::hermes::Engine::eval_bytecode` runs bytecode, and
  `ui::Bundle` holds a `Code` (`Source` or `Bytecode`).

### Removed

- `clip::notes` and `clip::write`. Notes as text are `sequence::notes`:
  `clip::write(&mut s, bass, "C2 . G2")` becomes `clip::add(&mut s, bass,
  sequence::notes("C2 . G2", 0.5)?, TimePosition::ZERO)`.
- `track::add_instrument`: `track::add(&mut s, "Bass", TrackKind::Midi)`,
  then `track::instrument(&mut s, bass, Instrument::Subtractive)`.

### Changed

- `clip::add` is generic over `Into<clip::Content>` instead of
  `Into<ClipSource>`. Everything that converted before still does.
- `ui::plugin::editor` is a builder:
  `editor(host, editor_js!(), 420, 220)` becomes
  `editor(editor_js!()).size(420, 220).view(host)`, and
  `editor_resizable` becomes `.resizable(min, max)`.
- `createRoot()` connects the hooks to the session by itself, and
  `superb-editor` puts the timers Hermes lacks in front of every native
  bundle: an app or an editor no longer imports
  `@fantasycorp/superb/install` or calls `connect()` (both still work, and
  do nothing more). `createRoot` takes options (`canvas`, `link`, `send`);
  a function still means `send`. `superb-editor --format` is gone:
  `--web` builds an ES module for a page.
- The React renderer is part of `superb`: the `superb-ui` crate is now the
  `superb::ui` module behind three features. `ui-render` is the renderer
  alone (tree, layout, paint, input, offscreen PNG); `ui` adds the window,
  the Hermes engine and, with an export feature, the plugin editor;
  `ui-wasm` draws on an HTML canvas. A plugin crate drops its `superb-ui`
  dependency and adds `"ui"` to `superb`'s features;
  `superb_ui::plugin::editor(host, superb_ui::editor_js!(), ..)` becomes
  `superb::ui::plugin::editor(superb::editor_js!()).size(..).view(host)`.
  `superb plugin new` writes the new form. `editor_js!("dir")` names the
  folder holding `editor.js` and `editor.hbc` (`ui/dist` by default)
  rather than a file. The renderer's examples are
  `ui_offscreen`, `ui_effects`, `ui_window`, `react` and `react_window`,
  and the browser build is `superb.wasm` (`./pkg/superb.js`).

### Fixed

- `session::new` no longer fails when an earlier process with the same id
  left its scratch folder behind; it takes the next free one.
- The editor watcher `superb dev` starts (`bun run dev`) ends with it. It
  used to stay running after the window closed.
- `tsc` passes in a plugin's `ui/`: `@fantasycorp/superb` ships TypeScript
  source and now brings the `react-reconciler` types it needs.
- In the browser, React's commands (a Transport press, a fader drag) went
  nowhere: `mountBrowser` listened on `__superbCommand` while the
  components send on `__superbSend`.

## [0.3.0] - 2026-12-20

### Added

- `superb-cli` and `superb-ui` are on crates.io, released with `superb` at
  the same version. `cargo install superb-cli` installs the CLI; a plugin
  crate made by `superb plugin new` depends on `superb` and `superb-ui` at
  the CLI's own version instead of the GitHub repository
  (`--superb-path` still points it at a local checkout).

### Changed

- The two helper crates are named for what they do. `cargo-superb` is now
  `superb-cli` (`crates/superb-cli`; it still installs the `cargo superb`
  command): `cargo install superb-cli` (first `cargo uninstall
  cargo-superb` if you installed the old name). `superb-native-ui` is now
  `superb-ui` (`crates/superb-ui`), the crate that runs a plugin's React
  editor; code that named it changes `superb_native_ui::` to
  `superb_ui::`, and plugin crates change their dependency to
  `superb-ui = "0.3"`. Each has a README.
- `superb-cli` installs a `superb` command, so `superb plugin new`,
  `superb bundle` and the rest work without `cargo` in front; `cargo superb`
  still works. The docs and messages use `superb`.
- `cargo superb new` is `cargo superb plugin new`, and every plugin it makes
  has a React editor (`--ui` is gone). `--vendor` stays optional.
- `cargo superb bundle --universal` adds Rust's Intel and Apple silicon
  targets with rustup when they are missing, and for a React editor checks
  that Hermes is built for both before compiling, naming
  `cargo superb setup` when it is not. CI bundles the React example
  universal.
- `@fantasycorp/superb` 0.1.1: its README installs the CLI from crates.io
  and uses `superb plugin new`; the browser renderer loads `superb_ui.js`.

## [0.2.0] - 2026-12-19

### Added

- `cargo superb` (`crates/cargo-superb`): `new` scaffolds a plugin crate
  (effect or `--instrument`, with `--ui` a React editor), `bundle` builds
  VST3, Audio Unit and CLAP bundles (`--universal`, `--sign`, `--notarize`,
  Hermes copied into the bundle, build paths kept out of the binary) and
  loads each back to play audio through it, `install`, `validate`
  (pluginval, clap-validator, auval), `dev` (the editor in a window with a
  test signal, reloaded on save) and `setup` (builds Hermes).
- CLAP export (feature `clap-export`, `dsp::clap`) and `export_plugin!`,
  which exports every format the crate enables, plus `superb_plugin_info`
  for tools.
- Parameters: stable host ids (`Param::id`), `Param::toggle`, `choice`
  and `int` (stepped, shown as switches and lists), display and parsing in
  the parameter's unit; `Preset`s; `dsp::Smooth` for click-free changes.
- Processors get the host's transport (`Params::transport`), MIDI
  controllers, pitch bend, channel pressure and sustain
  (`Params::midi`), stereo voices (`Voice::next_stereo`), a side chain
  (`Effect::SIDECHAIN`, `process_sidechain`) and a tail length.
- Audio Units: parameters by stable id, value strings for stepped
  parameters, factory presets, host tempo and position, a side chain
  input, `Info::au` for the manufacturer and subtype codes.
- A processor that panics is caught in every format: it goes silent, the
  host keeps running and the editor shows it.
- Plugin editors: a typed protocol (`dsp::wire::PluginSnapshot`,
  `PluginCommand`), `usePlugin`, `useParam`, `usePresets`,
  `<Knob param>`, `<ParamControl>`, `<ParamControls>`, `<Presets>`;
  `params.gen.ts` written from the plugin's parameters; `editor_js!` and
  in-place reloading of the editor in debug builds, in a host too.
- `@fantasycorp/superb` as a package: React as a peer dependency, a
  `superb-editor` bundler (`build`, `dev`) that keeps one React per
  bundle, a root Bun workspace.
- The renderer draws shadows (with spread, so Tailwind's rings),
  linear gradients, transforms (rotate, scale, translate), vector paths
  (`<Path d>`) and filmstrip images (`<Image frames frame>`), natively
  and in the browser, and tells the content its window size (a `resize`
  event).
- Tailwind is the real compiler now (`tailwindcss` v4, MIT): Superb's
  hand-written class tables are gone. `superb-editor` runs Tailwind over
  each bundle and carries the CSS it makes; at runtime each element's
  classes are matched (cascade, `hover:`/`active:`/`focus:`/`disabled:`,
  breakpoints, `dark:`), CSS variables come from the active theme, and
  `calc()`, `oklch()` and `color-mix()` are evaluated into native styles.
  Arbitrary values, opacity modifiers, your own `@theme` and `@utility`
  (a `tailwind.css` beside the entry), and development warnings that say
  why a class does nothing. `@fantasycorp/superb/build` (`tailwind`,
  `withTailwind`) for other bundlers and tests; `useTw`,
  `useTailwindTheme`, `installSheet`, `themeVars`; `Theme.scheme`.
- `plugin::processor::<P>()`: a processor written with `superb::dsp`
  (`Fx<MyEffect>`, `Poly<MyVoice, N>`) goes on a track as an insert or an
  instrument, without a bundle (`PluginFormat::Processor`, stored by its
  `Info::id`).
- `At`: every flow that takes a place on the timeline (`clip::add`,
  `move_to`, `split`, `trim`, `marker::add`, `move_to`,
  `transport::seek`) also takes a bar (`At::bar(5)`), a `BeatPosition` or
  a `Bbt`, through the session's tempo map; `TempoMap::position`.
- `TextInput` edits like a native field: caret, selection, clipboard and
  IME composition, natively and in the browser.
- Accessibility: windows expose their controls through AccessKit (roles,
  labels, values, actions), and the browser renderer mirrors them in
  hidden DOM for screen readers and IME.
- The renderer follows the window's scale factor live (moving to a
  display with another scale), natively and in the browser.
- `examples/daw/ui.tsx`, the website's React DAW screen, and a React UI
  tab on the website, checked against it by `scripts/site_examples.py`.

### Changed

- Classes follow Tailwind v4: its palette (oklch; `red-500` is
  `#fb2c36`), `tracking-*` in em, `text-*` with their line heights,
  `shadow-*` with their spreads. `rounded-*` still follows the theme's
  radius.
- The example plugins build into the repository's `target/`, and
  development builds keep line numbers only (`.cargo/config.toml`):
  a fraction of the disk space.
- `superb_native_ui::Screen::resize` returns the events for the content
  (a `resize` when the size changed); the wasm `BrowserScreen::resize`
  returns them as JSON.
- `Meter`'s `track` defaults to 0, the plugin's own output in an editor.
- `plugin::params` and `track::instrument_plugin_params` leave out the
  parameters a plugin marks hidden (a VST3 instrument's MIDI controller
  mappings); `plugin::param` still sets one by id.
- `superb_native_ui::tree::Op::{Create, Style, Props}` box their style and
  props. The JSON is unchanged.
- `dsp::clap::Factory::get` is `unsafe` (it reads the host's C string).
- `examples/plugins/bundle.rs` is gone; `cargo superb bundle` replaces it.
- `scripts/hermes.sh` moved into `cargo superb setup`.

### Fixed

- Loading a CLAP plugin from disk failed for every plugin: the
  `clap_entry` symbol was read with the wrong type.

- Browser WASM + HTML `<canvas>` renderer (`superb-native-ui` `wasm` feature
  and `@fantasycorp/superb` `mountBrowser` / `@fantasycorp/superb/browser`): compiles the
  layout, hit-testing, high-rate meter/playhead, and `Canvas2dPainter` stack
  to `wasm32-unknown-unknown` via `wasm-bindgen` (`BrowserScreen`), letting
  any `@fantasycorp/superb` DAW or plugin UI mount onto a HiDPI `<canvas>` in the
  browser with zero Hermes overhead (`packages/react/demo/browser.tsx`,
  `bun run build:browser`).

- `superb::dsp`, for writing an instrument once: a `Voice` (one note,
  sample by sample) with a `const` list of `Param`s in plain units, each
  numbered by its place in the list (`Param::hz`, `Param::ms` and
  `Param::db` take a name and a default and carry the usual range, Hz on a
  log scale; `Param::new`, `range` and `with_unit` for the rest), read all
  at once with `Params::values` (`let [cutoff, release] = p.values();`);
  `Voice::info()`, which defaults to the type's name and path
  (`Info::of`), `Note`, and the
  blocks of a subtractive synth (`Saw`, band-limited; `Lowpass`, a
  resonant state-variable filter; `Adsr`, which returns `None` once
  released). `Poly<V, N>` plays `N` voices from frame-stamped `Event`s
  (notes, parameter changes) and implements `Processor`, the object-safe
  trait a host drives; `process` does not allocate. `dsp::Subtractive` is
  the built-in eight-voice synth, and `dsp::InstrumentNode` plays any
  `Processor` in the graph from a track's clip notes and live MIDI.
- Instruments as a MIDI track's source: `Instrument::{Subtractive,
  Plugin}`, `track::instrument(session, track, Option<Instrument>)` (one
  undo step; rebuilds), `Track::instrument` and
  `commands::set_track_instrument`. A track with `Instrument::Subtractive`
  plays its clips and, while monitoring, its live MIDI through the synth;
  stopping or looping releases its notes.
- Hosted plugin instruments as a MIDI track's source:
  `track::instrument(session, track, Instrument::Plugin(plugin))` loads a
  VST3 (feature `vst3`) or CLAP instrument there and then (refused if it
  cannot be loaded or does not have as many outputs as the session has
  channels), and it plays the track's clips and, while the track
  monitors, live MIDI, through `primitives::plugins::PluginInstrumentNode`
  (a `PluginNode` fed the block's notes and silence; held notes end on
  stop and at the loop end). The instance is kept across rebuilds like a
  plugin insert's. `track::instrument_plugin_params` lists its
  parameters; `track::instrument_param` and `instrument_value` take the
  plugin's parameter ids and plain units, live without a rebuild, with
  undo. Its state is saved with the session (`plugins/<track id>.state`,
  `Track::instrument_preset`, `TrackSnapshot::instrument_preset`) and the
  instrument a track had is kept in the undo step that replaces it.
  Bounces run a copy. `state::devices` shows its controls.
  `Session::instrument_plugins`, `MixerHandles::instrument_plugins`,
  `Warning::{InstrumentMissing, InstrumentStateRefused,
  InstrumentLeftOutOfBounce}`. Tested end to end with the exported
  `Sub.vst3` hosted back on a track: a clip and a live key sound, its
  Cutoff is set, undone, saved and comes back on reopen.
- `plugin::service(session)`: acts on what plugins ask their host for.
  `PluginControl::take_requests` returns `PluginRequests { reload,
  values }` for every format: VST3 `restartComponent` (reload for
  `kReloadComponent`, `kIoChanged`, `kLatencyChanged`,
  `kParamTitlesChanged`, `kParamIDMappingChanged`; values for
  `kParamValuesChanged`) and CLAP `request_restart` and the new host
  `params` extension (`rescan`). A reload saves the plugin, loads a new
  instance from that state and rebuilds; values moved by the plugin go
  into the memory as one undo step; a reload that fails leaves the plugin
  missing with `Warning::PluginReloadFailed`. Returns a `Serviced` per
  plugin that asked (`PluginAt::{Insert, Instrument}`).
- `clip::notes(text, beats)`: notes as text for a MIDI clip, one step per
  word (`"C2 . Eb2+G2 - Bb1"`: `.` rest, `-` hold, `+` chord).
- `superb::prelude`: the flow modules and the types their calls take, in
  one import.
- `superb::state` (no feature, no UI dependency): a DAW screen's state and
  commands in plain Rust, for any Rust UI. `Transport` (read model; play,
  pause, stop that rewinds when stopped, record with `devices`, tempo,
  loop, click), the arrangement in beats (`rows`, `clips` with their
  notes, `playhead`, `end`, `beats_per_bar`; `seek` to a beat and
  `move_clip` in one undo step), `devices` with `Device` and `Control`
  (range, log curve, `display` text, `set` and `set_normal` through the
  flows), `Meter` (peak with fall-off, 0..1), `Library` and `add_track`
  (the browser's items and what choosing one does) and `Selection`.
- Feature `geometry` (off by default, no dependencies):
  `superb::state::geometry`, pixel maths for Rust renderers with nothing
  drawn: `Arrangement` (beats to x, rows, clips and notes as rectangles,
  grid, ruler, playhead, `hit`, `click`), `ClipDrag` (snapped to the beat
  unless free, across tracks, one undo step), `Point`, `Rect`.
- Feature `bridge` (off by default; compiles nothing and links nothing
  when off, checked by `tests/bridge_off.rs`): `superb::bridge`, a
  session's link to a React screen. `bridge::attach(&mut Session) ->
  Bridge` opts one session in at run time (one bridge per session, no
  globals, no shared ownership); `Bridge::snapshot` and `Bridge::events`
  (a `Snapshot` at a revision, then `Changed` events: transport, tracks,
  clips, one track's devices); `Bridge::apply` takes typed `Command`s
  (transport, seek, mute/solo/arm, volume, pan, device parameters as
  begin/perform/end `Gesture`s that make one undo step, device on/off,
  move clip, undo, redo, resync); `bridge::encode` / `bridge::decode`
  (JSON); `Bridge::frame` a binary high-rate frame (playhead and every
  track's peaks, read from atomics the audio thread already writes;
  `Frame::decode` reads it). TypeScript twins of the wire types are
  generated with ts-rs (MIT) into `packages/react/generated`; a test fails
  when they drift (`SUPERB_BLESS=1` regenerates).
- `examples/daw`: the website's DAW session in one file, played through
  the default output until Enter (`cargo run --example daw --features
  devices`).
- Shortcuts the DAW example is written with: `session::new()` (a scratch
  session in the temp folder, 48 kHz, 256-frame blocks),
  `track::add_instrument(session, name, Instrument)` (a MIDI track with its
  instrument), `clip::write(session, track, text)` (`clip::notes` in
  eighth notes, placed at the start).
- `insert::value(session, insert, EffectParam)` (the running value, or
  the saved one), `InsertParams::get`, and `EffectParam::{name, range}`
  (a control's label, range and unit).
- `scripts/site_examples.py`: checks the website's programs equal the
  example files.
- Effects in the dsp kit: `dsp::Effect` (a block of audio changed in place,
  with `PARAMS` read through `Params` like a `Voice`; optional
  `activate`, `reset` and `latency`) and `dsp::Fx<E>`, the `Processor`
  over one, which applies parameter changes at their frames by splitting the
  block. `Info::effect(name, id)` and `Info::kind`; `Processor::latency`
  (0 by default). The built-in dynamics are kit effects too:
  `dsp::{Compressor, Limiter, Gate, DeEsser, Leveler}` drive the same nodes
  a track's inserts run, with the inserts' parameter names, ranges and
  defaults (the kit's gate ratio defaults to 20:1, a finite stand-in for
  the insert's hard gate), so `export_vst3!(Fx<Compressor>)` ships
  Superb's compressor as a plugin.
- `export_vst3!` exports effects: a processor whose `Info::kind` is
  `Kind::Effect` gets a stereo audio input bus instead of the event bus,
  is filed under `Fx`, processes its input in place, and reports its
  `latency` to the host. Every exported plugin implements
  `IProcessContextRequirements` (no context needed), which Steinberg's
  validator requires; `Sub`, `Drive` and the exported compressor pass
  its 47 tests (537 extensive). `examples/plugins/drive` is a 29-line saturating
  drive exported as `Drive.vst3`; `examples/plugins/bundle.rs` plays a
  tone through an effect (a chord through an instrument).
- A plugin that says it is an audio effect and not an instrument is
  refused as a track's instrument (`InvalidArgument`; add it with
  `insert::add`).
- VST3 export, feature `vst3-export` (the `vst3` crate, pinned `=0.3.0`; no
  hosting code): `export_vst3!(P)` makes a `cdylib` crate a VST3 plugin of
  any `dsp::Processor` `P` (usually `Poly<YourVoice, N>`), and
  `superb::dsp::vst3` is the wrapper it expands to: one single-component
  class (processor and controller in one object), a stereo output and a
  MIDI input bus, note on/off and sample-accurate parameter changes as
  `dsp::Event`s, parameters in the processor's own units (VST3's 0..1 mapped
  through `Param`, Hz on a log scale) with display and parsing, state as
  the parameters' values, and a class id derived from `Info::id`
  (`dsp::vst3::class_id`). `process` does not allocate.
- `examples/plugins/subtractive`: the website's plugin program as its own
  crate, and `examples/plugins/bundle.rs`
  (`cargo run --example bundle --features vst3 -- examples/plugins/subtractive`),
  which builds a plugin crate, lays it out as `Name.vst3` for the platform
  (with `Info.plist` on macOS), loads it back through Superb's VST3 host and
  plays a chord through it. The plugin is 22 lines with two parameters
  (Cutoff, Release). A test builds the plugin and hosts it: scanned
  as an instrument, notes on their frames, release, parameters in plain
  units, state round trip.
- Instrument parameters in the session: `track::instrument_params`,
  `track::instrument_param` (plain units, clamped, heard at the next block,
  a drag is one undo step) and `track::instrument_value`;
  `commands::set_track_instrument_param`, `Track::instrument_params` /
  `instrument_param` / `set_instrument_param`; `dsp::InstrumentControls`
  (an instrument's live values, read by `InstrumentNode::controls` at the
  start of each block) and `MixerHandles::instruments` /
  `MixerHandles::instrument`. Saved as `instrument_params` on a track
  (format version 2). `state::devices` shows the synth's controls.
- `docs/design/react.md`: UIs for Superb are written with `@fantasycorp/superb`
  (React over the `bridge` feature, drawn by a native renderer: baseview,
  wgpu and vello, taffy, parley, Hermes), or with any Rust UI over
  `superb::state`. The egui `ui` feature, tried during this release, was
  removed on Dec 16 before shipping.
- `crates/superb-native-ui` (not published): the renderer spike.
- `scripts/hermes.sh`: fetches the pinned `facebook/hermes` revision
  (`a16ff07`) and builds it Release into `~/.superb/hermes`. The `hermes`
  feature of `superb-native-ui` uses that location by default;
  `HERMES_SRC` and `HERMES_BUILD` still override it.
- Input in the spike window (`superb_native_ui::Screen`, `UiEvent`): the
  pointer's path is the top-most node under it and its ancestors
  (`pointerEvents="none"` and clips respected); `pointerdown`,
  `pointerup` and hover (`pointerenter`, `pointerleave`); a press
  captures the pointer, so moves and the release reach the pressed node
  wherever the pointer goes (drags), and the release says whether it ended
  inside; the wheel scrolls the innermost scroll view under the pointer
  natively; keys go to the focused node, a press focuses a focusable node
  and Tab / Shift-Tab move focus. Events go to React through
  `__superbEvents`; `requestAnimationFrame` asks the window for frames
  through the new `__superbFrame` host function, and `__superbTake` is
  UTF-8.
- The spike window draws only when something changed (a commit, a resize,
  scrolling, focus, an animation frame, the platform asking), instead of
  every time it polled: idle CPU of the release React window went from
  about 21% (39% for a debug build) to 0.4%. It also quits when its
  timer runs out (macOS: an empty event wakes NSApp after the close).
- `@fantasycorp/superb` primitives with React Native names and styles: `View`,
  `Text`, `Image` (PNG), `ScrollView`, `Pressable` (pressed, hovered
  and focused states; Enter and Space press), `TextInput` (one line,
  no selection or IME yet), and controls `Fader`, `Knob`, `Volume`,
  `Pan` and `Param`, whose drags send one bridge gesture each (begin,
  performs, end: one undo step per drag), plus `sendCommand`. Style props
  map to taffy and vello (flex, sizes and percentages, margin, padding,
  gap, absolute position, border, radius, colours, opacity, overflow) and
  text style to parley (size, weight, family, italic, line height, letter
  spacing, alignment). As in React Native, `flexShrink` defaults to 0.
  The demo shows a transport with Undo and Redo and a scrolling track list
  with mute, solo, a volume fader and a pan knob per track.
- `docs/design/showcase.md` section 8: a review of UI as headless,
  renderer-agnostic components (state, layout, hit-testing and drags from
  Superb; drawing from the application), with the DAW example rewritten on
  them and a recommendation.
- `docs/design/showcase.md`: the plan for the website's two programs (an
  Ableton-style DAW, a VST3 subtractive synth) and the re-ordered phases.
- The website (`www/`) has a DAW / Plugins toggle showing the two
  programs, which are the example files and build, with a small Rust
  highlighter in place of hand-written tokens. Toggling moves nothing: the
  taglines, install lines and programs are each stacked in one grid cell,
  sized by the larger. The type is quieter around the Radwave wordmark
  (unchanged): a light tagline, Berkeley Mono at regular weight for code,
  no bold tokens and an underline for the selected tab. Not deployed.
- VST3 effect hosting behind the new `vst3` feature (off by default),
  through the same `PluginInstance` / `PluginLoader` path as CLAP:
  `primitives::plugins::vst3::{Vst3Module, Vst3Plugin, Vst3Control,
  load_class, descriptors}`. A `.vst3` bundle is scanned
  (`scan::scan_directory`, `plugin::scan` with `VST3_PATH`), loaded by the
  session's `default_loader` by class id (32 hex digits in
  `PluginRef::id`), placed as an insert, processed with sample-accurate
  parameter changes, saved and reopened with its state (the processor's
  and the controller's; `setComponentState` after a load), and kept across
  rebuilds. Parameters are exposed and stored in the plugin's plain units
  (`normalizedParamToPlain` / `plainParamToNormalized`). `process` does
  not allocate. Bindings: the `vst3` crate, pinned `=0.3.0` (MIT OR
  Apache-2.0, generated from the VST 3 SDK headers, MIT from 3.8.0).
  Tested against Superb's own VST3 test plugin
  (`tests/fixtures/vst3-test-plugin`, built by the tests) and by hand with
  the SDK's ADelay and AGain Sample Accurate. Editors and side chains are
  not in this step (instruments and `restartComponent`: see above).
- `AudioKey` (`primitives::AudioKey`): the name audio is held under in
  `session.audio` and a clip refers to it by. Reads as a `Path`
  (`as_path`, `Display`, `Deref<Target = Path>`), converts from `&str`,
  `String`, `PathBuf` and `&Path`, and is saved as the plain path, so
  `memory.json` and recording tags are unchanged.
- `primitives::midi::Pitch` and `Velocity`: a note number and a velocity,
  checked once (`0..=127`) when made; `Pitch::MIDDLE_C`, `Pitch::A4`,
  `Velocity::MAX`.
- `primitives::plugins::PluginParamId`: a plugin parameter's id, the
  plugin's own number (`new`, `raw`, `From<u32>`).
- `DeviceId` (`primitives::io::device`, feature `devices`) and
  `MidiInputId` (`primitives::midi`, feature `midi-io`): the system's own
  stable id for an audio device or MIDI input port, listed by
  `devices::outputs`, `inputs` and `midi_inputs`, and saveable as a
  string.
- `midi::disconnect_input` (feature `midi-io`). The engine reuses the
  place of a disconnected MIDI input.

- `session::warnings` and `Warning`: what a call noticed and carried on
  past (audio that did not load on `open`, recordings a crash left
  unfinished, a state change with no state file, a plugin that did not
  load, refused its saved state or was left out of a bounce, a recording
  `record::recover` left where it was) as data the application drains.
  Every `log` call stays. The session keeps the last 64
  (`WARNINGS_KEPT`) and says how many older ones it dropped
  (`Warning::Dropped`).
- `Memory::revisions` and `Revisions`: a revision counter per area
  (`session`, `tracks`, `clips`, `markers`, `timeline`, `state`) beside
  `Memory::revision`, moved by the memory's own mutators, so undo, redo
  and state changes move the right ones.
- `Progress`: a cloneable handle a long operation reports to and any
  thread can cancel (`done`, `total`, `fraction`, `cancel`).
  `export::Bounce::progress`, `export::Stems::progress`, and a `progress`
  argument on `session::import_audio` and `plugin::scan` take one.
- `SuperbError::Cancelled`, returned by an operation whose `Progress`
  was cancelled. A cancelled bounce or import writes nothing; a cancelled
  stem set removes its folder.
- `plugins::scan::bundles` and `scan_bundle`: the plugin bundles in a
  folder, and loading one, the two halves of `scan_directory`.

- `plugin::changes`: what a plugin changed itself (a control turned in
  its own view), as `PluginChange::Touched`, `Value` and `Released`. A
  reported value goes into the memory as an edit. Underneath,
  `PluginInstance::drain_changes` and `PluginNode::take_change_receiver`;
  the CLAP host no longer drops the events a plugin sends out.
- `ParamChange::frame`: a parameter change lands on a frame inside the
  block (`ParamChange::new(id, value).at(frame)`,
  `PluginInstance::set_param_at`). The CLAP host hands its events to the
  plugin in time order.
- `Layout::plugins` and `Layout::plugin_state`: `session::save` writes
  each plugin's state to `plugins/<insert id>.state` instead of into
  `memory.json`, and `open` reads it back. State inside an older
  `memory.json` still loads.
- The `plugin` flow: `plugin::scan`, `params`, `param`, `value` and
  `missing`. A CLAP effect goes on a track with
  `insert::add(.., Effect::Plugin(..))`, is loaded once, and keeps running
  across every rebuild of the mixer; its state is saved with the session,
  a bounce runs a copy of it, and a plugin that is missing does not stop a
  session from opening. `Session::plugin_loader` is the place to add
  another format.
- `Node::carry` and `AudioGraph::adopt_from`: a node hands what it holds
  to the node of the same key in the graph that replaces it, at the swap,
  without allocating. `PluginNode::carried_as`, `adopting` and
  `latency_handle` use it.
- `PluginControl`, from `PluginInstance::control`: the main-thread side of
  a plugin that is processing, to read a parameter and save or restore
  its state. `clap::ClapControl` implements it.
- The `insert` flow: `insert::add`, `remove`, `move_to`, `param`, `bypass`
  and `reduction` put the built-in dynamics (`Effect::Compressor`,
  `Limiter`, `Gate`, `DeEsser`, `Leveler`) on a track, a bus or the master.
  Stored inserts are built into the mixer on every rebuild, the master can
  carry inserts, and a parameter change is heard without a rebuild.
- `SuperbError` says what went wrong: `Io` (with the path and the
  operating system's error kind), `Format`, `DeviceNotFound`, `Device`,
  `MissingAudio`, `InvalidState` and `Unsupported`.

- `@fantasycorp/superb` DAW and plugin components (step 6 of
  `docs/design/react.md`): `Transport` (`Play`, `Stop`, `Loop`, optional
  `Record`, `Tempo` dragged vertically, half a BPM per point or a tenth
  with Shift, as one gesture, `Clock` with the bar.beat.tick position and
  the meter, Undo and Redo), `TrackList` / `TrackHeader` (colour, name,
  `Mute`, `Solo`, optional `Arm`, a horizontal meter; a press selects the
  track), `Mixer` / `MixerStrip` (name, pan knob, vertical volume fader
  beside a meter, the dB value, M and S), `Arrangement` (a `ScrollView`
  with the `Ruler`, the beat grid, clips with their notes, and the
  playhead; a press on the ruler seeks to the nearest beat, a clip drag
  shows a preview and sends one `moveClip` on release, snapped to beats
  unless Alt is held, and a press on a lane selects), and plugin panels
  `DeviceChain`, `DevicePanel` and `Control` (a knob per control, on a log
  scale for log controls such as Hz, one parameter gesture per drag; an
  On/Off bypass switch for inserts; an optional meter). Hooks:
  `useSnapshot`, `useTransport`, `useTracks`, `useTrack`, `useDevices`,
  `useSelection` / `select`, and `connect()` to take the bridge's snapshot
  and events. `geometry` mirrors `superb::state::geometry` on the React
  side (lanes, beats to pixels, clip rectangles and notes, hit testing,
  `ClipDrag`). `Meter` and `Playhead` are native nodes the renderer draws
  from the bridge's high-rate frame, so meters and the playhead move
  without re-rendering React. The demo (`examples/react_window`) shows the
  transport, the arrangement, the mixer and the selected track's devices.
  `src/install.ts` must be the first import of a Hermes bundle (it
  installs timers before React's scheduler loads). `Root.unmount()`.
- The native renderer (`superb-native-ui`) has `meter` and `playhead`
  nodes. A meter draws a track's left and right peaks on a -60 to +6 dB
  scale (green, yellow from -12 dB, red from -3 dB) with peak hold that
  falls 24 dB a second; the playhead is a 2 px line. The host hands the
  window `HighRate` frames (playing, beats, meters); a frame redraws only
  when a meter or the playhead on screen moved at least a quarter of a
  point.
- Hermes compiles a bundle up front (`ForceEagerCompilation`): with block
  scoping on, lazily compiling a function of the larger step 6 bundle
  crashed in `JSParserImpl::parseLazyFunction`.

- Tailwind `className` utilities and shadcn-extended theming in
  `@fantasycorp/superb`: `Theme` / `ThemeProvider` / `useTheme` with shadcn/ui's
  semantic tokens plus audio tokens (`meterLow`, `meterMid`, `meterHigh`,
  `meterBackground`, `playhead`, `tracks`, `fontSans`, `fontMono`) and
  built-in `themes.dark` and `themes.hardware` presets; cached `tw()`
  resolver with `cn()`, `cva()`, opacity modifiers, arbitrary values and
  `hover:` / `active:` / `focus:` variants wired onto every primitive and
  DAW/plugin component; headless hooks `useDrag`, `useTempoDrag` and
  `useClipDrag`. The native renderer (`superb-native-ui`) now supports
  per-side border widths/colours and custom `meterColors` on `meter` nodes.
  The Hermes demo switches live between the `hardware` and `dark` themes in
  49 lines.

- `@fantasycorp/superb` documentation in `docs/react/` (overview & quick start,
  shadcn theming & token tables, Tailwind utility reference, components
  reference, and hooks/gestures guide), `packages/react/README.md`,
  top-level `README.md` links, and Fumadocs site integration
  (`docs/scripts/sync-docs.mjs`, `docs/lib/agent-pages.ts`).

- VST3 plugin editors (`IPlugView`) for exported `superb::dsp` plugins:
  `superb::dsp::vst3::{EditorHost, EditorView, EditorFactory, ParentWindow,
  factory_with_editor}`, `export_vst3!(MyPlugin, editor = my_editor)`,
  lock-free stereo output peak metering, bidirectional parameter sync
  (`beginEdit` / `performEdit` / `endEdit` + host automation -> UI),
  `superb-native-ui` `vst3` feature (`superb_native_ui::plugin::{editor,
  editor_resizable, ReactEditor, snapshot_json}` + `window::embed`),
  `usePlugin` / `usePluginParam` hooks in `@fantasycorp/superb`, Hermes dylib
  bundling in `examples/plugins/bundle.rs`, and the `examples/plugins/drive-ui`
  VST3 plugin with an embedded 20-line React editor.

- macOS Audio Unit v2 (`au-export`) plugin export and AU CocoaUI
  (`kAudioUnitProperty_CocoaUI`) editor embedding: shared format-agnostic
  `superb::dsp::editor::{EditorHost, EditorView, EditorFactory, ParentWindow}`,
  `superb::dsp::au` (`AudioComponentPlugInInterface` for `aufx` effects and
  `aumu` MIDI instruments, parameters, `ClassInfo` state save/restore,
  `PresentPreset`, property & render-notify callbacks, lock-free stereo peak
  metering, dynamic Objective-C `AUCocoaUIBase` / `NSView` wrapper, and
  `export_au!`), `superb-native-ui` `au` feature, `.component` bundle
  packaging in `examples/plugins/bundle.rs`, and dual VST3 + AU export in
  `examples/plugins/drive-ui` (passes Apple `auval`).

### Fixed

- Undo and redo while no audio device drives the engine (a headless
  program, or before the output is opened) restored the session's saved
  values but left the mixer built earlier at the values from before, so a
  live instrument or effect parameter still read, and sounded, as it was
  after the undo (the React Cutoff knob stayed where it was dragged).
  Undo and redo now copy the memory's strip volume and pan, send levels,
  click level, and built-in instrument and effect parameters to the live
  controls when the rebuild is deferred; plugin parameters are still sent
  by the deferred rebuild.

### Changed

- VST3: a parameter set while the plugin is inactive is in the state
  saved before its first block. `save_state` hands the queued changes to
  the processor first with a block of no samples (the VST3 way to flush
  parameters) and leaves the plugin inactive again; before, the
  processor's part of the state held the old value.
- A MIDI track whose plugin instrument is missing is silent rather than
  played by the sine stand-in.
- The CLAP host answers `get_extension` for `params` (`rescan` is
  recorded; `clear` and `request_flush` need nothing).
- The minimum Rust version is 1.95 (was 1.86).
- `commands::set_track_instrument` takes the parameters the instrument
  starts from, and its value is `commands::InstrumentSetting` (instrument
  parameters and a plugin instrument's saved state), so undoing a change
  of instrument brings back the old one as it was. `track::instrument`
  with the instrument the track already has changes nothing (no undo
  step); another instrument starts from its defaults.
- The website (`www/`) builds and lints with TypeScript 7: `tsc` is
  TypeScript 7.0 (`@typescript/native`, aliased from `typescript@7`) and
  `types:check` runs it; the `typescript` package is TypeScript 6.0 for the
  tools that need its API (typescript-eslint, Next's build), as the
  TypeScript 7.0 release notes recommend until 7.1 ships an API. `bun run
  lint` passes again.
- Session files are format version 2 (`FORMAT_VERSION`): a track may carry
  an `instrument`. Version 1 files load unchanged; an older Superb refuses a
  version 2 file with "newer than supported".
- `primitives::plugins::vst3` is a module directory; without the `vst3`
  feature it is the same stub as before (`AVAILABLE == false`, the same
  `unsupported()` message). With it, `AVAILABLE` is `true` and `load`
  loads a bundle's first effect class.
- `plugin::scan` also lists VST3 plugins when the `vst3` feature is on;
  `scan::bundles` / `scan_directory` accept `PluginFormat::Vst3` then.
- `ClipSource::Audio { path: PathBuf, .. }` is `ClipSource::Audio { key:
  AudioKey, .. }`; it is still saved as `"path"`. `Imported::key`,
  `record::unfinished`, `Recording::files`, `SuperbError::MissingAudio`
  and the `Warning` variants that name audio carry `AudioKey`s.
  `AudioCache::insert` takes `impl Into<AudioKey>`; `get` still takes a
  `&Path` (an `&AudioKey` is one).
- `midi::play_note(session, channel: u8, note: u8, velocity: u8)` is
  `play_note(session, MidiChannel, Pitch, Velocity)`, and
  `release_note` takes `(MidiChannel, Pitch)`. Out-of-range values are
  refused by the constructors, not by the verbs.
- `plugin::param` and `plugin::value` take a `PluginParamId`;
  `ParamInfo::id`, `ParamChange::id` and the ids in `PluginChange` are
  `PluginParamId`s (`ParamChange::new` still takes a `u32`). The
  `PluginInstance` methods and the stored `Insert` values keep the raw
  `u32`.
- `devices::output` and `devices::input` take `Option<&DeviceId>` instead
  of a device name, and `record::Source::Device` holds an
  `Option<DeviceId>`. `OutputConfig::device_name` and
  `InputConfig::device_name` are `device: Option<DeviceId>`, and
  `DeviceInfo` has an `id`. An id that is not there is
  `SuperbError::DeviceNotFound`.
- `midi::connect_input` takes a `&MidiInputId` instead of a port index,
  and refuses a port already connected. `MidiPortInfo::index` is
  `MidiPortInfo::id`, `MidiInputBridge::connect` takes a `&MidiInputId`
  (an unknown one is `DeviceNotFound`, was `NotFound`), and
  `MidiInputBridge::id` says which port it holds.

- `session::import_audio(session, file)` is
  `import_audio(session, file, progress)`; pass `None` for the old
  behaviour.
- `plugin::scan()` is `plugin::scan(progress) -> Result<Vec<_>>`; pass
  `None` and add `?`. It fails only when cancelled.
- `export::Bounce` and `export::Stems` have a `progress` field; a struct
  literal without `..Default::default()` needs `progress: None`.
- `export::bounce` writes its file through a temporary file renamed over
  `path`, and `export::stems` its `manifest.json`; `session::import_audio`
  and `session::save` write audio into the folder the same way.
- `session::open` no longer loads the same missing audio file once per
  clip that refers to it.

- `session::create` refuses a folder that already holds a `memory.json`: it returns a `SuperbError::Io` of kind `AlreadyExists` before making or writing anything, instead of replacing the saved session with an empty one. Open it with `session::open` or choose another folder.
- `session::save` writes `memory.json` and each plugin's state file whole through a temporary file in the same folder (synced, then renamed over the target), so a crash mid-save leaves the last good file. `Memory::save` and `Memory::save_state` do the same.
- `session::set_tempo` is `session::tempo`; `session::set_loop` is
  `session::loop_range`.
- `send::enable` is `send::on`; `metronome::enable` is `metronome::on`.
- `TrackSend::pre_fader: bool` is `TrackSend::tap: SendTap`, the builder
  is `.tap(SendTap::PreFader)`, and `set_send_pre_fader` is `set_send_tap`.
  Session files are unchanged.
- `Insert::plugin: PluginRef` is `Insert::effect: Effect`. Session files
  written before still load.
- `PluginNode::instance`, `instance_mut` and `into_instance` return an
  `Option`: a node may be waiting for its instance, or have handed it on.
- Bypassing a plugin insert no longer rebuilds the mixer, and
  `insert::add` refuses a plugin that cannot be loaded.
- An insert's bypass is state: saved in the state file, not in
  `memory.json`, and not an undo step.
- Errors that were `SuperbError::Message` are now the variant that fits;
  code matching on `Message` has to match the new one.
- `src/record.rs` is the folder `src/record/`; `mixer/console.rs` is
  `mixer/routing.rs`. No public path changed.

### Removed

- The undoable commands for state: `set_track_mute`, `set_track_solo`,
  `set_track_arm`, `set_track_monitor`, `set_clip_mute`, `set_send_enabled`
  and `set_insert_bypass`, with their coalesce keys. State is set on the
  object's `state` and never enters the undo history.

## [0.1.1] - 2026-11-11

The first published release.

### Added

- Tempo ramps through the flows: `session::tempo_change` takes
  `TempoChange::Step(bpm)` or `TempoChange::Ramp(bpm)`, and a ramp can
  begin at beat zero. The click and MIDI clips follow.

### Fixed

- A device output that fails to open no longer loses the engine:
  `AudioThread::run_on_device` hands the audio thread back with the error,
  and `devices::output` keeps it in the session.
- The saved playhead is no longer overwritten by a state change made
  before the engine has applied a seek: `EngineHandle::position` reports a
  pending seek's target.
- A pan law set on a live strip survives a rebuild of the mixer.
- The README quick start asserted a peak the session does not reach.
- A CLAP host test that created plugin instances outside the tests'
  shared lock made `cargo test` fail intermittently.

### Changed

- `session::tempo_change` takes `Option<TempoChange>` where it took
  `Option<f64>`: `Some(120.0)` becomes `Some(TempoChange::Step(120.0))`.
- `session::set_tempo` keeps a ramp that begins at the start.
- `AudioThread::run_on_device` returns
  `Result<LiveOutput, (Box<AudioThread>, SuperbError)>`.
- Every Rust example in the Markdown is a whole program, compiled by
  `cargo test --doc --features hardware,files`.
- `/llms.txt` and `/llms-full.txt` carry the flow pages and every example
  program in full.
- [DESIGN.md](DESIGN.md) is the one list of remaining work.
- The documentation site uses bun, like `www/`.

### Added

- **Test tone**: `PlanarBuffer::sine` makes one channel of a sine at a frequency and level, audio for a session without a file
- **Core Architecture**: Two-tier design with flows (high-level API) and primitives (engine)
- **Session Management**: Create, open, save sessions with JSON persistence and undo history
- **Tracks**: Audio, MIDI, and bus tracks with volume, pan, mute, solo, arm, monitor, input, and MIDI channel
- **Clips**: Audio and MIDI clips with add, move, split, trim, gain, fade_in, fade_out, mute, archive, restore
- **Transport**: Play, stop, seek, rewind, loop support with sample-accurate timing
- **Mixer**: Real-time-safe mixer with tracks, buses, sends, insert chains, pan laws, and peak meters
- **MIDI**: Software and hardware MIDI input with note playback and message routing
- **Recording**: Audio and MIDI recording with punch in/out, streaming to disk, crash recovery
- **Metronome**: Click track with configurable level and count-in bars
- **Export**: Bounce to WAV with resampling, stem sets with loudness analysis
- **Devices**: Audio device enumeration and streaming through cpal, MIDI input through midir
- **Plugin Hosting**: CLAP plugin hosting (VST3 is a stub)
- **Automation**: Envelopes with read/touch/latch/write modes (primitives only)
- **Analysis**: True peak, RMS, LUFS loudness meters, silence detection, recording alignment (primitives only)
- **Dynamics**: Compressor, limiter, gate, de-esser, and leveler as graph nodes (primitives only)
- **File Support**: WAV import/export, comprehensive audio format decoding via symphonia (feature `files`)
- **Real-time Safety**: Zero heap allocation in audio thread proven by `CountingAllocator` tests

### Technical Highlights

- Real-time-safe processing with `prepare`/`process` contract
- Wait-free SPSC queues for thread communication
- Atomic parameter handles for glitch-free parameter changes
- Live graph swapping for structural changes without audio dropouts
- Sample-accurate timing with `TimePosition` and `TimeDuration`
- Musical time with `BeatPosition` and tempo map support
- GPL-free: dual-licensed Apache-2.0 OR MIT
