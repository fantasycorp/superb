# @fantasycorp/superb

React components, hooks, Tailwind utility styling, and shadcn-extended theming
for [Superb](https://github.com/fantasycorp/superb/blob/main/README.md) DAWs and audio plugins, rendered natively by
`superb-native-ui` (Hermes + Taffy + Parley + Vello + baseview).

Superb's Rust SDK stays 100% usable on its own without any UI. `@fantasycorp/superb`
is an optional UI layer connected through the off-by-default `bridge` feature
(`superb::bridge::attach`).

## Install

```sh
bun add @fantasycorp/superb react
```

The package ships TypeScript source and its `superb-editor` bundler runs
on [Bun](https://bun.sh), so build with Bun (or a bundler that compiles
TypeScript). To make a plugin, start from the Rust side, which sets all
of this up:

```sh
cargo install --git https://github.com/fantasycorp/superb cargo-superb
cargo superb setup                 # once per machine: the Hermes engine
cargo superb new "My Drive" --ui   # a plugin crate with a React editor in ui/
cd my-drive && cargo superb dev    # the editor in a window, reloading on save
```

See the [plugin guide](https://github.com/fantasycorp/superb/blob/main/docs/react/plugins.md).

## Quick start

```tsx
import "@fantasycorp/superb/install"; // must be first in a Hermes bundle
import {
  Arrangement,
  connect,
  createRoot,
  DeviceChain,
  Mixer,
  ThemeProvider,
  themes,
  Transport,
  useSelection,
  View,
} from "@fantasycorp/superb";

connect();

function App() {
  const { track } = useSelection();
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 gap-2.5 p-3 bg-background">
        <Transport />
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

## Theming & Tailwind `className`

Every primitive and component accepts Tailwind `className`. Tailwind v4
itself compiles the classes at build time (`superb-editor`, or
`@fantasycorp/superb/build`), so its scale, palette, arbitrary values, opacity
modifiers, `hover:`/`focus:`/`sm:`/`dark:` variants and your own `@theme`
work as documented; shadcn/ui token names (`bg-primary`,
`text-muted-foreground`) and the audio tokens (`bg-meter-low`,
`bg-playhead`, `bg-track-1`) follow the active theme:

```tsx
<ThemeProvider theme={{ ...themes.hardware, primary: "#e05a2b" }}>
  <Transport className="rounded-none border-2" />
</ThemeProvider>
```

## Development & tests

```sh
cd packages/react
bun install
bun x tsc --noEmit
bun test
bun run bundle:hermes   # builds /tmp/superb-native-ui/app.js
```

## Documentation

- [Overview & Quick Start](https://github.com/fantasycorp/superb/blob/main/docs/react/index.md)
- [Theming & shadcn Tokens](https://github.com/fantasycorp/superb/blob/main/docs/react/theming.md)
- [Styling with Tailwind](https://github.com/fantasycorp/superb/blob/main/docs/react/styling.md)
- [Components Reference](https://github.com/fantasycorp/superb/blob/main/docs/react/components.md)
- [Hooks, Gestures & Custom Controls](https://github.com/fantasycorp/superb/blob/main/docs/react/hooks.md)

## Browser (WASM + HTML `<canvas>`)

The same `@fantasycorp/superb` component tree runs in the browser with no Hermes
engine: React runs natively in the browser's JS engine and calls into
`superb-native-ui` compiled to `wasm32-unknown-unknown` (`wasm` feature) for
Taffy flexbox layout, hit-testing, high-rate meters/playhead, and HiDPI
Canvas 2D painting.

```tsx
import init, { BrowserScreen } from "./pkg/superb_native_ui.js";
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
