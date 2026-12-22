# React UI (@fantasycorp/superb)

Build native DAW and plugin interfaces for Superb in React, styled with
Tailwind (the real compiler, v4) and shadcn/ui-extended semantic tokens.

Superb's Rust engine (`superb`) has no UI in its default build and remains
100% usable on its own. `@fantasycorp/superb` is an optional UI layer that talks to
a `Session` through the off-by-default `bridge` feature
(`superb::bridge::attach`) and draws into a native window through
`superb::ui`, the off-by-default `ui` feature (Hermes, Taffy flexbox,
Parley text, Vello GPU paint, and baseview).

## Mental model

A Superb UI splits state into two channels so React stays fast while meters
and playheads run at display refresh rate:

```text
Rust Session ──► superb::bridge ──┬── JSON Snapshot / Diffs ──► Hermes (@fantasycorp/superb) ──► Tree Ops ──► Taffy + Parley + Vello
                                  └── Binary HighRate Frame ──────────────────────────────► Painted directly in Rust (0 JS)
```

- **Low-rate session state (JSON):** tracks, clips, transport state, device
  chains and parameter values flow from `Bridge::snapshot` / `Bridge::events`
  into React hooks (`useTransport`, `useTracks`, `useDevices`). User actions
  send typed `Command` messages back to `Bridge::apply`.
- **High-rate visuals (binary):** `Bridge::frame` reads lock-free atomics the
  audio thread already writes (playhead position and per-track stereo peaks).
  `<Meter />` and `<Playhead />` are native nodes painted directly in Rust on
  every frame they move — **zero React renders** and **zero allocations** on
  the audio thread.
- **Gestures = one undo step:** fader, knob, tempo and parameter drags send
  `Gesture::Begin`, one `Perform { value }` per move, and `Gesture::End`.
  The control follows the pointer immediately via local drag state, and the
  entire drag collapses into one undo step in `Session::history`.
- **Redraw only on change:** the native window only paints when a commit,
  resize, scroll, focus change, animation frame, or on-screen meter/playhead
  movement occurs. Idle CPU stays under 1%.

## Quick start

One React file runs three ways: in a native window, in a Tauri app, and
in a browser. `createRoot` sees where it is and sets itself up.

### 1. Write the screen

```tsx
// ui/app.tsx
import { useState } from "react";
import {
  Arrangement, Button, createRoot, DeviceChain, Mixer,
  ThemeProvider, themes, Transport, useSelection, View,
} from "@fantasycorp/superb";

function App() {
  const [mode, setMode] = useState<"hardware" | "dark">("hardware");
  const { track } = useSelection();
  return (
    <ThemeProvider theme={themes[mode]}>
      <View className="flex-1 gap-2.5 p-3 bg-background">
        <Transport>
          <View className="flex-1" />
          <Button label={mode === "hardware" ? "Dark" : "Hardware"} variant="outline"
                  onPress={() => setMode((m) => (m === "hardware" ? "dark" : "hardware"))} />
        </Transport>
        <Arrangement className="flex-1" />
        <View className="flex-row gap-3">
          <Mixer height={110} />
          {track !== null ? <DeviceChain track={track} /> : null}
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<App />);
```

### 2a. Run it in a native window

Build it for Hermes, then hand it and a session to `superb::ui::app`
(features `ui` and `bridge`; Hermes comes from `superb setup`):

```sh
cd ui && bunx superb-editor build app.tsx --out dist/app.js
```

```rust,ignore
use superb::prelude::*;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut session = session::new()?;
    devices::output(&mut session, None)?;
    let mut session = superb::ui::app(superb::app_js!())
        .title("My DAW")
        .size(1100, 720)
        .run(session)?;
    session::save(&mut session)?;
    Ok(())
}
```

`run` opens the window, starts the app, gives it the session and keeps the
two in step: the app's controls change the session (with undo), the
session's changes reach the app, and meters and the playhead are drawn by
Rust every frame without React. It returns the session when the window
closes. When the app or the window cannot start, the error says why and
holds the session: `error.into_session()` gives it back to save. `app_js!()` builds `ui/dist/app.js` into the program; a debug build
reads the file instead and reloads the window when it changes, so keep
`bunx superb-editor dev app.tsx --out dist/app.js` running beside
`cargo run`. Try it: `cargo run --features ui,bridge,devices,geometry
--example react_window`.

### 2b. Run it in a Tauri app

Add [`tauri-plugin-superb`](../../crates/tauri-plugin-superb) and give it
the session:

```rust,ignore
tauri::Builder::default()
    .plugin(tauri_plugin_superb::init(session))
    .run(tauri::generate_context!())?;
```

allow it in `capabilities/default.json` (`"permissions": ["superb:default"]`),
and build the page for the web:

```sh
cd ui && bunx superb-editor build app.tsx --web --out dist/app.js
```

with an `index.html` that loads `app.js` as a module. In the webview,
`createRoot` finds the plugin, draws on a canvas filling the page with
Superb's renderer (WebAssembly, shipped in the package) and keeps the page
and the session in step. `examples/tauri` is a whole app.

### 2c. Run it in a browser

The same `--web` build, served from any page. Outside Tauri there is no
session to find: pass one with `createRoot({ link })`, where a `Link` is
three functions (`snapshot`, `send`, `pull`) over whatever reaches your
engine, a WebSocket for instance. `createRoot({ canvas })` draws on a
canvas of yours instead of one filling the page. See
`packages/react/demo/browser.tsx`.

## Guides

| guide | what it covers |
|---|---|
| [Theming & shadcn Tokens](theming.md) | `ThemeProvider`, `themes.dark` & `themes.hardware`, full shadcn + audio token table, partial overrides |
| [Styling with Tailwind](styling.md) | how Tailwind v4 compiles your classes, your own `@theme`, what gets drawn, variants (`hover:`, `sm:`, `dark:`), `cn`, `cva`, `useTw` |
| [Components Reference](components.md) | Primitives, `Meter` & `Playhead`, DAW components (`Transport`, `Mixer`, `Arrangement`), plugin panels |
| [Hooks, Gestures & Custom Controls](hooks.md) | Session hooks, `useDrag`, `useTempoDrag`, `useClipDrag`, `geometry`, building custom controls |

## Browser (WASM + HTML `<canvas>`)

In a browser or a webview, React runs in the page's own JavaScript engine
and draws through `superb::ui` compiled to WebAssembly (the `ui-wasm`
feature): Taffy flexbox layout, hit-testing, the high-rate meters and
playhead, and HiDPI Canvas 2D painting. The package ships that renderer
(`pkg/`, built by `bun run build:wasm`), and bundlers pick the browser
build of `@fantasycorp/superb` by themselves (the `browser` export
condition). `mountBrowser` from `@fantasycorp/superb/browser` is the
lower-level piece `createRoot` uses, for a page that brings its own
renderer instance.

Build the standalone browser demo (`packages/react/demo/browser.tsx`):

```bash
cd packages/react
bun run build:wasm      # once, and after the renderer changes
bun run build:browser   # outputs /tmp/superb-browser/{index.html,app.js}
```
