# React UI

Build the screen of a DAW or a plugin in React, with Tailwind classes and ready-made parts: transport, timeline, mixer, knobs, meters.

It is optional. The `superb` crate works with no UI, and with a UI of your
own in [any Rust toolkit](#another-ui-toolkit).

| to | read |
|---|---|
| put a screen on a session | this page |
| open it in a native window, Tauri or a browser | [Where a screen runs](run.md) |
| draw a plugin's editor | [Make a plugin: Editor](../plugin/editor.md) |
| look up a component and its properties | [Components](components.md) |
| build your own controls | [Hooks](hooks.md) |
| style with Tailwind | [Styling](styling.md) |
| change the colours, or switch light and dark | [Theming](theming.md) |

## Quick start

```sh
bun add @fantasycorp/superb react
```

The package has three entries:

| import from | for |
|---|---|
| `@fantasycorp/superb` | what both share: `View`, `Text`, `Button`, `Knob`, `Meter`, themes, Tailwind |
| `@fantasycorp/superb/daw` | a DAW's screen: `Transport`, `Arrangement`, `Mixer`, `useTracks` and the other session hooks |
| `@fantasycorp/superb/plugin` | a plugin's editor: `Knob` bound to a parameter, `Presets`, `usePlugin` |

Each of the last two has the `createRoot` for its kind of screen.

`ui/app.tsx`, a whole DAW screen with a theme switch:

```tsx
import { useState } from "react";
import { Button, ThemeProvider, themes, View } from "@fantasycorp/superb";
import { Arrangement, createRoot, DeviceChain, Mixer, Transport, useSelection } from "@fantasycorp/superb/daw";

function App() {
  const [mode, setMode] = useState<"hardware" | "dark">("hardware");
  const other = mode === "hardware" ? "dark" : "hardware";
  const { track } = useSelection();

  return (
    <ThemeProvider theme={themes[mode]}>
      <View className="flex-1 gap-3 bg-background p-3">
        <Transport>
          <View className="flex-1" />
          <Button label={other} variant="outline" onPress={() => setMode(other)} />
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

The same file runs everywhere: `createRoot` sees where it is and connects
to the session by itself. [Where a screen runs](run.md) has the Rust side
and the build command for each place.

## How it works

Your React code never touches audio. It reads the session and sends
commands; Rust does the rest.

```text
            what changed (JSON)
 Session ───────────────────────────► your React components
 (Rust)  ◄───────────────────────────  hooks: useTracks, useTransport …
            commands: play, set volume …

 audio engine ──► meters and playhead, drawn by Rust every frame, no React
```

- **Components re-render only when the session changes**, not on every
  frame.
- **Meters and the playhead cost React nothing.** `<Meter />` and
  `<Playhead />` mark where they go; Rust draws them at the display's rate.
- **A drag is one undo step**, for every fader, knob and clip.

`className` is Tailwind 4 itself, compiled when you build. Layout is
flexbox, as in React Native: there is no HTML and no DOM, so use `View` and
`Text`, not `div` and `span`.

## Another UI toolkit

`superb::daw::state` gives a Rust UI (egui, iced, Slint, a terminal) what a DAW
screen needs, in plain data: the transport, clips in beats, each device's
controls, meters that fall smoothly. It needs no feature and draws
nothing. See [`state` on docs.rs](https://docs.rs/superb/latest/superb/daw/state/index.html).
