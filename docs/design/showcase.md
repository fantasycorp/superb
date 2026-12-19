# Showcase: a DAW and a plugin, each in one screen of code

Status: **plan, partly built.** Written Dec 15, 2026 against `101529d` (VST3
effect hosting). It re-plans [plugin-framework.md](plugin-framework.md) around
two programs Joe wants on the website, one per toggle: an Ableton-style DAW
built with Superb, and a VST3 subtractive synth built with Superb, each as
short as it can be. Nobody uses the SDK yet, so the API changes to fit them.
**(guess)** marks estimates. Sizes as in the framework doc: **S** up to 3
days, **M** about a week, **L** two to three weeks.

## 1. The two programs (the target API)

These are the whole files. Every name below that does not exist today is in
section 2. The website shows these exact texts, and section 4 keeps them in
step with the files.

### 1.1 DAW: `examples/daw/main.rs`

```rust
//! A DAW's session in a few lines: two synth tracks, clips written as
//! notes, a compressor, the sound card, and play. Put any screen on top:
//! @fantasycorp/superb through superb::bridge, or a Rust UI over superb::state.
//!
//! cargo run --example daw --features devices

use superb::prelude::*;

fn main() -> Result<()> {
    let mut set = session::new()?;
    let bass = track::add_instrument(&mut set, "Bass", Instrument::Subtractive)?;
    clip::write(&mut set, bass, "C2 . C2 Eb2 . G2 . Bb1")?; // a MIDI clip the synth plays
    insert::add(&mut set, bass, Effect::Compressor)?;
    let keys = track::add_instrument(&mut set, "Keys", Instrument::Subtractive)?;
    clip::write(&mut set, keys, "C4+Eb4+G4 - - - Bb3+D4+F4 - - -")?;
    devices::output(&mut set, None)?; // the default sound card

    transport::looping(&mut set, true)?;
    transport::start(&mut set)?;
    println!("Playing. Press Enter to stop.");
    let _ = std::io::stdin().read_line(&mut String::new());
    transport::stop(&mut set)
}
```

23 lines, 15 of code. **Dec 16: egui removed.** The DAW program is
the SDK alone: a session (tracks, an instrument on each, a MIDI clip the
synth plays, an insert, the sound card), then play until Enter. Screens
are built with `@fantasycorp/superb` over `superb::bridge`
([react.md](react.md)), or with any Rust UI over `superb::state`; the egui
`ui` feature, its atoms and the window version of this program are
archived outside the repository (`~/superb-egui-archive`). `session::new` is a scratch session in the temp
folder at 48 kHz; `track::add_instrument` is `track::add` plus
`track::instrument`; `clip::write` is `clip::notes` in eighth notes plus
`clip::add` at zero: the notes become a MIDI clip on the track, which the
track's instrument plays.

### 1.2 Plugin: `examples/plugins/subtractive/src/lib.rs`

```rust
//! A subtractive synth as a VST3 plugin: saw -> low-pass filter -> amp
//! envelope, eight voices, played over MIDI. To make Sub.vst3:
//!
//! cargo run --example bundle --features vst3 -- examples/plugins/subtractive

use superb::dsp::*;

#[derive(Default)]
struct Sub { osc: Saw, filter: Lowpass, amp: Adsr }

impl Voice for Sub {
    const PARAMS: &[Param] = &[Param::hz("Cutoff", 1_200.0), Param::ms("Release", 250.0)];

    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
        let [cutoff, release] = p.values();
        let saw = self.osc.next(note.hz, p.rate);
        let amp = self.amp.next(note.held, 5.0, 0.0, 1.0, release, p.rate)?;
        Some(self.filter.next(saw, cutoff, 0.3, p.rate) * amp * note.velocity)
    }
}

export_vst3!(Poly<Sub, 8>);
```

22 lines, 13 of code. A plugin author writes one **voice**; `Poly<V, N>`
is the polyphony (voice allocation, note on/off, stealing, mixing to stereo),
and `export_vst3!` makes it a VST3 instrument whose parameters are the two
`Param`s in plain units (Decision 5). A voice returns `None` when it has
finished (here, when the envelope has released), which frees it. The same
`Poly<Sub, 8>` is also what `Instrument::Subtractive` plays in the DAW: one
processor, built in or exported (the framework doc's JUCE goal).

### 1.3 Why this shape

- **Free functions over `&mut Session`** stay the DAW's API: no new object
  model, and every `ui` panel is built from the same verbs, so a reader can
  open `ui::arrangement` and see `clip::move_to` behind a drag.
- **Voice, not Processor, is the first thing a plugin author meets.** The
  framework doc's `Processor` (3.2) stays the layer underneath, and
  `Poly<V, N>` implements it. Effects get the same treatment later with a
  per-sample or per-block `Effect` trait (phase 7 below).
- **Parameters are a `const` list**, numbered by place, so
  `let [cutoff, release] = p.values()` is an array copy with no strings and
  no lookups on the audio thread, and the place is the VST3 `ParamID`
  (append new parameters; never reorder). The plugin's name and id default
  to the type's (`Info::of`: "Sub", "sub::Sub"); override `Voice::info` to
  pin them.
- **No proc macros.** `export_vst3!` is a `macro_rules!` macro, so no
  extra crate is needed for the first version.

## 2. SDK changes that make the code real

| change | where | for |
|---|---|---|
| `superb::prelude`: the flow modules, `Result`, `SampleRate`, `TimePosition`, `TrackKind`, `Effect`, `Instrument`, `MidiNote`, `std::env::temp_dir`, and `ui` with that feature | `src/prelude.rs` | DAW |
| `clip::notes(text, beats) -> Result<Vec<MidiNote>>`: a note string to notes. Names (`C2`, `Eb4`, `F#3`), `+` for a chord, `.` for a rest, `-` to hold; each step is `beats` long | `src/clip.rs` | DAW |
| `Instrument { Subtractive, Plugin(PluginRef) }` (closed like `Effect`), `Track::instrument`, `track::instrument(session, track, Instrument)`, `TrackSnapshot::instrument` (`#[serde(default)]`) | `primitives/session/{track,snapshot}.rs`, `src/track.rs` | DAW |
| **Session format v1 → v2**: `FORMAT_VERSION = 2`; version 1 files load (no instrument: a MIDI track keeps today's built-in synth); version 3 is refused | `snapshot.rs` | DAW, step 2 |
| `build_mixer` gives a MIDI track with an instrument that instrument instead of `ScheduledSynthNode` / `MonoSynthNode`: a `VoiceNode<Poly<…>>` for a built-in, a `PluginNode` for a hosted VST3 or CLAP instrument, fed by the clip's notes and the live MIDI edge | `session/steps.rs`, `session/plugins.rs` | DAW, step 2 |
| Hosted instruments: drop the "inputs must equal the track's channels" refusal for a track source; the VST3 host activates no audio input for an instrument | `session/plugins.rs`, `plugins/vst3/instance.rs` | step 2 |
| **The pump**: `plugin::service(&mut Session)`, called on the UI tick (`ui::window` calls it). Drains each live plugin's requests (VST3 `restartComponent`, CLAP requests) and turns latency / parameter / reload changes into a mixer rebuild that carries the instance, and the rest into `Warning`s | `src/plugin.rs` | step 2 |
| `superb::dsp`: `Param`, `Params` (`Index<Param>`, `rate`), `Info`, `Note` (`hz`, `velocity`, `held`, `pitch`), `Saw`, `Lowpass` (a state-variable filter), `Adsr`, `trait Voice`, `Poly<V, N>`, and a small object-safe `trait Processor` (the framework doc's 3.2, cut to what an instrument needs: info, params, activate, process into plane slices with frame-stamped events) | `src/dsp/` | both |
| `VoiceNode`: any `dsp::Processor` as a graph `Node` (MIDI from `ctx.midi`, parameters through the same SPSC queue `PluginNode` uses) | `src/dsp/node.rs` | DAW |
| **VST3 export**, feature `vst3-export`: `export_vst3!(P)` emits `GetPluginFactory` and the module entry points; a generic factory, component (`IComponent`, `IAudioProcessor`, `IConnectionPoint`) and controller (`IEditController`) over any `dsp::Processor`, through the `vst3` crate (=0.3.0; never `vst3-sys`). Class id derived from `Info::id` | `src/dsp/vst3/` | plugin |
| Bundling: `superb::dsp::vst3::bundle(cdylib, out_dir)` lays out `Name.vst3/Contents/<os dir>/`, and `examples/bundle.rs` wraps it (`cargo run --example bundle -- <crate dir>`) | `src/dsp/vst3/bundle.rs` | plugin |
| `superb::ui`, feature `ui` (egui and eframe 0.38, MIT OR Apache-2.0): components over `superb::view` (`Transport`, `Arrangement`, `DeviceChain`, `Browser`, each with a `Style`), atoms (`play`, `pause`, `stop`, `record`, `looping`, `click`, `tempo`, `signature`, `clock`, `arm`, `mute`, `solo`, `meter`, `fader`, `knob`, `power`, `ruler`, `lane`, `add_track`, `item`, `scan`) that take size and style props and implement `egui::Widget`, thin compositions (`transport`, `header`, `arrangement`, `device`, `device_chain`, `browser`), `at` for absolute placement, `window` and `theme`. Selection (which track the chain shows) is UI state kept in egui's memory, not in the session | `src/ui/` | DAW |
| `Cargo.toml`: `ui` and `vst3-export` features; `[[example]] daw` (required-features `ui`) and `bundle` (`vst3-export`); `examples/plugins/subtractive` is its own cdylib crate, like the test fixture, until the workspace split | root | both |

**Why egui / eframe for the DAW.** It is pure Rust, MIT OR Apache-2.0, runs on
macOS, Windows and Linux with no build step, and is immediate mode: a panel
is one function over `&mut Session` with no retained widget tree to keep in
step with the session, which is what makes the four-line layout possible.
A DAW is mostly custom-painted lanes, clips and meters, which egui's
`Painter` does directly. The alternatives: iced (Elm-style, more
boilerplate per widget, and the state would be duplicated into messages),
Slint (GPL or its own royalty-free licence, a markup language beside Rust),
a web front end through Tauri (two languages and an IPC layer for every
fader), vizia (made for audio plug-in UIs, smaller community). egui is
**optional**: the `ui` feature, never a default, so the SDK and plugin
binaries do not link it. eframe 0.38 needs Rust 1.95, and Joe
agreed (Dec 15) to raise the crate's `rust-version` from 1.86 to 1.95 rather
than work around it; the UI stays behind the optional feature anyway.

**What does not change.** The CLAP host, the VST3 effect host, the built-in
dynamics, `PluginInstance`, the flows' names and the saved form of
everything already in a session file.

## 3. Revised phase order

The framework doc's order (VST3 hosting → pump and instruments → crate split
and `Processor` → port the effects → VST3 export → AU → ARA) put the plugin
toggle about 12 weeks out, behind the crate split. Reordered so that each
step makes one of the two programs more real, and the split waits until a
plugin binary's size is the problem:

| # | phase | what | size | visible result |
|---|---|---|---|---|
| S1 | **Voice kit** | `superb::dsp`: `Param`, `Params`, `Info`, `Note`, `Saw`, `Lowpass`, `Adsr`, `Voice`, `Poly<V, N>`, `Processor`; `superb::dsp::Subtractive` (the plugin example's voice, built in); no-alloc tests | S | the synth renders in a test |
| S2 | **Instruments as track sources, format v2** (framework phase 2) | `Instrument`, `track::instrument`, `clip::notes`, `VoiceNode`, `build_mixer` wiring, `FORMAT_VERSION` 2 with a version-1 test; hosted VST3 / CLAP instruments; the pump; `superb::prelude` | M | the DAW example's session plays from a test or `render_blocks` |
| S3 | **Website toggle** | `www/`: DAW / Plugins toggle, both programs, a highlighter instead of hand tokens, a check that the site's text equals the example files | S | the page (not deployed until S4 and S5 compile) |
| S4 | **`ui` feature and the DAW example** | the five `ui` functions, the theme, `examples/daw` | M | a window that looks like Live and plays |
| S5 | **VST3 export for instruments** (framework phase 5, cut to `Poly`) | `vst3-export`, `export_vst3!`, the wrapper, bundling, `examples/plugins/subtractive`, `examples/bundle.rs`; a test that builds the example, bundles it and loads it back through Superb's own VST3 host, plays notes and reads parameters in plain units; a manual check in a real DAW (Live, Reaper or Bitwig) | L | `Sub.vst3` in a DAW |
| S6 | **Effects in the same kit** (framework phases 3 and 4) | an `Effect`-style authoring trait beside `Voice`, `export_vst3!` for effects, then port the five built-ins onto it; `Effect::Builtin`; `InsertParams` removed for them | L | a compressor exported as VST3 |
| S7 | **Crate split** (framework phase 3, the rest) | `superb-core` (dsp, buffers, midi types, realtime) and `superb-plugin` (export), so a plugin does not link serde_json and the engine | L | smaller plugin binaries |
| S8+ | AU hosting and export, ARA 2, GUIs | as in the framework doc, phases 6 to 10 | L, L, XL, XL | |

Through S5, both toggles show code that compiles and runs: about **5 to 7
weeks** for one person **(guess)**: S 2 days, S2 1 to 1.5 weeks, S3 2 days, S4
1 to 1.5 weeks, S5 2 to 3 weeks. S6 and S7 add about 4 to 6 weeks
**(guess)**.

**Why this order.** S1 is small and is shared by both programs, so it comes
first. S2 is the step Joe asked to continue (framework phase 2) and is what
makes the DAW example play. The site (S3) is cheap and is Joe's to look at,
but it shows code that must not be published before S4 and S5 compile. S4
before S5 because it is about half the size and needs nothing new from VST3.
S5 reuses everything Step 1 learned about the `vst3` crate and tests against
Superb's own host. The crate split moves last because nothing in the two
programs needs it: a plugin can depend on `superb` with
`default-features = false` (serde, serde_json, log and dasp_sample come
along: about 1 MB in a release cdylib **(guess)**).

**What happens to the framework doc's trait.** `dsp::Processor` in S1 is the
3.2 `Processor` reduced to what an instrument needs (no buses beyond one
stereo output, no `Control` object: parameters arrive as frame-stamped
events and the controller side lives in the VST3 wrapper and in
`VoiceNode`'s queue). S6 grows it to the full 3.2 shape (inputs,
`Control`, `ParamTable`) when effects need it, which is also when
`PluginInstance` gets deprecated.

## 4. Website toggle

The site is `www/` in this repository (Next.js 16, React 19, Tailwind 4,
bun; separate from the docs site in `docs/`). The home page is one
component, `www/components/Hero.tsx`, with the quick-start program written
out as hand-made tokens (`<Tok kind="kw">` …). The change:

- A two-button segmented control under the tagline, **DAW** | **Plugins**,
  as `role="tablist"` with `aria-selected`, arrow keys to switch, and the
  choice in the URL hash (`#daw`, `#plugins`) so either can be linked.
- Per tab: the tagline's second line ("Create your own DAW in a few lines of
  code." / "Build a VST3 plugin in a few lines of code."), the install line
  (`cargo add superb --features ui` / `cargo add superb
  --no-default-features --features vst3-export`), and the program.
- The programs are plain strings, the exact text of `examples/daw/main.rs`
  and `examples/plugins/subtractive/src/lib.rs`, coloured by a twenty-line
  tokenizer for Rust (keywords, types, strings, numbers, comments, macros)
  that emits the same `tok-*` classes, so the CSS does not change. The copy
  button copies the whole file.
- `scripts/site_examples.py` (or a test) fails when the site's strings and
  the example files differ, so the page never shows code that does not
  build.
- Height: the two programs are about the same length, so the block does
  not jump when switching; the tab change fades the code (CSS only).

## 5. Sizing summary

| piece | size |
|---|---|
| S1 voice kit | S |
| S2 instruments, format v2, pump, prelude | M |
| S3 website toggle | S |
| S4 `ui` and the DAW example | M |
| S5 VST3 export for instruments | L |
| S6 effects in the kit, built-ins ported | L |
| S7 crate split | L |

## 6. Open questions

1. **`ui` in `superb` or its own crate.** A feature of `superb` (planned
   here: one dependency line for the example) or a `superb-egui` crate in
   the workspace from the start (cleaner, but the workspace comes in S7)?
2. **Publishing the site.** Merge the toggle now with the target code (it
   reads as a promise), or hold the deploy until S4 and S5 compile (planned)?
3. **A plugin depends on all of `superb` until S7.** Acceptable for the first
   exported plugin, or is the crate split wanted before VST3 export?
4. **Built-in instrument set.** `Instrument::Subtractive` only at first (the
   example's synth), or also a simple sampler / drum rack so the DAW example
   can have a drum track?

## 7. Progress

Dec 15, 2026, uncommitted:

- **S1 done.** `superb::dsp` as in section 2, with `dsp::Subtractive` built in
  and `InstrumentNode`; no-alloc test on `Poly`.
- **S2 in part.** Done: `Instrument`, `track::instrument`, `clip::notes`,
  `superb::prelude`, format version 2 with a version-1 load test, the
  built-in synth wired into `build_mixer` (clips, live MIDI while
  monitoring, release on stop and loop). The DAW program's session, minus
  the window and the device, plays in a test
  (`prelude::tests::the_daw_example_session_plays_both_tracks`). Instrument
  parameters are in the session: `track::instrument_params`,
  `track::instrument_param`, `track::instrument_value`, live through
  `dsp::InstrumentControls` without a rebuild, saved as `instrument_params`,
  undone with the instrument (`prelude::tests::synth_parameters_are_heard_saved_and_undone`);
  the DAW's device chain has the synth's sliders. Hosted VST3 / CLAP
  instruments and the pump are built (below), so S2 is done.
- **S3 done, held.** `www/` has the toggle; `bun run types:check` and
  `bun run build` pass. The DAW tab's text equals `examples/daw/main.rs`
  (`scripts/site_examples.py` checks it), and so does the Plugins tab's with
  `examples/plugins/subtractive/src/lib.rs`. TypeScript 7 for `tsc`; `bun
  run lint` passes. Still not deployed (Joe's default).
- **S4 redone as atoms (Dec 16), not looked at.** Docks were rejected
  (section 8): the `ui` feature is now atoms with props and thin
  compositions; tests draw every composition headlessly
  (`ui::tests::the_compositions_draw_a_session`), place atoms in a column
  and absolutely with their own sizes and fill
  (`atoms_take_any_size_colour_and_place`), and click play, arm and pause
  (`clicks_play_arm_and_pause`). History: Feature `ui` (eframe 0.38; `rust-version`
  1.95): first as four fixed panels; since the Dec 15 decision, the
  components and layout helpers of section 8 over `superb::view`, and `examples/daw`, which builds. A test
  draws all four panels over the example's session headlessly
  (`ui::tests::the_daw_layout_draws_a_session`), and another puts the
  transport on the left as a column, nests docks and restyles the
  arrangement (`ui::tests::components_go_anywhere_with_their_own_style`). Nobody has opened the
  window yet: the look is untested against Live, and clicks were not tried
  by hand. Also added for the panels: `insert::value`,
  `InsertParams::get`, `EffectParam::{name, range}`.
- **S5 done except a real DAW and Steinberg's validator.** Feature
  `vst3-export`, `export_vst3!`, `superb::dsp::vst3` (one single-component
  class over any `Processor`), `examples/plugins/subtractive` (the site's
  program) and
  `examples/plugins/bundle.rs`, which builds it, makes `Sub.vst3`, loads it
  back through Superb's VST3 host and plays a chord (peak -0.1 dBFS for a
  three-note chord at velocity 100). A test does the same with assertions
  (`the_exported_subtractive_synth_plays_through_the_host`). Not done:
  Steinberg's `validator` (run Dec 16: all pass, see S6) and a load in
  Live, Reaper or Bitwig.
  The bundle is ad-hoc signed by the linker only.
- **S6 done (Dec 16), the kit side.** `dsp::Effect` and `dsp::Fx<E>`
  (`src/dsp/effect.rs`): an effect is a block changed in place, and `Fx`
  is its `Processor`, so `export_vst3!(Fx<E>)` exports it. The VST3
  wrapper gives an effect a stereo input bus instead of the event bus,
  copies the input in place, reports `Processor::latency`, and now
  implements `IProcessContextRequirements` (the validator requires it).
  The five built-ins are kit effects (`dsp::Compressor` and the rest) that
  drive the same `graph::dynamics` nodes the inserts run, with the
  inserts' names, ranges and defaults (a test checks they match);
  `export_vst3!(Fx<Compressor>)` makes `Compressor.vst3`.
  `examples/plugins/drive` is a 29-line exported effect, and a test hosts
  it back. An effect plugin is refused as a track's instrument.
  **Steinberg's validator** (VST 3 SDK 3.8.1 build 84, MIT, built from the
  SDK zip in `/tmp`, outside the repository): `Sub.vst3`, `Drive.vst3` and
  `Compressor.vst3` pass 47 of 47 tests, and 537 of 537 with `-e`
  (extensive). Before `IProcessContextRequirements` each failed 1 of 47.
  **Not done, and why:** the session still builds the built-in inserts as
  graph nodes directly (they keep their atomics, meters and saved form);
  the kit effects wrap those nodes rather than replacing them, so the
  algorithm is written once but `InsertParams` stays. A user's own
  `dsp::Effect` is a track insert only once exported and hosted as a
  VST3 (`Effect::Plugin`); an in-process `Effect::Builtin`-style insert
  for user effects needs a saved identity, and is left for a decision.
- **Deviations:** `clip::notes` returns a `Result` (a typo in the text is an
  error, not a panic), so the DAW program has `?`. egui 0.38 hands panels a `&mut Ui` rather than
  a `&Context`, so the closure's argument is `ui`. Bundling is an example
  that needs `--features vst3` (it loads the plugin back to read its name
  and check it plays), not the `superb::dsp::vst3::bundle` library function
  section 2 planned, so the plugin program's header names
  `--features vst3`. `src/dsp/vst3.rs` allows `unsafe_op_in_unsafe_fn`
  for the module: each `unsafe fn` there is a VST3 entry point.

- **Shorter programs (Dec 15, after Joe's review of the site).** Both
  programs were cut to fit a screen without scrolling: the DAW from 30
  lines to 19 (`session::new`, `track::add_instrument`, `clip::write`,
  `ui::daw`, removed again after Joe's 12:40 decision in section 8), the
  plugin from 27 to 22 (`Param` lost its id, which is now
  its place in `PARAMS`; `Param::hz/ms/db(name, default)` carry the usual
  ranges; `Params::values` reads them all; `Voice::INFO` became
  `Voice::info()` with a default from the type name). The exported Sub
  plugin has two parameters, Cutoff and Release.

**S2 finished (Dec 15, afternoon).** Hosted plugin instruments:
`track::instrument(set, keys, Instrument::Plugin(plugin))` loads the plugin
at once (refused if it does not load or has fewer outputs than the
session's channels) into `Session::instrument_plugins`, a slot per track
beside the insert slots, carried across rebuilds under its own key.
`PluginInstrumentNode` wraps the `PluginNode`: the track's clip notes
merged with live MIDI while monitoring, silence for any audio input,
note-offs for held notes on stop and at the loop end. Parameters go through
`track::instrument_param` by plugin id; state is saved to
`plugins/<track id>.state` and kept in the undo step that replaces the
instrument; bounces run a copy; `view::devices` shows the controls, so
`ui::device_chain` draws them. Verified with our own `Sub.vst3` hosted
back on a track (clip, live key, Cutoff set/undone/redone, saved,
reopened): `track::plugin_instrument_tests`. No Steinberg SDK instrument
was run: the SDK is not on this Mac (getting it is a download), and only
its ADelay and AGain effects were checked by hand on Dec 14.

The pump: `PluginControl::take_requests` → `PluginRequests { reload,
values }` for both formats (VST3 `restartComponent` flags; CLAP
`request_restart` and the host `params` extension's `rescan`, new).
`plugin::service(&mut set)` reloads a plugin from its saved state when its
channels, latency or parameter list changed (rebuilds; a failure is a
`Warning::PluginReloadFailed` and a missing plugin), and reads values a
plugin moved itself into the memory as one undo step. The application
calls it regularly. Also fixed: a VST3 parameter set while inactive is in
a save made before the first block (a zero-sample flush).

## 8. UI as headless components (decided and built, Dec 15; docks rejected Dec 16)

> **Superseded Dec 16.** `superb::view` became `superb::state` (plain
> state and commands; pixel maths in the optional `state::geometry`), and
> the egui `ui` feature was removed the same day (archived in
> `~/superb-egui-archive`). UIs are built with `@fantasycorp/superb` over the
> `bridge` feature, or with any Rust UI over `superb::state`: see
> [react.md](react.md). The section below is kept as the record of how we
> got there; names in it (`view`, `ui::*`) are the old ones.

A public React UI library over the SDK (`@fantasycorp/superb`, a bridge, a native
renderer, also in the browser) is sketched in [react.md](react.md) (Dec 16).

**Decision (Joe, Dec 16, 03:33 CT): docks rejected.** "Ui top/left etc is a
bad design. That's not how other ui libraries like react work! I need to
style and position these components anywhere I want, change their sizes
colors and even what's included in a transport (maybe I want to exclude the
pause button, move the arm button or include a tempo button here)."
`ui::top / left / right / bottom / center`, `ui::Dock` and `Side` are gone,
and so are the props structs (`ui::Transport` and the rest). **Built
instead:** atoms, one builder each over `&mut Session` (`ui::play(set)`,
`ui::arm(set, track)`, `ui::knob(set, &control)`, `ui::lane(set, track,
&layout)` ...), every one an `egui::Widget` with the same props
(`size`, `width`, `height`, `color`, `fill`, `accent`, `text_size`,
`rounding`, `padding`, `label`; unset ones from the `Style` that
`ui::theme` installs). They go wherever egui puts a widget: `ui.add` in any
row, column, grid or frame, `ui.put(rect, ..)`, an `egui::Area`, or
`ui::at(ui, [x, y], ..)` for an absolute position. `transport`,
`arrangement` (a `header` and a `lane` a track under the `ruler`; a clip
drags between lanes of the same layout), `device_chain` and `browser` are
compositions of a few lines each, meant to be copied. Behaviour stays in
`superb::view` (`Transport::pause` and `Transport::record` were added for
the atoms). The Dec 15 text below is kept as it was decided.

**Decision (Joe, Dec 15, 12:40):** some UI, with the most room to adjust,
rearrange and restyle: "the transport on the left for some crazy reason"
must be one changed line, components move around like React components,
and the example must show the DAW being put together rather than one call
that hides it (`ui::daw` is gone). **Built:** `superb::view` (8.2: no UI
dependency, testable without a window: `Transport`, `Arrangement` with
`hit` and `click`, `ClipDrag`, `devices` / `Device` / `Control`, `Meter`,
`Library`, `Selection`) and, over it, the `ui` feature's components
(`Transport`, `Arrangement`, `DeviceChain`, `Browser`), each a props
struct with `Default` and a `Style`, placed with `ui::left / right / top /
bottom / center` or a `ui::Dock`, nestable, in any order. The reference
skin of 8.5 is therefore the `ui` module itself, kept in `superb` behind
the feature (option 2), but with no maths of its own: copying a component
to change what its options do not reach is copying a page of drawing.
The review below is kept as written; 8.4's 89-line program is still what
painting everything yourself looks like.

Joe's question: if Superb ships UI at all, people must be able to make it
look like anything, and nobody should have to live with our transport bar or
add and remove pieces of it. This section reviews what "basic components,
styling left entirely to the user" would look like, the way Radix, Headless
UI and react-aria do it on the web. Nothing here is built; the current `ui`
feature stays until Joe decides.

### 8.1 What is worth shipping, and what is not

A DAW screen is two kinds of code:

- **Taste**: colours, fonts, spacing, the shape of a knob, where the
  transport sits, whether there is a browser at all. Every DAW differs, and
  a user who wants Superb's look can copy it.
- **Behaviour that must agree with the engine**: beat ↔ pixel ↔ sample
  through the tempo map (ramps included), snapping to the grid, what a click
  on the ruler does, which clip a point hits, what a drag does to the session
  and that it is one undo step, "stop when stopped rewinds", a parameter's
  curve (Hz on a log scale, dB, ms) and its display text, meter ballistics
  (peak hold, fall-off), the selection. Get any of these slightly wrong and
  the UI disagrees with what plays. None of it is taste.

The second list is what Superb should own; the first is what the current
`ui` module hard-codes. Headless components are exactly the second list
with no pixels drawn.

### 8.2 The split: state and behaviour from Superb, rendering from you

A new module, `superb::view`, in the core crate, with **no UI dependency**
(no egui, no feature flag needed). Geometry is plain `f32` in the caller's
pixels (`view::Rect`, `view::Point`); colours are the session's own track
colours as RGB, nothing else. Each component is one of three shapes:

| shape | what it gives | examples |
|---|---|---|
| **read model**: `X::read(&Session)` | plain data to draw | `Transport` (playing, recording, looping, position as bars.beats.16ths, tempo, meter), `controls(&Session, device)` |
| **layout**: owns the view's maths | rectangles, lines and hit-testing for a size | `Arrangement` (`fit`, `grid`, `rows`, `clips` with note rectangles, `playhead_x`, `hit(point) -> Hit`, zoom and scroll), `Meter` (level → 0..1 with hold and fall-off) |
| **interaction**: a small state machine | begin / update / finish, a preview while it runs, one session edit at the end | `ClipDrag` (move, trim, snapped, alt for no snap), `ControlDrag` (a knob drag with fine mode, coalesced into one undo step), `Scrub` |

and intents that are already flows (`transport::seek`, `clip::move_to`,
`insert::param`, `plugin::param`), so a component never invents a second
way to change the session.

Sketch of the API (names are placeholders):

```rust
pub struct Arrangement { /* px per beat, row height, scroll, zoom */ }
impl Arrangement {
    pub fn new(px_per_beat: f32, row_height: f32) -> Self;
    pub fn fit(&mut self, session: &Session, width: f32, height: f32);
    pub fn grid(&self) -> impl Iterator<Item = GridLine>;           // x, bar or beat, label
    pub fn rows<'s>(&self, session: &'s Session) -> impl Iterator<Item = Row<'s>>;   // track, name, header, lane
    pub fn clips<'s>(&self, session: &'s Session) -> impl Iterator<Item = ClipView>; // clip, rect, colour, notes
    pub fn playhead_x(&self, session: &Session) -> f32;
    pub fn hit(&self, session: &Session, at: Point) -> Hit;          // Ruler{at} | Header{track} | Clip{clip, edge} | Lane{track, at} | Nothing
    pub fn beat_at(&self, x: f32) -> BeatPosition;                   // through the tempo map
}
pub struct ClipDrag { /* None, or the clip, the grab offset, the snapped target */ }
impl ClipDrag {
    pub fn begin(&mut self, lanes: &Arrangement, session: &Session, at: Point);
    pub fn update(&mut self, lanes: &Arrangement, at: Point, free: bool);
    pub fn preview(&self, lanes: &Arrangement) -> Option<ClipView>;  // draw it where it would land
    pub fn finish(&mut self, session: &mut Session) -> Result<()>;   // clip::move_to, one undo step
}
pub struct Control { /* a device parameter: range, curve, unit, current value */ }
impl Control {
    pub fn label(&self) -> &str;
    pub fn normal(&self) -> f32;                                      // 0..1 on its curve
    pub fn set_normal(&self, session: &mut Session, x: f32) -> Result<()>;
    pub fn display(&self) -> String;                                  // "1.2 kHz", "-18.0 dB"
}
pub fn controls(session: &Session, device: Device) -> Vec<Control>;  // built-in effect, instrument or plugin
pub struct Meter { /* range in dB, hold time, fall rate, per-strip state */ }
impl Meter { pub fn level(&mut self, session: &Session, track: TrackId) -> f32; } // 0..1, held and falling
```

Every one of these is testable without a window, the same way
`ui::tests::the_daw_panels_draw_a_session` is today but with assertions on
numbers ("a click on the ruler at x = 280 seeks to beat 10", "a drag of 30 px moves the
clip one beat and undo puts it back").

### 8.3 Renderer-agnostic or egui-only?

Renderer-agnostic, because the shapes above contain nothing a renderer owns:

- **egui, iced, Slint, vizia**: draw rectangles and text from the numbers;
  feed pointer positions in. iced's Elm-style update loop takes the
  interaction state machines as they are.
- **Web via wasm**: the view module is plain Rust, so it compiles to wasm
  with the session. Audio in the browser (cpal's WebAudio back end, or an
  AudioWorklet) is a separate project, but a web front end over a session
  running natively elsewhere can still use the same maths.
- **Plugin GUIs**: `Control`, `ControlDrag` and `Meter` are what a plugin
  editor needs, and work over a plugin's own `Params` as well as a
  session; `Arrangement` is not. Plugin editors themselves (VST3
  `IPlugView`) are S8+.

An egui adapter is then a few dozen lines (point and rect conversion, a
pointer-to-intent helper) and can live in an example or a small
`superb-egui` crate.

### 8.4 The DAW example on headless components

The same program as 1.1, painting with egui. Counting honestly, with the
same tracks and clips inlined: **89 lines, 72 of code**, against 23 (16 of
code) for 1.1 with the components; rustfmt would wrap six long lines, so about
105 once formatted. What the
extra lines buy: every colour, size and layout decision is in this file, and
the only Superb calls are maths and flows.

```rust
//! The same DAW with Superb's headless view models (superb::view): Superb
//! works out where things are, what a click or drag means and what it does
//! to the session; this file only paints, here with egui. Swap the painter
//! for iced, Slint, a wasm canvas or a plugin editor; nothing else changes.
//!
//! A sketch: superb::view does not exist yet.

use eframe::egui::{self, Color32, Rect, Sense, Stroke};
use superb::prelude::*;
use superb::view::{self, Arrangement, ClipDrag, Hit, Meter, Point, Transport};

const ACCENT: Color32 = Color32::from_rgb(255, 159, 26);

fn main() -> Result<()> {
    let mut set = session::new()?;
    let bass = track::add_instrument(&mut set, "Bass", Instrument::Subtractive)?;
    clip::write(&mut set, bass, "C2 . C2 Eb2 . G2 . Bb1")?;
    insert::add(&mut set, bass, Effect::Compressor)?;
    let keys = track::add_instrument(&mut set, "Keys", Instrument::Subtractive)?;
    clip::write(&mut set, keys, "C4+Eb4+G4 - - - Bb3+D4+F4 - - -")?;
    devices::output(&mut set, None)?;
    let mut lanes = Arrangement::new(28.0, 58.0); // pixels per beat, row height
    let (mut drag, mut meters) = (ClipDrag::default(), Meter::new(-60.0, 6.0));

    eframe::run_ui_native("Superb", Default::default(), move |ui, _| {
        // Transport: state and intents from Superb, buttons from you.
        let t = Transport::read(&set);
        ui.horizontal(|ui| {
            if ui.button(if t.playing { "Stop" } else { "Play" }).clicked() {
                t.toggle(&mut set).ok(); // stop twice rewinds, as in Live
            }
            ui.label(format!("{}   {:.0} BPM   {}", t.position, t.tempo, t.meter));
        });

        // Arrangement: geometry and hit-testing from Superb, paint from you.
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let area = response.rect;
        let to_screen = |r: view::Rect| Rect::from_min_size(area.min + egui::vec2(r.x, r.y), egui::vec2(r.w, r.h));
        lanes.fit(&set, area.width(), area.height());
        for line in lanes.grid() {
            let colour = if line.bar { Color32::GRAY } else { Color32::from_gray(50) };
            painter.vline(area.left() + line.x, area.y_range(), Stroke::new(1.0, colour));
        }
        for row in lanes.rows(&set) {
            let header = to_screen(row.header);
            painter.rect_filled(header, 0.0, Color32::from_gray(40));
            painter.text(header.left_center(), egui::Align2::LEFT_CENTER, &row.name, Default::default(), Color32::WHITE);
            let level = meters.level(&set, row.track); // peak with hold and fall-off, 0..1
            let bar = Rect::from_min_max(header.right_bottom() - egui::vec2(4.0, header.height() * level), header.right_bottom());
            painter.rect_filled(bar, 0.0, ACCENT);
        }
        for clip in lanes.clips(&set).chain(drag.preview(&lanes)) {
            painter.rect_filled(to_screen(clip.rect), 3.0, Color32::from_rgb(clip.colour.r, clip.colour.g, clip.colour.b));
            for note in clip.notes {
                painter.rect_filled(to_screen(note), 0.0, Color32::BLACK);
            }
        }
        painter.vline(area.left() + lanes.playhead_x(&set), area.y_range(), Stroke::new(1.0, ACCENT));

        // Pointer: you say where it is; Superb says what it hit and does it.
        if let Some(p) = response.interact_pointer_pos() {
            let at = Point::new(p.x - area.left(), p.y - area.top());
            if response.drag_started() {
                drag.begin(&lanes, &set, at);
            } else if response.dragged() {
                drag.update(&lanes, at, ui.input(|i| i.modifiers.alt)); // alt: no snap
            } else if response.drag_stopped() {
                drag.finish(&mut set).ok(); // one undo step, snapped to the grid
            } else if response.clicked() {
                match lanes.hit(&set, at) {
                    Hit::Ruler { at } => transport::seek(&mut set, at).ok(),
                    Hit::Header { track } | Hit::Lane { track, .. } => view::select(&mut set, track).ok(),
                    _ => None,
                };
            }
        }

        // Device chain: every control is a value, a range and a curve.
        egui::Window::new("Device").show(ui.ctx(), |ui| {
            for control in view::controls(&set, view::selected(&set)) {
                let mut x = control.normal(); // 0..1 on the control's own curve (Hz log, dB, ms)
                if ui.add(egui::Slider::new(&mut x, 0.0..=1.0).text(control.label())).changed() {
                    control.set_normal(&mut set, x).ok(); // a drag coalesces into one undo step
                }
                ui.label(control.display()); // "1.2 kHz", "-18 dB"
            }
        });
    })
}
```

### 8.5 What the current `ui` feature becomes

A **reference skin**, built only from `superb::view` once that exists: the
four panels keep their names and look, but each becomes about 40 lines of
painting over the view models instead of owning its maths. Two ways to
ship it:

1. Keep it in the repo as `examples/daw/skin.rs` (or a `superb-egui`
   crate), the way shadcn/ui ships styled components as source you copy and
   own, built on Radix. The website's DAW tab keeps the 19-line program with
   `skin::daw` in place of `ui::daw`, and links "make it yours" to the 89-line
   one.
2. Keep `ui` as a feature of `superb`. Less work, but it keeps eframe in
   the main crate's feature list and invites "can the transport bar have a
   tap-tempo button" issues, which is what Joe wanted to avoid.

Either way, the API Superb promises to keep stable is `superb::view`, not
the panels.

### 8.6 Trade-offs

| | **no UI** (before S4) | **egui panels** (today's `ui`) | **headless `view` + reference skin** |
|---|---|---|---|
| lines for the website's DAW | n/a: no DAW tab | 19 | 23 with the components (built), ~89 drawing your own |
| your own look | build everything | fork the panels | yes: every pixel is yours |
| renderers | any | egui only | any (egui, iced, Slint, wasm, plugin editors for controls and meters) |
| grid, snap, drag, undo, meter maths | every user rewrites it | inside the panels, unreachable | shared and tested |
| API Superb must keep stable | none | widget functions (small) | geometry and state machines (larger, harder to change later) |
| dependencies in `superb` | none | eframe behind a feature | none; eframe only in the skin |
| work | none | done | about 2 weeks for `view` plus 1 to move the panels onto it **(guess)** |

The real cost of headless components is the API surface: an `Arrangement`
with zoom, scroll, trimming and lanes is a bigger promise than four
functions, and it has to be right for a UI Superb did not write. Keeping
it small at first (no automation lanes, no comping) controls that.

### 8.7 Recommendation

Do it, in this order:

1. Build `superb::view` with the pieces the current panels already need:
   `Transport`, `Arrangement` (grid, rows, clips, playhead, hit), `ClipDrag`,
   `Control` and `ControlDrag`, `Meter`, selection. Test each one without
   a window.
2. Rewrite today's four panels on top of it and move them out of the API
   into a reference skin (`examples/daw/skin.rs` first; a `superb-egui`
   crate only if people ask for it). Drop the `ui` feature from `superb`.
3. On the site, the DAW tab keeps the 19 lines (now using the skin) and
   adds the headless program as the "make it yours" view.

That keeps what Joe liked about leaving UI out: Superb does not decide what
a transport bar looks like. And it ships the part nobody should have to
write twice. Until Joe decides, the `ui` feature stays as it is.
