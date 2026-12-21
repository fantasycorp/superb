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

### 1. Write the React screen

`install` must be the **first import** of a Hermes bundle so timers are
installed before React's scheduler loads.

```tsx
import "../src/install";
import { useState } from "react";
import {
  Arrangement,
  Button,
  connect,
  createRoot,
  DeviceChain,
  Mixer,
  Text,
  ThemeProvider,
  themes,
  Transport,
  useSelection,
  useTrack,
  View,
} from "@fantasycorp/superb";

connect();

function App() {
  const [mode, setMode] = useState<"hardware" | "dark">("hardware");
  const { track } = useSelection();
  const selected = useTrack(track ?? -1);

  return (
    <ThemeProvider theme={themes[mode]}>
      <View className="flex-1 gap-2.5 p-3 bg-background">
        <Transport>
          <View className="flex-1" />
          <Button
            label={mode === "hardware" ? "Dark" : "Hardware"}
            variant="outline"
            onPress={() => setMode((m) => (m === "hardware" ? "dark" : "hardware"))}
          />
        </Transport>
        <Arrangement className="flex-1" />
        <View className="flex-row gap-3">
          <Mixer height={110} />
          {selected ? <DeviceChain track={selected.id} /> : <Text className="text-muted-foreground">Select a track</Text>}
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<App />);
```

### 2. Connect a Rust `Session`

On the Rust side, enable the `bridge` feature on `superb` and attach a
`Bridge` to your `Session`:

```rust,no_run
use superb::bridge;
use superb::prelude::*;

let mut set = session::new()?;
let bass = track::add_instrument(&mut set, "Bass", Instrument::Subtractive)?;
clip::write(&mut set, bass, "C2 . C2 Eb2 . G2 . Bb1")?;

let mut link = bridge::attach(&mut set);
let first_snapshot = link.snapshot(&mut set)?;
// Send `first_snapshot` to JS (__superbSnapshot), apply incoming commands
// with `link.apply(&mut set, cmd)`, poll diffs with `link.events(&mut set)`,
// and read live meters/playhead with `link.frame(&set)`.
# Ok::<(), SuperbError>(())
```

### 3. Bundle and run the native window

```sh
# Build the Hermes bundle
cd packages/react
bun install
bun run bundle:hermes

# Launch the native window (requires Hermes, built once with `superb setup`)
cd ../..
cargo run --release --features ui,bridge,devices,geometry --example react_window
```

## Guides

| guide | what it covers |
|---|---|
| [Theming & shadcn Tokens](theming.md) | `ThemeProvider`, `themes.dark` & `themes.hardware`, full shadcn + audio token table, partial overrides |
| [Styling with Tailwind](styling.md) | how Tailwind v4 compiles your classes, your own `@theme`, what gets drawn, variants (`hover:`, `sm:`, `dark:`), `cn`, `cva`, `useTw` |
| [Components Reference](components.md) | Primitives, `Meter` & `Playhead`, DAW components (`Transport`, `Mixer`, `Arrangement`), plugin panels |
| [Hooks, Gestures & Custom Controls](hooks.md) | Session hooks, `useDrag`, `useTempoDrag`, `useClipDrag`, `geometry`, building custom controls |

## Browser (WASM + HTML `<canvas>`)

The same `@fantasycorp/superb` component tree runs in the browser with no Hermes
engine: React runs natively in the browser's JS engine and calls into
`superb::ui` compiled to `wasm32-unknown-unknown` (`ui-wasm` feature) for
Taffy flexbox layout, hit-testing, high-rate meters/playhead, and HiDPI
Canvas 2D painting.

```tsx
import init, { BrowserScreen } from "./pkg/superb.js";
import { mountBrowser } from "@fantasycorp/superb/browser";

await init();
const canvas = document.getElementById("superb") as HTMLCanvasElement;
mountBrowser(<App />, canvas, {
  screen: new BrowserScreen(),
  snapshot,
  onCommand,
  highRate,
});
```

Build the standalone browser DAW demo (`packages/react/demo/browser.tsx`):

```bash
cd packages/react
bun run build:browser   # outputs /tmp/superb-browser/{index.html,app.js,pkg/}
```
