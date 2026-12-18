# Hooks, Gestures & Custom Controls

When you want a custom layout or control, drop down to the session hooks,
headless gesture hooks, and geometry helpers — you keep single-undo-step
gestures, live meters, and Rust-parity timeline hit-testing without copying
plumbing.

## Session hooks

Call `connect()` once at startup to wire `__superbSnapshot` and `__superbTick`
to React's external store. Every hook below re-renders only when the session
snapshot changes.

### `useSnapshot()`

Returns the current `Snapshot | null` from `superb::bridge` (transport,
tracks, clips, devices, revision). Low-level helpers `getSnapshot`,
`setSnapshot`, `applyEvent` and `applyChange` are also exported for testing
and custom hosts.

### `useTransport()`

Returns the current `TransportState` fields (`playing`, `recording`,
`looping`, `click`, `tempo`, `meter`, `beats`, `position`) plus actions:

- `play()`, `pause()`, `stop()`, `record()`, `toggle()`
- `setLoop(on)`, `setClick(on)`, `seek(beat)`
- `undo()`, `redo()`
- `setTempo`: `{ begin(), set(bpm), end() }` gesture

### `useTracks()` & `useTrack(id)`

Return `Track[]` or `Track | undefined`, combining `TrackState` fields (`id`,
`index`, `name`, `kind`, `colour`, `mute`, `solo`, `arm`, `volumeDb`, `pan`)
with actions:

- `setMute(on)`, `setSolo(on)`, `setArm(on)`
- `setVolume`: `{ begin(), set(db), end() }` gesture
- `setPan`: `{ begin(), set(pan), end() }` gesture

### `useDevices(track)`

Returns `DeviceState[]` for a track (instrument first, then inserts), each
carrying `insert`, `plugin`, `name`, `on`, `detail`, and `controls: ControlState[]`.

### `useSelection()` & `select(track, clip?)`

Client-side UI selection (defaults to the first track when none is chosen):

```tsx
const { track, clip, select } = useSelection();
```

### `sendCommand(command)`

Sends any typed bridge `Command` directly to the Rust host (`__superbSend`).

## Headless gesture & interaction hooks

### `useDrag(value, gesture)`

Wraps a bridge gesture (`{ begin, set, end }`) with optimistic local state so
a `Fader` or `Knob` follows the pointer immediately while sending one undo
step per drag:

```tsx
import { Knob, Text, useDrag, useTrack, View } from "@superb/react";

function CompactPan({ id }: { id: number }) {
  const t = useTrack(id);
  const pan = useDrag(t?.pan ?? 0, t?.setPan ?? { begin() {}, set() {}, end() {} });
  if (!t) return null;
  return (
    <View className="items-center gap-1 p-2 rounded bg-card border border-border">
      <Knob min={-1} max={1} size={36} {...pan} />
      <Text className="font-mono text-[10px] text-muted-foreground">
        {pan.value === 0 ? "C" : pan.value < 0 ? "L" + Math.round(-pan.value * 100) : "R" + Math.round(pan.value * 100)}
      </Text>
    </View>
  );
}
```

### `useTempoDrag()`

Returns `{ bpm, dragging, handlers }` for a vertical tempo drag (0.5 BPM/px,
0.1 BPM/px with Shift, clamped to 20..300 BPM, one undo step):

```tsx
import { Text, useTempoDrag, View } from "@superb/react";

function LcdTempo() {
  const { bpm, handlers } = useTempoDrag();
  return (
    <View focusable className="px-3 py-1 rounded bg-foreground" {...handlers}>
      <Text className="font-mono text-lg text-background">{bpm.toFixed(1)}</Text>
    </View>
  );
}
```

### `useClipDrag(lanes?)`

Returns `{ preview, handlers }` implementing full arrangement pointer
interaction:
- Press ruler → `seek` to nearest beat
- Press header or lane → `select(track)`
- Drag clip → live `preview: { clip, rect } | null` (snapped to whole beats,
  `Alt` for free, cross-track), sending one `moveClip` on release.

Spread `...handlers` onto your arrangement content `View` to build a custom
timeline look without reimplementing drag math.

### `toKnob(control, value)` & `fromKnob(control, t)`

Convert between a `ControlState`'s plain unit value (e.g. 20..20000 Hz) and
normalized `0..1` knob travel, respecting `control.log`.

## Geometry helpers

`geometry` mirrors Rust's `superb::state::geometry` so clip rectangles, note
bars, ruler ticks, and hit-testing match pixel-for-pixel:

- `LANES` — default `{ pxPerBeat: 28, rowHeight: 58, headerWidth: 170, rulerHeight: 22, tailBeats: 16, minBeats: 64 }`
- `geometry.size(lanes, snapshot)` — `[width, height]` of the arrangement canvas
- `geometry.xOf(lanes, beat)` / `geometry.beatAt(lanes, x)` — beat ↔ pixel conversion
- `geometry.grid(lanes, snapshot)` — beat and bar lines
- `geometry.rows(lanes, snapshot)` — per-track `header` and `lane` rectangles
- `geometry.clips(lanes, snapshot)` — per-clip `rect` and inner `notes` rectangles
- `hit(lanes, snapshot, point)` (also `geometry.hit`) — returns `ruler`, `header`, `clip`, `lane`, or `nothing`
- `ClipDrag` — stateful clip-drag calculator used by `useClipDrag`

## VST3 & Audio Unit Plugin Editors

### `usePlugin()` & `usePluginParam(nameOrIndex)`

Inside a VST3 plugin editor, the plugin's parameters are exposed as track `0`'s first device:

- `usePlugin()` returns `DeviceState | null` (`null` before the initial snapshot arrives).
- `usePluginParam(nameOrIndex)` returns one `ControlState | undefined` looked up by parameter label or 0-based index.

### Wiring a VST3 + AU Plugin in Rust

A plugin crate exports VST3 and macOS Audio Unit v2 from the same processor and editor with `export_vst3!` and `export_au!`. Core `superb` stays free of UI dependencies; `superb-native-ui` (features `vst3` / `au`) implements `EditorView`:

```rust
fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    superb_native_ui::plugin::editor(host, include_str!("../ui/editor.js"), 420, 200)
}
export_vst3!(Fx<DriveUi>, editor = editor);
export_au!(Fx<DriveUi>, editor = editor);
```

The React editor reuses `Control`, `DevicePanel`, `Meter`, `ThemeProvider`, and Tailwind utilities:

```tsx
function DriveEditor() {
  const plugin = usePlugin();
  if (!plugin) return null;
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 flex-row items-center justify-between p-4 bg-background">
        <View className="flex-row gap-4">
          {plugin.controls.map((c, i) => <Control key={i} control={c} size={46} />)}
        </View>
        <Meter track={0} className="h-[112px]" />
      </View>
    </ThemeProvider>
  );
}
```

Knob drags emit VST3 `beginEdit` / `performEdit` / `endEdit` gestures; host automation and preset loads sync back automatically; stereo output peaks feed `<Meter track={0} />` at 60 fps without React re-renders. See `examples/plugins/drive-ui`.
