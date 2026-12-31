# Components

Every ready-made part and its properties.

`View` to `Knob`, `Meter`, `Button`, `Toggle` and the themes come from
`@fantasycorp/superb`. Everything that shows a session, from `Volume` to
`Mixer`, comes from `@fantasycorp/superb/daw`; everything that shows a
plugin's parameters, from `@fantasycorp/superb/plugin`.

All components read the active `Theme` (`useTheme()`) and accept Tailwind
`className` (see [Styling](styling.md)) and `style` overrides.

## Primitives

| component | key props | notes |
|---|---|---|
| `View` | `className`, `style`, `focusable`, `pointerEvents`, pointer/key handlers | Flexbox container |
| `Text` | `className`, `style`, `pointerEvents`, `children` | Joins children into one shaped text run |
| `Image` | `source` (`string \| { uri }`), `frames`, `frame`, `className`, `style` | PNG decoded in Rust; preserves aspect ratio. With `frames`, a filmstrip: equal frames stacked vertically, `frame` (from 0) shown |
| `Path` | `d` (SVG path data), `viewBox` (default `[0, 0, 24, 24]`), `fill`, `stroke`, `strokeWidth`, `className`, `style` | A vector shape fitted evenly into its box: icons, arcs, curves you compute |
| `ScrollView` | `horizontal`, `contentContainerClassName`, `contentContainerStyle`, `onScroll`, `className`, `style` | Native wheel scrolling (no JS round trip) |
| `Pressable` | `onPress`, `onPressIn`, `onPressOut`, `onHoverIn`, `onHoverOut`, `disabled`, `className`, `style`, `children` | Supports `hover:`/`active:`/`focus:`; Enter & Space trigger `onPress` |
| `TextInput` | `value`, `defaultValue`, `placeholder`, `placeholderTextColor`, `maxLength`, `onChangeText`, `onSubmitEditing`, `className`, `style` | Single-line editable text (printable keys, Backspace, Enter) |
| `Fader` | `value`, `min`, `max`, `step`, `vertical`, `fillColor`, `trackColor`, `onBegin`, `onChange`, `onEnd`, `className`, `style` | Press jumps to pointer, captured drag, arrow keys nudge |
| `Knob` | `value`, `min`, `max`, `travel` (default 150 px), `size`, `color`, `label`, `onBegin`, `onChange`, `onEnd`, `className`, `style` | Vertical drag relative to press, captured until release. In a plugin editor, import `Knob` from `@fantasycorp/superb/plugin` instead: `<Knob param="drive" />` is bound to that parameter, with its range, its display text and one host gesture per drag |

Controls bound to a session, from `@fantasycorp/superb/daw` (one undo step per drag):
- `<Volume track={id} db={volumeDb} fillColor={...} className={...} />` (-60 to +6 dB)
- `<Pan track={id} pan={pan} size={30} className={...} />` (-1 to +1)
- `<Param param={paramId} value={v} min={0} max={1} label="Cutoff" size={34} />`

## High-rate native visuals

Painted directly in Rust from `Bridge::frame` with **zero React renders**:

| component | props | behavior |
|---|---|---|
| `Meter` | `track: number`, `colors?: [low, mid, high]`, `className`, `style` | Stereo L/R peaks on -60..+6 dB scale (low to -12 dB, mid to -3 dB, high above) with 24 dB/s peak-hold decay. Vertical when taller than wide, horizontal otherwise. Defaults to `theme.meterLow/Mid/High` and `theme.meterBackground`. |
| `Playhead` | `beat0?: number`, `pxPerBeat: number`, `className`, `style` | 2 px vertical line at `pxPerBeat * (beats - beat0)`. Colour comes from `style.color` (default `theme.playhead`). |

```tsx
<Meter track={bass.id} className="w-2 h-28" />
<Meter track={bass.id} colors={["#22c55e", "#eab308", "#ef4444"]} className="w-full h-1.5 rounded-none" />
<Playhead beat0={0} pxPerBeat={28} style={{ position: "absolute", left: 170, top: 0, right: 0, bottom: 0 }} />
```

## Buttons & toggles

### `Button`

shadcn-style button with `variant` support:

| prop | type | default |
|---|---|---|
| `label` | `string` | required |
| `onPress` | `() => void` | required |
| `variant` | `"default" \| "secondary" \| "outline" \| "ghost" \| "destructive"` | `on ? "default" : "secondary"` |
| `on` | `boolean` | `false` |
| `colour` | `string` | active fill override when `on` is true |
| `width` | `number` | auto |
| `className`, `style` | `string`, `StyleProp` | — |

```tsx
<Button label="Export" variant="default" onPress={onExport} />
<Button label="Reset" variant="outline" onPress={onReset} />
<Button label="Delete" variant="destructive" onPress={onDelete} />
```

### `Toggle`, `Mute`, `Solo`, `Arm`

- `<Toggle label="M" on={muted} colour={...} size={24} onPress={...} className={...} />`
- `<Mute track={t} />`, `<Solo track={t} />`, `<Arm track={t} />`

## DAW components

### `Transport`

Renders `Play`, `Stop`, optional `Record`, `Loop`, `Tempo` (vertical drag,
0.5 BPM/px or 0.1 with Shift, one undo step), `Clock` (position + meter),
Undo, Redo, and any extra `children` (such as a theme toggle or status text):

```tsx
<Transport record={false} className="p-2.5">
  <View className="flex-1" />
  <Button label="Dark" variant="outline" onPress={toggleTheme} />
</Transport>
```

Each sub-piece (`Play`, `Stop`, `Record`, `Loop`, `Tempo`, `Clock`) is also
exported standalone and accepts `className` (and `style` on `Tempo` / `Clock`).

### `TrackList` & `TrackHeader`

- `<TrackHeader id={track.id} arm={false} className={...} style={...} />`:
  track colour strip, name, `Mute`, `Solo`, optional `Arm`, and horizontal
  `Meter`. Pressing it selects the track via `useSelection()`.
- `<TrackList arm={false} className={...} style={...} />`: vertical stack of
  `TrackHeader`s for all tracks.

### `Mixer` & `MixerStrip`

- `<MixerStrip id={track.id} arm={false} height={120} className={...} style={...} />`:
  colour bar, track name (press to select), pan `Knob` + L/C/R readout,
  vertical volume `Fader` beside a live `Meter`, dB readout, and `Mute`/`Solo`
  (optional `Arm`). Each fader or pan drag is one undo step.
- `<Mixer arm={false} height={120} className={...} style={...} />`: horizontal
  row of `MixerStrip`s.

### `Arrangement`, `Ruler` & `Clip`

```tsx
<Arrangement lanes={LANES} className="flex-1" />
```

- Wheel-scrolls natively both ways inside a `ScrollView`.
- Pressing the `Ruler` seeks to the nearest whole beat (`Command::Seek`).
- Dragging a `Clip` previews its destination (snapped to whole beats; hold
  `Alt` for free placement; works across tracks) and sends one
  `Command::MoveClip` on release (one undo step).
- Pressing a header, lane, or clip selects its track.
- Track headers sit over the left column, and a native `Playhead` spans the
  lanes.

## Plugin editor components

In a plugin's own editor (see [Plugins: Editor](../plugin/editor.md)):

| component | props | what it is |
|---|---|---|
| `Knob` | `param` (key, name, index or `params.x` from `params.gen.ts`), `size`, `className`, `style` | a knob bound to a parameter |
| `ParamControl` | `param`, `size`, `className`, `style` | a switch for a toggle, a list button for a choice, a knob otherwise |
| `ParamControls` | `className`, `style` | every parameter in a row |
| `Presets` | `className`, `style` | the plugin's presets, ‹ name › |
| `Meter` | `className`, `style` | the plugin's output level (`track` defaults to 0, the plugin) |
| `Meter` | `meter`, `min?`, `max`, `from?: "top" \| "bottom" \| "left" \| "right"`, `color?`, `className`, `style` | one of the plugin's own meters (`meters.reduction` from `params.gen.ts`), as one bar |
| `PluginError` | `className`, `style` | nothing while the plugin runs; a notice once its processor panicked |

## Device components (a DAW)

### `DeviceChain`, `DevicePanel` & `Control`

- `<DeviceChain track={id} className={...} style={...} />`: renders a track's
  devices in order (instrument first, then inserts), placing a track `Meter` on
  the last device.
- `<DevicePanel device={d} track={id} className={...} style={...} />`: device
  header with name, kind/detail, and an `On`/`Off` bypass button for inserts;
  auto-wrapped rows of `Control` knobs; and an optional output `Meter`.
- `<Control control={c} size={34} color={...} className={...} style={...} />`:
  one parameter knob with label and live value readout. Automatically maps
  log-scaled parameters (such as Hz) through `toKnob` / `fromKnob` and sends
  one `Command::Param` gesture per drag.

```tsx
function Inspector() {
  const { track } = useSelection();
  if (track === null) return null;
  return <DeviceChain track={track} className="flex-1" />;
}
```
