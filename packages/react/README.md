# @fantasycorp/superb

React components for DAWs and audio plugins made with
[Superb](https://github.com/fantasycorp/superb/blob/main/README.md): transport, timeline, mixer, knobs and meters,
styled with Tailwind.

The same screen runs in a native window, in a plugin, in a Tauri app and in
a browser.

## Install

```sh
bun add @fantasycorp/superb react
```

The package ships TypeScript source and its `superb-editor` bundler runs
on [Bun](https://bun.sh), so build with Bun (or a bundler that compiles
TypeScript). To make a plugin or a DAW, start from the Rust side, which
sets all of this up:

```sh
cargo install superb-cli
superb setup                 # once per machine: the Hermes engine
superb plugin new "My Drive" # a plugin crate with a React editor in ui/
superb daw new "My DAW"      # or a DAW of your own, with its screen in ui/
cd my-drive && superb dev    # opens either one, reloading on save
```

See [Make a plugin](https://github.com/fantasycorp/superb/blob/main/docs/plugin/index.md)
and [Build a DAW](https://github.com/fantasycorp/superb/blob/main/docs/quick-start.md#build-a-daw).

## Three entries

| import from | for |
|---|---|
| `@fantasycorp/superb` | what both share: `View`, `Text`, `Button`, `Knob`, `Meter`, themes, Tailwind |
| `@fantasycorp/superb/plugin` | a plugin's editor: `Knob` bound to a parameter, `Presets`, `usePlugin` |
| `@fantasycorp/superb/daw` | a DAW's screen: `Transport`, `Arrangement`, `Mixer`, `useTracks` |

`/plugin` and `/daw` each have the `createRoot` for their kind of screen.

## Quick start: a DAW

```tsx
import { ThemeProvider, themes, View } from "@fantasycorp/superb";
import { Arrangement, createRoot, DeviceChain, Mixer, Transport, useSelection } from "@fantasycorp/superb/daw";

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

The same file runs natively (`superb-editor build app.tsx`, then
`superb::daw::app` in Rust), in a Tauri app (`superb-editor build
app.tsx --web` and
[`tauri-plugin-superb`](https://github.com/fantasycorp/superb/tree/main/crates/tauri-plugin-superb)),
or in a browser (the same `--web` build, with `createRoot({ link })`).
`createRoot` sees where it runs and connects itself. See
[Where a screen runs](https://github.com/fantasycorp/superb/blob/main/docs/react/run.md).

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
bun run bundle:hermes   # builds /tmp/superb-react/app.js
```

## Documentation

- [Overview](https://github.com/fantasycorp/superb/blob/main/docs/react/index.md)
- [Where a screen runs](https://github.com/fantasycorp/superb/blob/main/docs/react/run.md): a window, Tauri, a browser
- [Components](https://github.com/fantasycorp/superb/blob/main/docs/react/components.md)
- [Hooks](https://github.com/fantasycorp/superb/blob/main/docs/react/hooks.md)
- [Styling](https://github.com/fantasycorp/superb/blob/main/docs/react/styling.md)
- [Theming](https://github.com/fantasycorp/superb/blob/main/docs/react/theming.md)
- [A plugin's editor](https://github.com/fantasycorp/superb/blob/main/docs/plugin/editor.md)

## Browser (WASM + HTML `<canvas>`)

In a browser or a webview, React runs in the page's own JavaScript engine
and draws through Superb's renderer compiled to WebAssembly, which ships in
this package (`pkg/`). Bundlers pick the browser build by themselves (the
`browser` export condition); `createRoot()` then draws on a canvas filling
the page and, inside Tauri, connects to the session through
tauri-plugin-superb.
