# Editor

A plugin's screen, in React with Tailwind classes, drawn natively in the DAW's window.

`superb plugin new` gives you a working one in `ui/editor.tsx`. This page
is how to change it.

## A whole editor

```tsx
import { Meter, Text, ThemeProvider, themes, View } from "@fantasycorp/superb";
import { createRoot, Knob, ParamControl, PluginError, Presets, usePlugin } from "@fantasycorp/superb/plugin";
import { params } from "./params.gen";

function Editor() {
  const plugin = usePlugin();
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 gap-3 bg-background p-4">
        <View className="flex-row items-center justify-between">
          <Text className="text-sm font-semibold text-foreground">{plugin.name}</Text>
          <Presets />
        </View>
        <View className="flex-row items-center gap-6">
          <Knob param={params.drive} />
          <ParamControl param={params.hiss} />
          <Meter className="h-28" />
        </View>
        <PluginError />
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<Editor />);
```

`params.gen.ts` lists the parameters in `src/lib.rs`. `superb dev` and
`superb bundle` write it, so a parameter you rename or remove is a type
error here, not a knob that does nothing.

## Ready-made controls

| component | is |
|---|---|
| `<Knob param={params.drive} />` | a knob: drag, wheel or arrow keys |
| `<ParamControl param={params.hiss} />` | the right control for the parameter: a switch, a list or a knob |
| `<ParamControls />` | every parameter in a row, for a first version |
| `<Presets />` | the factory presets, with ‹ and › |
| `<Meter />` | the output level |
| `<Meter meter={meters.reduction} max={20} from="top" />` | one of the plugin's [own meters](sound.md#showing-gain-reduction), such as gain reduction |
| `<PluginError />` | nothing, unless the sound code panicked |
| `<Image source frames frame />` | one frame of a filmstrip, for knobs you rendered as pictures |
| `<Path d fill stroke />` | a shape from SVG path data |

[Components](../react/components.md) has every property, and the general
pieces: `View`, `Text`, `Button`, `TextInput` and more.

## Your own control

`useParam` gives you one parameter to read and change:

```tsx
import { cn, Pressable, Text } from "@fantasycorp/superb";
import { useParam } from "@fantasycorp/superb/plugin";
import { params } from "./params.gen";

export function HissButton() {
  const hiss = useParam(params.hiss);
  const on = hiss.value >= 0.5;

  function toggle() {
    hiss.begin();
    hiss.set(on ? 0 : 1);
    hiss.end();
  }

  return (
    <Pressable onPress={toggle} className={cn("rounded px-3 py-1", on ? "bg-primary" : "bg-secondary")}>
      <Text className={on ? "text-primary-foreground" : "text-secondary-foreground"}>Hiss</Text>
    </Pressable>
  );
}
```

Call `begin` when a change starts, `set` as often as it moves, and `end`
when it stops. The DAW records that as one automation pass and one undo
step. Automation and presets move your control by themselves.

| hook | gives |
|---|---|
| `usePlugin()` | the name, the vendor, every parameter with its value and text, the presets, and whether it panicked |
| `useParam(param)` | one parameter: `value`, `begin`, `set`, `setNormalized`, `end`, `reset` |
| `usePresets()` | the names, the current one, and `load(index)` |

## Size

The window's size is set in `src/lib.rs`:

```rust,ignore
pub fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    react::editor(editor_js!())
        .size(420, 220)
        .resizable((360, 200), (840, 440))   // smallest and largest; leave out for a fixed size
        .view(host)
}

export_plugin!(Fx<TapeDrive>, editor = editor);
```

## Look

Editors use Tailwind itself: [Styling](../react/styling.md) says which
classes the renderer draws. [Theming](../react/theming.md) has the two
built-in themes and how to make yours. Put your own Tailwind CSS in
`ui/tailwind.css`.

## Reload inside a DAW

`superb dev --ableton` does this for Live. For any other DAW, install a
debug build, which reads the editor from disk:

```sh
superb install --debug
cd ui
bun run dev
```

Saving now reloads the editor inside the DAW. Release builds never read
from disk.
