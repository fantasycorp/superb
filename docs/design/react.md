# React for Superb: a UI library over the SDK

Status: **steps 1 to 3 built (Dec 16, section 9); the rest is design.** Written Dec 16, 2026, against the
working tree at `101529d` plus its uncommitted work (the egui `ui` atoms, the
dsp kit, VST3 export). **Revised Dec 16, 2026, 11:44 AM CT** for Joe's
decisions: `@fantasycorp/superb` is a public package; a native renderer only, no
webview; Mac, Windows and Linux together; no UI code in the `superb` crate;
the browser is a target. **Revised again Dec 16, 2026, 11:52 AM CT:** the
Rust SDK stays fully usable on its own, and the bridge becomes an optional
`bridge` feature of `superb`, off by default (decision 6, 1.3). Nothing
here changes code. Anything marked
**(guess)** is my estimate or a belief I did not check.

## Decisions

Decided by Joe on Dec 16, 2026.

1. **Public.** `@fantasycorp/superb` is a public package for outside app and
   plugin authors.
2. **Native renderer only.** React runs in an embedded JS engine; Rust lays
   out and draws. The system webview (`wry`) is dropped (2.4).
3. **Platforms:** macOS, Windows and Linux together, plus the browser.
4. **No UI in `superb`.** The egui `ui` feature was removed on Dec 16
   (archived in `~/superb-egui-archive`). `superb::view` became
   `superb::state`, a plain Rust state and commands API; snapshots
   with revisions, change events and typed command decoding belong to the
   `bridge` feature. Pixel geometry and layout (`Point`,
   `Rect`, the arrangement's mapping of beats to pixels) are the React
   side's job; for Rust UIs they stay as the optional `state::geometry`
   module (feature `geometry`).
5. **The browser is a target:** React runs in the page's own JS, and the
   Rust renderer compiled to WASM draws into a `<canvas>` (3.1).
6. **The SDK stands alone.** The Rust SDK stays fully usable on its own to
   build any interface, with no dependency on React or any renderer.
   Sharing state with a UI is a Cargo feature, `bridge`, off by default,
   and even then a runtime opt-in (1.3). Joe asked for this on Dec 16
   (11:52 AM CT).

**Direction:** the Rust crate is purely the SDK. The companion React
library, `@fantasycorp/superb`, is how people build DAW apps and plugin editors,
and it talks to the SDK through a bridge.

## 1. Three layers

```
@fantasycorp/superb     hooks (useTransport, useTrack, useParam, ...)
                  unstyled primitives (<View>, <Text>, <Image>, <Pressable>, <Knob>, <Fader>, <Meter>, <Lane>, ...)
                  pixel geometry and layout (beats to pixels, hit testing of clips)
                  optional styled set (@fantasycorp/superb/styled)
      |
bridge            view state out: snapshot + change events (with revisions)
                  commands in: typed, with begin/perform/end gestures
                  high-rate binary channel (~60 Hz): meters, playhead, waveforms
                  TypeScript types generated from Rust (ts-rs)
      |
Rust SDK          engine, session, plugins, dsp, export, superb::state (plain Rust state + commands)
                  feature "bridge" (off by default): snapshots, events, command decoding, high-rate channel
```

### 1.1 Rust SDK and `superb::state` (was `superb::view`)

The SDK knows nothing about React, and stays fully usable on its own to
build any interface (1.3). `superb::state` (built Dec 16) is plain Rust state plus
commands, with no pixels:

- **State:** `Transport` (`read`, `play`, `pause`, `stop`,
  `record`, `set_tempo`), tracks (name, colour, mute, solo, arm,
  volume), clips (track, start and length in beats, name, muted), devices
  and their `Control`s (value, range, unit, display text), `Library`,
  meters.
- **Commands:** the intents behind the old `view` (`play`, `arm`,
  `Control::set`, moving a clip to a beat on a track, ...), as plain Rust
  calls, plus gestures (begin, perform, end) for one undo step per drag.
  A Rust UI calls them directly.
- **Leaves `state` (into `state::geometry`):** `Point`, `Rect`, `px_per_beat`,
  `row_height`, `x_of`, `beat_at`, `hit`, and the pixel parts of
  `ClipDrag`. Each UI maps beats to pixels, finds what is under the
  pointer and snaps a drag to the grid itself; a React UI then calls
  `MoveClip { clip, track, beat }`. Dropping these helpers is a loss for
  other Rust UIs, so they stay as the optional `superb::state::geometry`
  module (feature `geometry`), with no drawing in it.

The egui `ui` module was removed on Dec 16, ahead of step 10.

### 1.2 Bridge

The bridge (`superb::bridge`, behind the `bridge` feature, 1.3) connects
one UI to one plugin or session instance. It is
per-instance, never global: a host can load many copies of a plugin into
one process.

**View state out.** On connect, the UI gets a snapshot of the view state
it shows (transport, tracks, clips, devices and their parameters). After
that it gets change events, coalesced to the UI's frame rate, each one
saying what changed rather than re-sending everything. Every snapshot and
event carries a revision number; if the UI sees a gap it asks for a new
snapshot.

**Commands in.** A closed, typed list: `Play`, `Pause`, `Stop`,
`Record`, `SetTempo`, `SetParam`, `Arm`, `Mute`, `MoveClip` and so
on, each mapped onto the existing verbs. Parameter and tempo changes come
as gestures, `Begin` / `Perform` / `End`, so a drag is one undo step and
a host records it as one automation move. Today consecutive changes to one
control already merge into one undo step (`state::Control::set`); the
gesture marks the start and end explicitly so a plugin host can tell a
touch from a release.

**High-rate channel.** Meters, the playhead and waveform overviews change
every frame and do not belong in events. They go over a separate binary
channel at about 60 Hz: one packed frame per tick, read by the renderer to
draw them without going through React.

**Types.** The TS types of the snapshot, events and commands are
generated from the Rust types (with `ts-rs` or `specta`), so the two
sides cannot drift. A test compares the generated files with the ones
checked in, as `scripts/site_examples.py` does for the website.

**Threads.** The audio thread never touches the UI: the bridge reads
meters from the atomics and peak holds the mixer already keeps, and
commands reach the engine through the command queue it already uses.

**Transport depends on where it runs.** In a DAW app or plugin the bridge
is direct calls between the embedded JS engine and Rust. In the browser it
is calls into the WASM module.

**Selection** (which track or clip is selected) is UI state, so it lives on
the UI side, not in the bridge.

### 1.3 The SDK on its own, and the `bridge` feature

**Default `superb`** is the engine, sessions, plugins, and a plain Rust
state and commands API (`superb::state`). It has no bridge, no
serialization for a UI and no renderer code. Anyone can build any
interface on it directly: egui, iced, a terminal UI, a hardware
controller, or nothing at all (a script, a server).

**The `bridge` feature**, off by default, adds:

- snapshots of the view state with revision numbers, and change events;
- command decoding: typed commands (from JS, JSON or bytes) applied to the
  session;
- the binary high-rate channel, with its taps on meters and the playhead;
- TypeScript type export.

With the feature off, none of this is compiled: no extra dependencies and
no runtime cost.

**Runtime opt-in.** Even with the feature on, nothing is shared until the
user attaches a bridge to a session. A session without a bridge behaves
exactly as before.

```rust
// Cargo: superb = { version = "...", features = ["bridge"] }
let mut session = session::new()?;
let mut bridge = bridge::attach(&mut session);   // starts tracking changes
let snapshot = bridge.snapshot();               // full state, with its revision
// ... each UI tick:
for event in bridge.events() { /* changes since the last call */ }
bridge.apply(command)?;                         // a typed command, or
bridge.decode(bytes)?;                          // one decoded from JS / JSON / bytes
let frame = bridge.high_rate_frame();           // meters, playhead, ~60 Hz
bridge.detach();                                // stop tracking
```

The signatures are a sketch. `attach` borrows or shares the session;
whether it takes `&mut Session` or an `Arc` is left open **(guess)**.

**Dependency direction.** The renderer crate(s) and `@fantasycorp/superb`
depend on `superb` with `features = ["bridge"]`. `superb` never
depends on them.

**Plugins.** `vst3-export` alone builds a plugin with no editor, or with
the author's own editor. Adding the renderer crate (and `bridge`) gives
it a React editor.

**Where the bridge lives.** As a feature inside `superb`, as Joe
described, not as the separate `superb-bridge` crate proposed earlier:
one crate to depend on, and the feature switch is the option Joe asked
for. The renderer stays a separate crate.

### 1.4 `@fantasycorp/superb`

**Hooks** read view state and return intents:

| hook | gives |
|---|---|
| `useTransport()` | `{ playing, recording, looping, tempo, position, play(), pause(), stop(), record(), setTempo() }` |
| `useTracks()`, `useTrack(id)` | name, colour, mute, solo, arm, volume, clips; `arm()`, `mute()`, ... |
| `useParam(target)` | value, range, unit, display text, `begin()` / `set()` / `end()` |
| `useMeter(track)`, `usePlayhead()` | high-rate values, drawn by Rust without re-rendering |
| `useSelection()` | the selected track and clip (React-side state) |
| `useDevices(track)`, `useLibrary()` | the device chain and the browser |

**Primitives** are unstyled, in the style of React Native: `<View>`,
`<Text>`, `<Image>`, `<Pressable>`, `<ScrollView>`, `<TextInput>`,
`<Knob>`, `<Fader>`, `<Meter>`, `<Lane>`, `<Ruler>`, `<Clip>`,
`<Waveform>`. Each takes `style` (a flexbox subset: sizes, flex, gap,
padding, position, colours, fonts, borders, radius) and behaviour props
(`value`, `onChange`, `onGesture`). An optional styled set,
`@fantasycorp/superb/styled`, puts a look on top: play, stop, arm, tempo and
track pieces like the egui atoms have today, as short components people
can copy and change. Built so far (step 5, section 9): `View`, `Text`,
`Image`, `Pressable`, `ScrollView`, `TextInput` (without IME),
`Fader` and `Knob`, with `Volume`, `Pan` and `Param` bound to the
bridge. Step 6 (section 9) added the DAW and plugin components, the
session hooks, and native `Meter` and `Playhead`.

## 2. The native renderer

### 2.1 How it works

An embedded JS engine runs React with a custom `react-reconciler`. The
reconciler sends the node tree and its changes (create, update, insert,
remove) to Rust. Rust keeps the tree, lays it out with `taffy`
(flexbox), and draws it on the GPU with `vello` or `skia` through
`wgpu`, into the app window, the plugin window the host gives us (VST3
`IPlugView`, AU's view), or a browser `<canvas>`. `baseview` opens a
window or child view on the three desktop OSes.

- **High-rate visuals** (meters, playhead, waveforms) are drawn by Rust
  directly from the bridge's binary channel, so they do not go through
  React or JS.
- **Text** is shaped and laid out with `parley` or `cosmic-text`.
- **Input**: pointer, keyboard, drag and focus are handled in Rust,
  hit-tested against the laid-out tree, and sent to JS as events.
- **Accessibility** through AccessKit; **debugging** through the JS
  engine's debugger (Hermes, the chosen engine, speaks the Chrome DevTools
  protocol).

### 2.2 What it is built from, and the effort

Candidates:

| part | crate |
|---|---|
| window / child view in hosts | `baseview` |
| layout | `taffy` |
| text shaping and layout | `parley` or `cosmic-text` |
| GPU drawing | `vello`, or `skia-safe` (Skia bindings), through `wgpu` |
| accessibility | `accesskit` |
| JS engine | Hermes (decided Dec 16) |

**Rough guess: about 10,000 to 20,000 lines of Rust plus a few thousand
lines of TypeScript for a usable v1** (primitives, flexbox subset, input,
the DAW components, VST3 editors on three OSes). This is a labelled
estimate, not a measurement; the spikes in steps 3 and 4 should firm it
up. The hard parts are text input and IME, accessibility, HiDPI and
matching behaviour across the three OSes.

### 2.3 How JUCE does it

JUCE draws its own native C++ UI (its `Component` classes), not React.
**React-JUCE** (Tom Duncalf) and **Blueprint** (Nick Thompson) were
third-party projects that ran React with a reconciler driving JUCE
components: proof that the pattern works for audio plugins. **JUCE 8 added
WebView UI** as an option, hosting a web page inside the plugin.

### 2.4 Rejected options

- **System webview (`wry`: WKWebView, WebView2, WebKitGTK):** dropped
  by Joe on Dec 16. Reasons: a process and its memory per webview, latency
  on first open, two engines (WebKit and Chromium) to test, keyboard focus
  and key handling that vary by host, the WebView2 runtime possibly
  missing on Windows 10, and a UI that is HTML rather than a toolkit we
  control.
- **React Native for macOS / Windows:** assumes it owns the process and
  its event loop, and hosting several instances in one host process is a
  poor fit.
- **CEF (Chromium Embedded Framework):** size, tens to hundreds of MB per
  plugin.
- **egui:** kept only until step 10, then removed, because `superb`
  carries no UI code and the UI language is React.

## 3. Where it runs

| where | engine | UI |
|---|---|---|
| DAW app | the session and engine in the app process | one window drawn by the native renderer; JS in the embedded engine |
| VST3 / AU plugin in any host (Logic, Live, Cubase, Reaper) | the host calls `process`; the plugin owns its parameters and state | the editor drawn by the native renderer into the host's window; gestures reach the host for automation |
| browser | the audio engine as WASM in an AudioWorklet **(guess: the engine builds for `wasm32` with little change; to check)**; no VST3 hosting (browsers cannot load native plugins) | React in the page's own JS; the renderer compiled to WASM draws into a `<canvas>` |

All three run the same `@fantasycorp/superb` app.

### 3.1 Browser caveats

- **Accessibility, text selection and IME** need a hidden DOM layer over
  the canvas that mirrors focusable and editable elements, as Flutter
  web and CanvasKit do.
- **GPU backend:** `vello` needs WebGPU; `skia` / CanvasKit also runs on
  WebGL, which more browsers support **(guess: WebGPU support varies by
  browser; to check)**.
- **Size:** the WASM renderer is a few MB **(guess)**.
- **Audio:** WASM in an AudioWorklet, and no VST3 hosting.

## 4. Package and crate layout (proposal)

```
superb/                       the SDK crate: engine, session, plugins, dsp,
                              export, superb::state (plain Rust state + commands); no UI
                              feature "bridge" (off by default): superb::bridge,
                              snapshots, events, commands, high-rate frames, TS types
crates/superb-native-ui/      JS engine, tree ops, taffy, text, wgpu drawing,
                              input, AccessKit, baseview windows; WASM build
packages/react/               npm @fantasycorp/superb: hooks, primitives, geometry
packages/react-native/        @fantasycorp/superb/native: entry for the embedded engine
packages/react-web/           @fantasycorp/superb/web: entry for the browser canvas
packages/react-styled/        @fantasycorp/superb/styled (or a subpath export)
examples/react-daw/           the website's DAW in TSX
examples/plugins/*/ui/        a plugin editor in TSX
```

Names are suggestions. `superb-native-ui` and `@fantasycorp/superb` depend
on `superb` with the `bridge` feature; nothing in `superb` depends on
the renderer or React.

## 5. Code sketches

### 5.1 The DAW example in TSX

The same custom transport as `examples/daw/main.rs`: play, arm for
Keys, tempo, no pause; the transport in a column on the left.

```tsx
import { createRoot } from "@fantasycorp/superb/native";
import {
  View, Play, Arm, Tempo, Clock, Arrangement, DeviceChain, useTracks,
} from "@fantasycorp/superb/styled";

function Daw() {
  const keys = useTracks().find((t) => t.name === "Keys")!;
  return (
    <View style={{ flex: 1, flexDirection: "row" }}>
      <View style={{ width: 64, gap: 8, padding: 8 }}>
        <Play size={48} />
        <Arm track={keys.id} size={48} />
        <Tempo width={48} />
      </View>
      <View style={{ flex: 1 }}>
        <Arrangement style={{ flex: 1 }} />
        <DeviceChain />
      </View>
      <Clock style={{ position: "absolute", right: 16, bottom: 16, fontSize: 18 }} />
    </View>
  );
}

// The embedded engine has no document: the root is the window (or the
// plugin's editor view). In the browser, import { createRoot } from
// "@fantasycorp/superb/web" and pass the <canvas>: createRoot(canvas).
createRoot(window).render(<Daw />);
```

And the pieces are made of primitives, so a transport can be anything:

```tsx
import { Pressable, Text, useTransport } from "@fantasycorp/superb";

function MyPlay() {
  const { playing, play, pause } = useTransport();
  return (
    <Pressable onPress={() => (playing ? pause() : play())}
               style={{ width: 48, height: 48, borderRadius: 24,
                        backgroundColor: playing ? "#3ddc84" : "#333" }}>
      <Text style={{ color: "white" }}>{playing ? "pause" : "play"}</Text>
    </Pressable>
  );
}
```

### 5.2 The Rust side

```rust
// A DAW app: the session, a bridge over it, a native window running the UI bundle.
let session = session::new()?;
let bridge = Bridge::new(session);
native_ui::app("My DAW", bridge, Bundle::embedded("daw.js"))?;

// A plugin editor: the wrapper asks the plugin for its view.
impl PluginEditor for Drive {
    fn view(&mut self) -> Box<dyn EditorView> {
        Box::new(native_ui::child_view(self.bridge(), Bundle::embedded("editor.js")))
    }
}
```

```rust
// superb::state / superb::bridge: serializable state and typed commands.
pub struct Snapshot { pub revision: u64, pub transport: Transport, pub tracks: Vec<Track>, pub clips: Vec<Clip> }

pub enum Event {
    Snapshot(Snapshot),
    Changed { revision: u64, changes: Vec<Change> },
}

pub enum Command {
    Play, Pause, Stop, Record,
    SetTempo { bpm: f64 },
    Arm { track: TrackId, on: bool },
    Param { target: ParamTarget, gesture: Gesture },
    MoveClip { clip: ClipId, track: TrackId, beat: f64 },
    // ...
}
pub enum Gesture { Begin, Perform { value: f32 }, End }
```

## 6. Build steps

Each step leaves the tree green.

| # | step | what | size (guess) |
|---|---|---|---|
| 1 | **Strip UI from `superb`** (done Dec 16) | remove the egui `ui` feature and its dependencies; make `superb::view` a plain Rust state and commands API with gestures (1.1), usable by any UI; the egui DAW example keeps building on a branch or is parked until step 10 | M |
| 2 | **The `bridge` feature** (done Dec 16) | `superb::bridge` behind `bridge`, off by default: `attach` / `detach`, snapshots with revisions, change events, typed commands and decoding, gestures, the binary high-rate channel, generated TS types with a drift test, one bridge per instance; a test that the default build compiles none of it | L |
| 3 | **Renderer spike** (spike done Dec 16; hosts and other OSes open) | `baseview` + `wgpu` + `taffy` + `parley` drawing boxes and text in a real plugin window in Live, Logic and Reaper on macOS, Windows and Linux, and in a browser canvas; decide vello vs skia | M |
| 4 | **JS engine** (done Dec 16) | embed Hermes (prebuilt per platform), measure startup and memory per instance | S |
| 5 | **Reconciler and primitives** (done Dec 16, committed as 03ba3a4) | a custom `react-reconciler` sending tree ops to Rust; `View`, `Text`, `Image`, `Pressable`; the flexbox style subset; input, hit-testing, drag, focus | L |
| 6 | **DAW and plugin components** (done Dec 17, uncommitted) | `Play`, `Arm`, `Tempo`, `Knob`, `Fader`, `Meter`, `Lane`, `Arrangement`; beats-to-pixels and clip hit testing on the React side; high-rate visuals drawn by Rust; the hooks | L |
| 7 | **Plugin editors** (VST3 + AU done Dec 18, uncommitted) | VST3 `IPlugView` and macOS AUv2 CocoaUI open the same `@fantasycorp/superb` UI in the host window | L |
| 8 | **Browser build** (WASM + canvas done Dec 18, uncommitted) | `superb-native-ui` `wasm` feature (`Canvas2dPainter` + `BrowserScreen` via `wasm-bindgen`) painting into HTML `<canvas>`, `@fantasycorp/superb` `mountBrowser` (`@fantasycorp/superb/browser`), working browser DAW demo; hidden DOM a11y/IME deferred to step 9 | L |
| 9 | **Hard parts** (done Dec 18, uncommitted) | live HiDPI surface/DPR sync, full `TextInput` editing/selection/clipboard/IME, `accesskit` 0.25 desktop projection + browser hidden DOM a11y/IME mirror, and cross-OS GitHub Actions CI | L |
| 10 | **Port and clean up** (done Dec 18, uncommitted) | added `examples/daw/ui.tsx`, ported `www/` showcase with a verified `React UI` tab (`scripts/site_examples.py`), updated `examples/README.md`, and confirmed zero egui remnants | M |

Steps 3 and 4 can run alongside 1 and 2.

## 7. Trade-offs

| | egui `ui` (removed Dec 16) | native React renderer | webview (`wry`), rejected |
|---|---|---|---|
| language of the UI | Rust | TSX | TSX, CSS |
| look | egui's, styled by props | anything the style subset can do | anything CSS can do |
| UI code in `superb` | yes (behind a feature) | none | none |
| dependencies | egui, eframe | JS engine, taffy, text, wgpu, baseview | the OS webview |
| memory / startup | low | low, fast **(guess)** | a process per webview, slower first open |
| same everywhere | yes | yes | two engines |
| browser | not planned | WASM and canvas | the browser itself |
| work left | removal | steps 1 to 10 | none: rejected |

## 8. Open questions for Joe

Decided Dec 16: audience (public), renderer (native only), platforms (all
three plus the browser), egui (removed eventually, no UI in `superb`),
AU editors (after VST3, step 7), JS engine (Hermes; step 4 embeds it and
measures startup and memory per instance).

1. ~~**JS engine:** Hermes or QuickJS?~~ **Decided: Hermes** (Dec 16).
2. ~~**GPU library:** `vello` or `skia`?~~ **Decided: vello** (Dec 16),
   behind the `Painter` trait so `skia` can be swapped in.
3. ~~**Type generator:** `ts-rs` or `specta`?~~ **Chosen: ts-rs** (Dec 16;
   stable, MIT, follows the serde attributes; specta 2 is a release
   candidate).
4. ~~**Styling:** how much CSS-like styling (flexbox only, or grid, shadows,
   transforms)?~~ **Decided: Tailwind `className` utilities + `Style` props**
   (Dec 17; flexbox, per-side borders, spacing, typography, arbitrary values,
   opacity modifiers and `hover:` / `active:` / `focus:` state variants).
5. ~~**Styled set:** ship `@fantasycorp/superb/styled` with a Live-like look, or
   only unstyled primitives plus examples?~~ **Decided: shadcn-extended
   semantic tokens + themed DAW/plugin components** (Dec 17; `ThemeProvider`
   with `themes.dark` and `themes.hardware` presets, plus `cn`/`cva` and
   headless hooks so custom looks stay short).
6. **Hosted third-party plugins:** editors for exported plugins only, or
   also show the editors of hosted third-party plugins (their own native
   windows) inside a Superb app?
7. **Names:** the `bridge` feature, `superb-native-ui`, `@fantasycorp/superb` and
   its `/native` and `/web` entries?

## 9. Progress

**Dec 16, 2026 (12:07 PM to ~1 PM CT): steps 1 to 3 built, uncommitted.**
Joe approved vello and the plan at 12:07 and, at 12:20, moved the egui
removal from step 10 to now.

- **Step 1, done.** `superb::view` is now `superb::state`: plain state and
  commands (`Transport`, `rows`, `clips`, `playhead`, `end`,
  `beats_per_bar`, `seek`, `move_clip`, `devices`, `Meter`, `Library`,
  `Selection`). The pixel helpers stayed, as the optional
  **`superb::state::geometry`** module behind a dependency-free
  `geometry` feature (`Arrangement`, `ClipDrag`, `Hit`, `Point`, `Rect`),
  built on `state`. **egui is gone** (Dec 16): the `ui` feature, eframe and
  `src/ui` are removed and archived outside the repository in
  `~/superb-egui-archive` (files plus `ui.patch`). `examples/daw` is
  SDK-only (build the session, loop it until Enter) and the website's DAW
  tab shows it.
- **Step 2, done.** Feature `bridge` (off by default; `tests/bridge_off.rs`
  checks the default dependency tree has none of it).
  **`bridge::attach(&mut Session) -> Bridge`**: the bridge holds no
  reference, every call takes the session, so the SDK keeps sole
  ownership, no `Arc<Mutex<Session>>` is forced on anyone, and each
  session (plugin instance) gets its own bridge with no globals; `&mut`
  because opting in seals the undo history. `snapshot`, `events`
  (`Snapshot`, then `Changed { revision, changes }`), `apply(Command)`
  with `Gesture::{Begin, Perform, End}` (one undo step per drag),
  `encode` / `decode` (JSON), `frame` (binary: playhead plus every
  track's peaks from atomics the audio thread already writes; the audio
  thread does nothing new). **ts-rs** (MIT, stable 12.x; specta 2 is
  still a release candidate) writes `packages/react/generated`; a test
  fails on drift.
- **Step 3, spike done** in `crates/superb-native-ui` (workspace member,
  unpublished; `superb` stays the root package and builds as before).
  Tree ops from the reconciler, taffy flexbox, parley text, vello paint
  behind a `Painter` trait, offscreen PNG, baseview standalone and
  parented windows. Hermes built from source (`facebook/hermes` main,
  cmake + ninja, `libhermesvm.dylib` 3.0 MB) and embedded through a C++
  JSI shim; it needs block scoping and ES6 classes switched on for
  bundler output. `packages/react` has a react-reconciler 0.34 host config
  emitting ops; the end-to-end example runs a real session's snapshot
  through the bridge, React in Hermes, the ops into the tree, layout,
  paint and a PNG, including an update after a press. The paint and layout
  path checks for `wasm32-unknown-unknown`. Not verified: a window
  actually presenting frames (macOS reported the surface occluded with no
  one at the screen), plugin hosts (Live, Logic, Reaper cannot be driven
  headless), Windows and Linux, the browser at run time, input and
  hit-testing.

**Dec 16, 2026 (1:12 PM to 3:44 PM CT): window on screen, mouse input, committed.**
With Joe at the Mac the React window presented frames and showed the
session. Mouse input is an early slice of step 5: baseview button events
use the last cursor position, the layout is hit-tested (top-most node
first), the hit ids go to React's onPress in Hermes, React sends bridge
commands (Play/Pause, Stop, per-track Mute and Solo), and the session's
changes go back to React. Changes that land after the press (playback
starts on the audio thread a moment later) are picked up by a tick about
every 100 ms. Joe confirmed at 3:44 PM that Play flips to Pause. The work
since 101529d is committed locally on main in five commits (dsp kit and
VST3 export; state and geometry; bridge; native-ui and `superb/react;
docs).

**Dec 16, 2026 (step 4, Hermes location and per-instance cost, committed as a2a0e39).**
- **Hermes lives in ~/.superb/hermes.** `scripts/hermes.sh` fetches the
  pinned `facebook/hermes` revision `a16ff0731543ca9ab4d9b18822d0942a445733c4`
  (main, Dec 7, 2026) into `~/.superb/hermes/src` and builds it Release with
  cmake and ninja into `~/.superb/hermes/build`
  (`-DHERMES_BUILD_APPLE_FRAMEWORK=OFF`, so macOS gets `libhermesvm.dylib`,
  4.4 MB). It writes `~/.superb/hermes/REVISION` and does nothing when that
  revision is already built; `--force` rebuilds. `SUPERB_HERMES_DIR` moves the
  location.
- **Defaults.** With feature `hermes`, `build.rs` uses `~/.superb/hermes/src`
  and `~/.superb/hermes/build` when `HERMES_SRC` or `HERMES_BUILD` are unset;
  either variable still overrides its default. A missing build fails with
  a message naming `scripts/hermes.sh`. Checked: a default build links and
  runs, and an override to the old /tmp build links against /tmp.
- **Cost, release builds, Apple M4, macOS 27.2.1.** Medians of 7 runs for
  engines, 5 for first frame. The bundle is `packages/react/demo`
  (149 KB).

| measurement | 1 | 4 | 8 |
|---|---|---|---|
| `Engine::new`, total | 0.69 ms | 1.38 ms | 2.26 ms |
| bundle eval, total | 27.09 ms | 108.28 ms | 214.52 ms |
| engine + bundle startup, total | 27.80 ms | 109.66 ms | 215.99 ms |
| RSS before engines | 7.2 MB | 7.2 MB | 7.2 MB |
| RSS after engines | 26.5 MB | 50.5 MB | 82.5 MB |
| RSS added by the engines | 19.3 MB | 43.2 MB | 75.3 MB |

  Each extra engine after the first adds about 8 MB and about 27 ms.
- **First frame**, the `react_window` startup path (session, bridge, Hermes,
  bundle, snapshot, React commits, layout and paint), rendered offscreen
  because newly opened windows reported the surface occluded: 132.6 ms
  without an audio device, 186.2 ms with the default output opened
  (opening it costs about 57 ms). Breakdown with audio: session and output
  57.2 ms, engine 0.5 ms, bundle 29.7 ms, snapshot and React 33.6 ms,
  first layout and paint 39.4 ms (later frames about 26 ms, since the
  first one sets up the GPU).
- **RSS of one window** (release `react_window`, 118.7 MB, three runs
  118.5 to 118.7 MB) includes vello, wgpu and the GPU resources. The
  offscreen first-frame process ends at about 68 MB with audio.
- Not measured: time from launch to the first frame presented on screen,
  because the measurement windows were occluded.

**Dec 16, 2026 (10 PM CT, step 5: primitives, input, redraw on change; uncommitted).**
- **Redraw only on change.** The window used to ask for a frame every
  time baseview polled (every display refresh) and on every 100 ms tick.
  Now `Screen` keeps its layout and a dirty flag: commits, a resize,
  scrolling and focus changes mark it; hover, presses and drags do not
  (React decides, with a commit, whether they change anything). The
  window requests a frame only then, while React has asked for an
  animation frame (`requestAnimationFrame` → `__superbFrame`), or when
  the platform exposes it. The 100 ms tick stays, so React's timers run
  and session changes (the transport moving) arrive. While the window is
  hidden it takes the surface texture before painting and retries the
  first frame once a second.
- **Idle CPU** (transport stopped, cumulative CPU time from `ps` over 20 s
  after a 8 to 10 s settle, Apple M4):

| build | before | after |
|---|---|---|
| debug `react_window` | 7.86 s in 20 s, about 39% (`top` 39.8%), presenting frames | 0.47 s in 20 s, 2.35% |
| release `react_window` | 6.43 s in 30 s, about 21% | 0.08 s in 20 s, 0.40% |

  The after numbers were taken with the screen locked (the window is
  occluded, so its first-frame retry runs once a second); the release
  before number was also occluded. Not measured: a visible idle window,
  and a window with the transport playing (its position text changes on
  each tick, so it redraws up to 10 times a second).
- **Quits on its timer.** `request_close` stops NSApp, which the run loop
  only notices on its next event; the window now posts an empty
  application event after closing, so `react_window … 30` exits 0 after
  30 s.
- **Primitives** in `@fantasycorp/superb`, with React Native names: `View`,
  `Text` (children joined into one run), `Image` (PNG, decoded in
  Rust; takes the file's size or keeps its aspect ratio), `ScrollView`
  (`horizontal`, `contentContainerStyle`, `onScroll`; wheel scrolling
  is native, with no round trip through JS), `Pressable` (`onPress`,
  `onPressIn`, `onPressOut`, `onHoverIn`, `onHoverOut`, `disabled`;
  style and children may be functions of `{ pressed, hovered, focused }`;
  Enter and Space press it), and `TextInput` (one line: printable keys,
  Backspace, Enter submits; no selection, caret movement or IME, which is
  step 9). Controls: `Fader` (a press jumps to the pointer, the drag is
  captured, arrow keys nudge), `Knob` (vertical drag relative to the
  press), and `Volume`, `Pan` and `Param` bound to bridge commands. Each
  drag sends `Gesture::Begin`, a `Perform { value }` per move and
  `End`, so it is one undo step; the control follows the pointer at once
  and the session's answer replaces the local value on release. Every
  host element takes `onPointerDown`, `onPointerMove`, `onPointerUp`,
  `onPointerEnter`, `onPointerLeave`, `onWheel`, `onScroll`,
  `onKeyDown`, `onKeyUp`, `onFocus`, `onBlur`, `focusable` and
  `pointerEvents`; handlers get the event with the node's box and
  `locationX` / `locationY`.
- **Styles** use React Native names, arrays of styles flatten, and lengths
  take points, `"N%"` or `"auto"`: `display`, `flexDirection`,
  `flexWrap`, `flex`, `flexGrow`, `flexShrink` (default 0, as in React
  Native), `flexBasis`, `alignItems`, `alignSelf`, `alignContent`,
  `justifyContent`, sizes with min and max, `aspectRatio`, margin and
  padding (all sides, horizontal, vertical), `gap`, `rowGap`,
  `columnGap`, `position` (absolute insets measured from the padding
  box, inside the border), `overflow`, `borderWidth`, `borderColor`,
  `borderRadius`, `backgroundColor`, `opacity` (a layer), and text:
  `color`, `fontSize`, `fontWeight`, `fontFamily`, `fontStyle`,
  `lineHeight`, `letterSpacing`, `textAlign`. Colours take hex,
  `rgb()`, `rgba()` and CSS names.
- **Input rules** (`superb_native_ui::screen`): the path is the top-most
  node under the pointer and its ancestors; a press captures the pointer
  for that path until release, and the release lists the nodes under the
  pointer so a press knows whether it ended inside; without a capture,
  only enter and leave are sent (a plain move costs nothing); the wheel
  scrolls the innermost scroll view that can still move, otherwise it is
  a `wheel` event; a left press focuses the nearest focusable node or
  blurs; Tab and Shift-Tab cycle focus in paint order; keys go to the
  focused node's path and, with nothing focused, back to the host (a
  DAW's shortcuts). In JS, enter, leave, focus, blur and scroll go to each
  node concerned, the rest bubble to the first handler, and each event is
  committed before the next.
- **Demo**: a transport (Play/Pause, Stop, Undo, Redo, tempo, meter,
  position), a `ScrollView` of Bass, Keys and Pad with mute, solo, a
  volume fader, the dB value and a pan knob, and a `TextInput`.
- **Tests** in `superb-native-ui`: hit testing (top-most node, ancestors,
  pass-through overlays, clipping, scrolled content), a captured drag,
  Tab focus and keys, redraw only on change, a fader drag through the
  input rules into a real session as one gesture and one undo step
  (`tests/gesture.rs`), and, with feature `hermes` and a built bundle,
  the real React bundle driving a session (hover re-render, click on
  Play, a fader drag of begin, four performs and end undone in one step,
  typing into a focused `TextInput`; `tests/react_bundle.rs`).
- Not verified: dragging by hand in the window (the screen was locked;
  the window is running on Joe's Mac for him to try), a window capture of
  the new UI (`screencapture` cannot read a window while the screen is
  locked, so `~/superb-window-react.png` is the same screen rendered
  offscreen by `examples/react.rs`), Windows and Linux, plugin hosts.

**Dec 17, 2026 (step 6: DAW and plugin components; uncommitted).**
- **Components** in `@fantasycorp/superb`, short and readable:
  - `Transport`: `Play` (Play/Pause), `Stop`, `Loop`, `Record` when
    `record` is set, `Tempo` (vertical drag, 0.5 BPM per point, 0.1 with
    Shift, one gesture), `Clock` (position and meter), Undo and Redo, and
    `children`.
  - `TrackList` / `TrackHeader`: colour bar, name, `Mute`, `Solo`, `Arm`
    when asked, a horizontal `Meter`; a press selects the track.
  - `Mixer` / `MixerStrip`: name, pan knob with L/C/R text, vertical
    volume fader beside a `Meter`, the dB value, M and S.
  - `Arrangement`: a `ScrollView` holding the `Ruler`, the grid, clips
    (with their notes, coloured by track), track headers on top and a
    `Playhead`. A press on the ruler seeks to the nearest beat; a clip
    drag shows the clip where it would land and sends one `moveClip` on
    release, snapped to beats (Alt: free); a press on a lane or header
    selects. Geometry is `geometry.ts`, a port of
    `superb::state::geometry` (`LANES`, `xOf`, `beatAt`, `clips`, `hit`,
    `ClipDrag`), so clip rectangles match the Rust side.
  - Plugin: `DeviceChain` (a track's devices), `DevicePanel` (name, kind,
    an On/Off bypass switch for inserts, knobs wrapped in rows, "No
    controls yet" or "Bypassed", an optional meter) and `Control` (knob,
    label, value; log scale for log controls; one `param` gesture per
    drag, so one undo step).
  - Hooks: `connect()`, `useSnapshot`, `useTransport`, `useTracks`,
    `useTrack`, `useDevices`, `useSelection` / `select` (the first track
    by default). Events with a revision gap ask the bridge to resync.
- **High-rate visuals in Rust.** `meter` and `playhead` nodes; the host
  passes `HighRate { playing, beats, meters }` from the bridge frame.
  Meters hold the peak and fall 24 dB a second, on a -60 to +6 dB scale.
  A frame redraws only when a meter or the playhead on screen moved at
  least a quarter of a point, and never goes through React.
- **Hermes** compiles bundles eagerly: lazy compilation of the larger
  bundle, with block scoping, crashed in the parser.
- **Undo fix** in `superb`: with no audio device driving the engine, undo
  and redo restored the memory but not the mixer built earlier, so live
  instrument parameters stayed at the value from before the undo. They now
  sync the live controls from the memory when the rebuild is deferred.
- **Demo**: transport, arrangement, a row of mixer strips and the selected
  track's device chain. Arm and Record are left out of the demo so it
  does not ask for microphone access. The built-in Compressor shows its
  controls once the mixer is built (the window opens the default output).
- **Tests**: `packages/react/test` (16 bun tests: geometry parity and clip
  drags, the components through the reconciler's mirror tree, commands
  sent); `superb-native-ui` unit tests for the meter scale and for
  meters and the playhead redrawing only when they move; the end-to-end
  `tests/react_bundle.rs` with the real bundle: clip rectangles match
  Rust's `Arrangement`, a ruler press at beat 8.3 seeks to beat 8, a clip
  drag 24 beats and two rows sends one `MoveClip` and undo restores it,
  the mixer strip fader drag is one gesture and one undo step, the Cutoff
  knob drag is one gesture and one undo step, bypass shows Off, and the
  three Bass meters follow the high-rate frame with no React round trip.
- Not verified: dragging and undo by hand in the step 6 window (left
  running for Joe), plugin hosts, Windows and Linux.

**Dec 17, 2026 (Tailwind `className` + shadcn-extended theme system; uncommitted).**
- **Native renderer (`superb-native-ui`):** per-side border widths and
  colours (`borderTopWidth` / `Right` / `Bottom` / `Left` and matching
  colours, passed to taffy and painted per edge when non-uniform), and
  optional `meterColors: [low, mid, high]` on `meter` nodes so meters follow
  the active theme.
- **shadcn-extended theme (`packages/react/src/theme.ts`):** `Theme` with
  shadcn/ui's semantic tokens (`background`, `foreground`, `card`,
  `popover`, `primary`, `secondary`, `muted`, `accent`, `destructive`,
  `border`, `input`, `ring`, `radius`) plus audio extensions (`meterLow`,
  `meterMid`, `meterHigh`, `meterBackground`, `playhead`, `tracks`,
  `fontSans`, `fontMono`). `ThemeProvider` (accepts full presets or partial
  overrides), `useTheme`, and built-in presets `themes.dark` (default) and
  `themes.hardware` (warm stone/ivory/ink/burnt-orange/cobalt/olive light
  studio look).
- **Tailwind utility resolver (`packages/react/src/tailwind.ts`):** `cn`,
  `cva`, `withAlpha`, and cached `tw(className, theme, state?)` supporting
  flex/layout, 4 px spacing and sizing scale, fractions, per-side borders,
  radii scaled from `theme.radius`, typography, opacity, all shadcn
  semantic colour tokens, core Tailwind palettes, opacity modifiers
  (`bg-primary/20`), arbitrary values (`w-[120px]`, `bg-[#f4f1ea]`,
  `text-[13px]`), and `hover:` / `active:` / `focus:` variants. Wired onto
  every primitive and high-level component (`style` overrides `className`).
- **Refactored step 6 components and headless hooks:** all DAW and plugin
  components read `useTheme()` + Tailwind `className` and accept `className`
  and `style` overrides; `Button` supports shadcn-style variants (`default`,
  `secondary`, `outline`, `ghost`, `destructive`). Exported headless hooks
  `useDrag`, `useTempoDrag`, `useClipDrag`, and `hit`.
- **Dogfood proof:** restyling the demo by hand before this pass took 426
  lines; with `ThemeProvider` + Tailwind + themed components,
  `packages/react/demo/hermes.tsx` is back down to 49 lines, including a
  live Hardware / Dark theme switcher button.

**Dec 17, 2026 (React SDK documentation; uncommitted).**
- Added full user-facing documentation for `@fantasycorp/superb` modeled on
  React, shadcn/ui, and Tailwind CSS docs: `packages/react/README.md` and
  five guides under `docs/react/` (`index.md`, `theming.md`,
  `styling.md`, `components.md`, `hooks.md`).
- Wired `docs/react/` into the Fumadocs site (`docs/scripts/sync-docs.mjs`),
  `/llms*.txt` (`docs/lib/agent-pages.ts`), `docs/README.md`, and the
  top-level `README.md`.

**Dec 18, 2026 (step 7 VST3 `IPlugView` plugin editors; uncommitted).**
- Wired `IEditController::createView` in `src/dsp/vst3.rs` to a real COM
  `IPlugView` wrapper (`isPlatformTypeSupported`, `attached`, `removed`,
  `getSize`, `onSize`, `canResize`, `checkSizeConstraint`, `setFrame`)
  backed by UI-agnostic `EditorHost` and `EditorView` types, plus
  `export_vst3!(MyPlugin, editor = my_editor)` and lock-free stereo peak
  metering in `Plugin::process`. Core `superb` keeps zero UI dependencies.
- Added `superb-native-ui` feature `vst3` (`plugin.rs` + `window::embed`):
  embeds Hermes + `baseview` + `vello` inside the host's native `NSView` /
  `HWND` / X11 parent handle, reusing the exact `@fantasycorp/superb` `Snapshot` /
  `Command` / `HighRate` protocol with bidirectional parameter sync and
  60 fps native meters.
- Added `usePlugin` and `usePluginParam` in `@fantasycorp/superb`, self-contained
  Hermes dylib bundling in `examples/plugins/bundle.rs`, and
  `examples/plugins/drive-ui` (a 3-parameter Drive/Tone/Output VST3 effect
  with a 20-line React + Tailwind + shadcn editor).
- **AU status:** Audio Unit export (`au-export` / AUv2 `.component`
  wrapper) is not built yet in `superb`; `EditorHost` and `EditorView` are
  designed so AU's `NSView` / `AUViewController` can attach to the same
  `superb_native_ui::plugin::editor` without duplicating editor code once
  AU export lands.

**Dec 18, 2026 (step 7 AUv2 export + AU CocoaUI React editors; uncommitted).**
- Extracted format-agnostic `ParentWindow`, `EditorView`, `EditorHost`,
  `EditorFactory`, and `SharedParams` into `src/dsp/editor.rs` (re-exported
  from both `dsp::vst3` and `dsp::au`).
- Implemented macOS AUv2 export behind `au-export` in `src/dsp/au.rs`
  (zero external crates; compiles cleanly as a stub on non-macOS):
  `AudioComponentPlugInInterface` for `aufx` effects and `aumu` MIDI
  instruments, parameters, `ClassInfo` state save/restore, `PresentPreset`,
  property & render-notify listeners, lock-free stereo peak metering,
  dynamic Objective-C `SuperbAUCocoaViewFactory` / `SuperbAUNsView`
  (`kAudioUnitProperty_CocoaUI`), and `export_au!`.
- Added `superb-native-ui` `au` feature, wired `export_au!` alongside
  `export_vst3!` in `examples/plugins/drive-ui` (one extra line), and
  added `.component` packaging (with bundled Hermes dylibs) in
  `examples/plugins/bundle.rs`. Verified with Apple `auval -v aufx 9JPR SpbA`
  (`AU VALIDATION SUCCEEDED`).

### Step 8: Browser build (Dec 18, uncommitted)

- `crates/superb-native-ui` (`wasm` feature, `crate-type = ["cdylib", "rlib"]`):
  - `Screen::paint_with(&mut self, painter: &mut impl Painter)` decouples painting from Vello so any `Painter` backend renders the exact same taffy layout, focus rings, clipped scrollviews, images, custom `meterColors` meters, and playhead.
  - `Painter::text_run` + `Text::set_measurer` let the browser backend measure and draw text natively via `CanvasRenderingContext2d` (zero bundled OS font files, crisp HiDPI browser typography).
  - `src/wasm.rs` adds `Canvas2dPainter` and `wasm-bindgen` `BrowserScreen` (`attach`, `commit`, `resize`, `high_rate`, `needs_redraw`, `paint`, `set_mods`, `pointer_move`, `pointer_down`, `pointer_up`, `pointer_leave`, `wheel`, `key`).
- `packages/react`:
  - `src/browser.ts` exports `mountBrowser(element, canvas, { screen, snapshot, onCommand, highRate })` (also via `@fantasycorp/superb/browser`) wiring React directly in the browser's JS engine (no Hermes needed) with HiDPI `ResizeObserver`, pointer/wheel/keyboard input, and `requestAnimationFrame` high-rate updates.
  - `demo/browser.tsx` + `demo/index.html` + `bun run build:browser` bundle the full themed DAW UI (Hardware/Dark toggle, live meters + playhead) to HTML + JS + WASM, verified in headless Google Chrome with zero console errors.

### Step 9: Hard parts (Dec 18, uncommitted)

- **Live HiDPI scaling:** `window.rs` syncs logical size, scale factor, and `wgpu` physical surface dimensions on both `resized()` and before `render()` (covering live Retina/non-Retina display moves for standalone windows and embedded VST3/AU views); `Screen` exposes `scale()`, `logical_size()`, and `physical_size()`; `packages/react/src/browser.ts` tracks live `devicePixelRatio` changes via `matchMedia`.
- **Full `TextInput` editing, clipboard & IME:** `tree.rs`/`paint.rs` render text selection highlights, IME preedit underlines, and carets; `screen.rs`/`wasm.rs` route `compositionstart`/`compositionupdate`/`compositionend`/`paste`/`setvalue`; `src/clipboard.rs` provides lightweight cross-platform desktop clipboard access (zero GPL); `packages/react/src/components.ts` upgrades `TextInput` with caret navigation, `Shift+Arrow`/`Cmd+A`/double-click selection, `Cmd/Ctrl+C/X/V` clipboard, and IME composition.
- **Accessibility (`accesskit` + browser DOM mirror):** `crates/superb-native-ui/src/a11y.rs` projects laid-out nodes (`role`, `accessibilityLabel`, `accessibilityValue`, numeric ranges, bounds, focus, disabled) to `accesskit::TreeUpdate` and handles `Action::{Focus, Click, SetValue}`; `packages/react/src/browser.ts` maintains a visually-hidden (`sr-only`) ARIA DOM mirror and hidden `<input>` for native browser IME/paste.
- **Cross-OS CI:** `.github/workflows/ci.yml` runs formatting, tests, doctests, full clippy matrix (including macOS `au-export` and `wasm32-unknown-unknown --features wasm`), rustdoc `-D warnings`, `scripts/site_examples.py`, `@fantasycorp/superb`, `www/`, and `docs/` across `macos-latest`, `ubuntu-latest`, and `windows-latest`.

### Step 10: Port and clean up (Dec 18, uncommitted)

- Added `examples/daw/ui.tsx` (the 20-line `@fantasycorp/superb` DAW screen paired with `examples/daw/main.rs`) and documented `daw/ui.tsx` + `plugins/drive-ui` in `examples/README.md`.
- Updated `www/` (`www/components/programs.ts`, `Hero.tsx`, `highlight.ts`) with a third `React UI` tab verified byte-for-byte against `examples/daw/ui.tsx` by `scripts/site_examples.py`, keeping the Radwave `SUPERB` wordmark (`www/app/layout.tsx`) untouched and zero layout shift across tabs.
- Confirmed zero leftover egui references in `src/`, `crates/`, `examples/`, `www/`, `README.md`, and `docs/react/`.
