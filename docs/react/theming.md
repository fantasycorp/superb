# Theming & shadcn Tokens

`@fantasycorp/superb` uses **shadcn/ui's semantic color tokens** extended with
audio-specific tokens for meters, the playhead, track accents, and fonts.
Switching the entire look of a DAW or plugin is a one-line `<ThemeProvider>`
change.

## Presets

Two built-in themes ship under `themes`:

- `themes.dark` — default dark studio palette (deep slate canvas, bright
  emerald/violet/amber accents, 5 px radius).
- `themes.hardware` — warm light hardware palette (stone canvas, ivory
  faceplates, crisp ink hairline borders, burnt-orange/cobalt/olive accents,
  2 px radius, Helvetica Neue + Berkeley Mono).

```tsx
import { ThemeProvider, themes, Transport, View } from "@fantasycorp/superb";

<ThemeProvider theme={themes.hardware}>
  <View className="flex-1 p-3 bg-background">
    <Transport />
  </View>
</ThemeProvider>
```

## Partial overrides & nesting

Pass a partial `Theme` object to `ThemeProvider` to override specific tokens
on top of the surrounding theme:

```tsx
<ThemeProvider theme={themes.hardware}>
  {/* Everything here uses themes.hardware */}
  <ThemeProvider theme={{ primary: "#e05a2b", radius: 6 }}>
    {/* Only primary and radius change inside this subtree */}
    <Transport />
  </ThemeProvider>
</ThemeProvider>
```

Or spread a preset into a custom object:

```tsx
const studio = {
  ...themes.dark,
  background: "#0e1015",
  primary: "#f97316",
  playhead: "#f97316",
};

<ThemeProvider theme={studio}>
  <App />
</ThemeProvider>
```

## Reading the theme

Use `useTheme()` inside any component to read the resolved `Theme` object:

```tsx
import { useTheme, View } from "@fantasycorp/superb";

function AccentBar() {
  const theme = useTheme();
  return <View style={{ height: 3, backgroundColor: theme.primary }} />;
}
```

## Core shadcn/ui tokens

Every core token maps directly to its Tailwind `bg-*`, `text-*`, and
`border-*` utility classes:

| token | Tailwind suffix | `themes.dark` | `themes.hardware` | role |
|---|---|---|---|---|
| `background` | `background` | `#14161c` | `#d9d3c5` | App canvas background |
| `foreground` | `foreground` | `#e0e3ea` | `#1d1c19` | Default text & icons |
| `card` | `card` | `#1c1f27` | `#ebe6da` | Panels, strips, device cards |
| `cardForeground` | `card-foreground` | `#e0e3ea` | `#1d1c19` | Text inside cards |
| `popover` | `popover` | `#232733` | `#ebe6da` | Floating surfaces |
| `popoverForeground` | `popover-foreground` | `#e0e3ea` | `#1d1c19` | Text inside popovers |
| `primary` | `primary` | `#3ddc84` | `#5f6f2a` | Primary actions (Play, On, fader default) |
| `primaryForeground` | `primary-foreground` | `#101216` | `#ebe6da` | Text on `primary` surfaces |
| `secondary` | `secondary` | `#2c3140` | `#e2dccd` | Secondary buttons, tempo box, fader well |
| `secondaryForeground` | `secondary-foreground` | `#e0e3ea` | `#1d1c19` | Text on `secondary` surfaces |
| `muted` | `muted` | `#232733` | `#e2dccd` | Selected rows, panel headers, ruler |
| `mutedForeground` | `muted-foreground` | `#8a90a0` | `#6f6a5f` | Secondary labels, dB/unit readouts |
| `accent` | `accent` | `#3a4050` | `#cfc8b8` | Hover and active button backgrounds |
| `accentForeground` | `accent-foreground` | `#e0e3ea` | `#1d1c19` | Text on `accent` surfaces |
| `destructive` | `destructive` | `#ff5454` | `#e8501c` | Record, Arm, destructive actions |
| `destructiveForeground` | `destructive-foreground` | `#101216` | `#ebe6da` | Text on `destructive` surfaces |
| `border` | `border` | `#2c3140` | `#1d1c19` | Hairlines, dividers, card outlines |
| `input` | `input` | `#15171d` | `#e2dccd` | `TextInput` background |
| `ring` | `ring` | `#5b8cff` | `#1f45c4` | Focus ring, Solo, Loop |
| `radius` | `rounded-*` | `5` | `2` | Base corner radius in points |

### How `radius` scales Tailwind `rounded-*`

Superb's Tailwind preset derives the `rounded-*` scale from
`theme.radius`, at runtime:

| class | resolved value |
|---|---|
| `rounded-none` | `0` |
| `rounded-xs` | `max(0, radius - 3)` |
| `rounded-sm` | `max(0, radius - 2)` |
| `rounded` | `radius` |
| `rounded-md` | `radius + 2` |
| `rounded-lg` | `radius + 4` |
| `rounded-xl` | `radius + 8` |
| `rounded-2xl` | `radius + 12` |
| `rounded-3xl` | `radius + 20` |
| `rounded-full` | `9999` |

### `scheme`

`dark:` classes apply when `scheme` is `"dark"` (`themes.dark`), not when
it is `"light"` (`themes.hardware`). A theme without one counts as dark
when its `background` is.

## Audio / DAW extension tokens

| token | Tailwind suffix | `themes.dark` | `themes.hardware` | role |
|---|---|---|---|---|
| `meterLow` | `meter-low` | `#3ddc84` | `#5f6f2a` | Meter band up to -12 dB |
| `meterMid` | `meter-mid` | `#ffc847` | `#d99026` | Meter band -12 dB to -3 dB; Mute |
| `meterHigh` | `meter-high` | `#ff5454` | `#e8501c` | Meter band above -3 dB |
| `meterBackground` | `meter-bg` | `#101216` | `#26241f` | Meter well background |
| `playhead` | `playhead` | `#ffb347` | `#e8501c` | Arrangement playhead line; Pause |
| `tracks` | — | 6-color array | 6-color array | Default palette for tracks without a custom colour |
| `fontSans` | `font-sans` | system default | `Helvetica Neue` | Default UI font family |
| `fontMono` | `font-mono` | system default | `Berkeley Mono` | Monospace readouts (clock, BPM, dB, labels) |
| `tracks[0]` … `tracks[7]` | `track-1` … `track-8` | | | The track palette as classes (`bg-track-1`) |

You can also override meter bands per component via `<Meter track={id} colors={["#22c55e", "#eab308", "#ef4444"]} />`.

## Adapting a shadcn/ui theme

Copy the hex values from any shadcn/ui theme into a `Theme` object (spreading
`themes.dark` or `themes.hardware` for the audio tokens you don't want to
specify):

```tsx
import { themes, type Theme } from "@fantasycorp/superb";

export const zincLight: Theme = {
  ...themes.hardware,
  background: "#ffffff",
  foreground: "#09090b",
  card: "#ffffff",
  cardForeground: "#09090b",
  primary: "#18181b",
  primaryForeground: "#fafafa",
  secondary: "#f4f4f5",
  secondaryForeground: "#18181b",
  muted: "#f4f4f5",
  mutedForeground: "#71717a",
  accent: "#f4f4f5",
  accentForeground: "#18181b",
  border: "#e4e4e7",
  input: "#e4e4e7",
  ring: "#18181b",
  radius: 6,
};
```
