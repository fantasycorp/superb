# Styling & Tailwind Utilities

Every `@superb/react` primitive and component accepts both `className`
(Tailwind-style utilities resolved against the active `Theme`) and `style`
(React Native-style objects or arrays). When both are passed, **`style`
overrides `className`**.

```tsx
<View className="flex-row items-center gap-2 p-3 bg-card border border-border rounded-md">
  <Text className="font-mono text-xs tracking-wider text-muted-foreground">BASS</Text>
</View>
```

## Helpers: `cn`, `cva`, `tw`, `withAlpha`

- **`cn(...inputs)`** joins class names, flattens arrays, and skips falsy
  values (same ergonomics as shadcn/ui's `cn`):

```tsx
import { cn, View } from "@superb/react";

function Card({ active, className }: { active?: boolean; className?: string }) {
  return <View className={cn("p-2 rounded bg-card border", active ? "border-primary" : "border-border", className)} />;
}
```

- **`cva(base, { variants, defaultVariants })`** builds reusable
  shadcn-style variant classes:

```tsx
import { cva, Pressable, Text } from "@superb/react";

const pill = cva("px-2.5 h-6 rounded-full items-center justify-center border", {
  variants: {
    tone: {
      default: "bg-secondary border-border hover:bg-accent",
      live: "bg-destructive border-border",
    },
  },
  defaultVariants: { tone: "default" },
});

<Pressable className={pill({ tone: "live" })} onPress={onArm}>
  <Text className="font-mono text-[10px] text-destructive-foreground">REC</Text>
</Pressable>
```

- **`tw(className, theme, state?)`** resolves a class string into a `Style`
  object, cached per `Theme` in a `WeakMap` for fast rendering in Hermes.
- **`withAlpha(color, alpha)`** applies an opacity (`0..1`) to any hex or
  `rgb()` colour.

## Layout, flex, positioning & overflow

Flexbox uses React Native's default **`flexShrink: 0`** (use `shrink` to opt
into shrinking).

| utilities | resolved `Style` |
|---|---|
| `flex`, `hidden` | `display: "flex" \| "none"` |
| `flex-row`, `flex-col`, `flex-row-reverse`, `flex-col-reverse` | `flexDirection` |
| `flex-wrap`, `flex-nowrap` | `flexWrap` |
| `flex-1`, `flex-auto`, `flex-none` | `flex: 1` / grow+shrink+basis |
| `grow`, `grow-0`, `shrink`, `shrink-0` | `flexGrow`, `flexShrink` |
| `items-start`, `items-center`, `items-end`, `items-stretch`, `items-baseline` | `alignItems` |
| `justify-start`, `justify-center`, `justify-end`, `justify-between`, `justify-around`, `justify-evenly` | `justifyContent` |
| `self-auto`, `self-start`, `self-center`, `self-end`, `self-stretch`, `self-baseline` | `alignSelf` |
| `relative`, `absolute` | `position` |
| `inset-*`, `inset-x-*`, `inset-y-*`, `top-*`, `right-*`, `bottom-*`, `left-*` | absolute insets (supports negative `-top-1`) |
| `overflow-hidden`, `overflow-scroll`, `overflow-visible` | `overflow` |

## Spacing & sizing

Standard Tailwind 4 px scale: `0` (0), `px` (1), `0.5` (2), `1` (4), `1.5` (6),
`2` (8), `2.5` (10), `3` (12), `3.5` (14), `4` (16), `5` (20), `6` (24), `7` (28),
`8` (32), `9` (36), `10` (40), `11` (44), `12` (48), `14` (56), `16` (64),
`20` (80), `24` (96), `28` (112), `32` (128), `36` (144), `40` (160), `44` (176),
`48` (192), `56` (224), `64` (256), `72` (288), `80` (320), `96` (384).

Sizing also supports `full` (`"100%"`), `auto`, fractions (`1/2`, `1/3`, `2/3`,
`1/4`, `3/4`), and arbitrary values (`w-[120px]`, `h-[58]`, `w-[50%]`).

| prefix | resolved `Style` |
|---|---|
| `p-*`, `px-*`, `py-*`, `pt-*`, `pr-*`, `pb-*`, `pl-*` | `padding*` |
| `m-*`, `mx-*`, `my-*`, `mt-*`, `mr-*`, `mb-*`, `ml-*` | `margin*` (supports negative `-mt-1`) |
| `gap-*`, `gap-x-*`, `gap-y-*` | `gap`, `columnGap`, `rowGap` |
| `w-*`, `h-*`, `size-*` | `width`, `height`, both |
| `min-w-*`, `min-h-*`, `max-w-*`, `max-h-*` | `minWidth`, `minHeight`, `maxWidth`, `maxHeight` |

## Borders & border radius

Per-side borders are supported natively by Taffy layout and Vello paint:

| utilities | resolved `Style` |
|---|---|
| `border`, `border-0`, `border-2`, `border-4`, `border-[1.5px]` | `borderWidth` |
| `border-t`, `border-r`, `border-b`, `border-l` | `borderTop/Right/Bottom/LeftWidth: 1` |
| `border-t-0`, `border-t-2`, `border-b-[2px]` (same for `r`, `b`, `l`) | per-side width |
| `border-{color}`, `border-t-{color}`, `border-b-{color}` (same for `r`, `l`) | uniform or per-side border colour |
| `rounded-none`, `rounded-sm`, `rounded`, `rounded-md`, `rounded-lg`, `rounded-xl`, `rounded-full`, `rounded-[4px]` | `borderRadius` (scaled from `theme.radius`) |

## Typography & opacity

| utilities | resolved `Style` |
|---|---|
| `text-xs` (10), `text-sm` (12), `text-base` (14), `text-lg` (16), `text-xl` (18), `text-2xl` (22), `text-3xl` (28), `text-[13px]` | `fontSize` |
| `font-light` (300), `font-normal` (400), `font-medium` (500), `font-semibold` (600), `font-bold` (700) | `fontWeight` |
| `italic`, `not-italic` | `fontStyle` |
| `font-sans`, `font-mono`, `font-[Futura]` (`_` becomes space) | `fontFamily` |
| `tracking-tight` (-0.5), `tracking-normal` (0), `tracking-wide` (0.5), `tracking-wider` (1), `tracking-widest` (2), `tracking-[1.5px]` | `letterSpacing` |
| `leading-none` (12), `leading-tight` (15), `leading-snug` (17), `leading-normal` (19), `leading-relaxed` (22), `leading-loose` (26), `leading-[20px]` | `lineHeight` |
| `text-left`, `text-center`, `text-right`, `text-justify` | `textAlign` |
| `opacity-0` .. `opacity-100` | `opacity` (`0..1`) |

## Colors, opacity modifiers & arbitrary values

Use `bg-{color}`, `text-{color}`, `border-{color}`, or per-side
`border-{t|r|b|l}-{color}` with:

- **All shadcn semantic tokens:** `background`, `foreground`, `card`,
  `card-foreground`, `popover`, `popover-foreground`, `primary`,
  `primary-foreground`, `secondary`, `secondary-foreground`, `muted`,
  `muted-foreground`, `accent`, `accent-foreground`, `destructive`,
  `destructive-foreground`, `border`, `input`, `ring`.
- **Audio tokens:** `playhead`, `meter-bg`, `meter-low`, `meter-mid`,
  `meter-high`.
- **Core Tailwind palettes:** `white`, `black`, `transparent`, plus
  `slate`, `gray`, `zinc`, `stone`, `red`, `orange`, `amber`, `emerald`,
  `blue`, `violet`.
- **Opacity modifiers:** append `/0`.. `/100` to any colour, e.g.
  `bg-primary/20`, `border-border/50`, `bg-[#e8501c]/40`.
- **Arbitrary values:** `bg-[#f4f1ea]`, `text-[#1d1c19]`, `border-[#18181b]`,
  `w-[120px]`, `p-[6px]`, `rounded-[2px]`, `text-[13px]`.

## State variants

`Pressable` (and `Button`, `Toggle`) evaluates interaction variants on hover,
press, and focus:

- `hover:*` — applied while the pointer is inside the node.
- `active:*` — applied while the primary mouse button is pressed on the node.
- `focus:*` — applied while the node holds keyboard focus (`TextInput` also
  resolves `focus:*`).

```tsx
<Pressable className="px-3 h-7 rounded bg-secondary border border-border hover:bg-accent active:bg-primary focus:border-ring">
  <Text className="text-xs text-foreground">Click</Text>
</Pressable>
```

## Direct `Style` objects

For dynamic geometry (such as clip rectangles from `geometry.clips`), pass a
`Style` object or array via `style`. It composes cleanly with `className`:

```tsx
<View className="rounded-sm border border-border" style={{ position: "absolute", left: r.x, top: r.y, width: r.w, height: r.h }} />
```
