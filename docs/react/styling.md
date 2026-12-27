# Styling

Tailwind classes on every component: how they work here, and which ones the renderer draws.

Every `@fantasycorp/superb` primitive and component takes `className` (Tailwind
classes) and `style` (React Native-style objects or arrays). When both set
the same property, **`style` wins**.

```tsx
<View className="flex-row items-center gap-2 p-3 bg-card border border-border rounded-md hover:bg-accent sm:p-4">
  <Text className="font-mono text-xs uppercase tracking-wider text-muted-foreground">Bass</Text>
</View>
```

## How it works

Superb doesn't reimplement Tailwind. It uses the real one, version 4:

1. `superb-editor build` (and `dev`) bundles your editor, then runs
   Tailwind over the bundle, the way Tailwind scans source files on the
   web. Tailwind writes the CSS for every class it finds.
2. That CSS goes into the bundle as a table of rules.
3. At runtime each element's classes pick their rules: the cascade,
   `hover:`/`focus:` states, breakpoints and `dark:` are applied, CSS
   variables are filled in from the active theme, `calc()` and colours
   (`oklch()`, `color-mix()`) are worked out, and the result becomes the
   style Superb's renderer lays out with flexbox and draws.

So Tailwind's class names, scale, palette, arbitrary values
(`w-[92px]`, `bg-[#f4f1ea]`, `text-[13px]`), opacity modifiers
(`bg-primary/20`) and your own `@theme` all work as documented on
[tailwindcss.com](https://tailwindcss.com/docs). When Tailwind is updated,
Superb gets the update too.

As on the web, **write every class out in full** somewhere in your code.
`"bg-" + colour` can't be found; use a map of whole class names instead.

### Your own CSS

Put a `tailwind.css` beside your editor's entry file (or pass
`superb-editor build editor.tsx --css my.css`). It goes after Superb's
preset, so anything Tailwind's CSS can do there works:

```css
@theme {
  --color-brand: oklch(68% 0.19 40);
  --font-display: "Futura", sans-serif;
}

@utility panel {
  background-color: var(--color-card);
  border: 1px solid var(--color-border);
  border-radius: var(--radius-md);
  padding: 12px;
}
```

`bg-brand`, `font-display` and `panel` now work like any other class.

### Other bundlers and tests

`@fantasycorp/superb/build` is the build step on its own (Bun or Node):

```ts
import { tailwind, withTailwind } from "@fantasycorp/superb/build";

const bundle = await withTailwind(js, { css });   // the sheet in front of a bundle
const sheet = await tailwind({ text: source });   // or just the sheet
```

In tests, install a sheet before rendering: `installSheet(await tailwind({ text }))`.

## Theme tokens

Superb's preset maps the shadcn/ui token names to the active
[`Theme`](theming.md), at runtime. Switching themes doesn't need a
rebuild:

- colours: `background`, `foreground`, `card`, `popover`, `primary`,
  `secondary`, `muted`, `accent`, `destructive` (each with
  `-foreground`), `border`, `input`, `ring`, plus `playhead`,
  `meter-low`, `meter-mid`, `meter-high`, `meter-bg`, `track-1` …
  `track-8`, for every colour utility (`bg-`, `text-`, `border-`,
  `ring-`, `shadow-`, `from-` …);
- `rounded`, `rounded-sm` … `rounded-3xl` from `theme.radius`;
- `font-sans` and `font-mono` from `theme.fontSans` and `theme.fontMono`;
- `dark:` from `theme.scheme`.

## What gets drawn

| Tailwind writes | Superb draws |
|---|---|
| `display: flex / none / block` | flex layout (block is a flex column), hidden |
| flex direction, wrap, grow, shrink, basis, `align-*`, `justify-*`, `gap` | as in CSS flexbox |
| `width`, `height`, `min-*`, `max-*`, `size-*`, `aspect-ratio` | px, %, `auto` |
| `margin`, `padding` (all sides, `-x`, `-y`, single sides) | px, %, `auto` |
| `position: relative / absolute`, `inset`, `top`/`right`/`bottom`/`left` | |
| `overflow` | hidden, visible, scroll |
| border width and colour (all sides or one), `border-radius` | |
| `background-color`, `linear-gradient` (`bg-linear-*`, `from-`/`via-`/`to-`) | |
| `color`, `font-size`, `font-weight`, `font-family`, `font-style`, `line-height`, `letter-spacing`, `text-align`, `text-transform` | |
| `opacity`, `visibility: hidden` | |
| `box-shadow` (`shadow-*`, `ring-*`) | the first visible layer: offset, blur, spread, colour |
| `translate` (px), `scale`, `rotate` | drawn transformed; layout and clicks use the untransformed box |

Not drawn, with a development warning naming the class: grid
(`grid-cols-*`), radius on single corners (`rounded-t-md`), `translate`
in % (`-translate-y-1/2`), skew and 3D transforms, `background-image:
url()`, filters (`blur-*`), `fill-*` and `stroke-*` (give a `Path` its
`fill` and `stroke` props), text truncation with an ellipsis. Web-only
classes are accepted without a word: transitions, animations, `cursor-*`,
`select-none`, `outline-*`, `z-*`, `whitespace-*`.

## Variants

| variant | applies when |
|---|---|
| `hover:` | the pointer is over a `Pressable` (`Button`, `Toggle` …) |
| `active:` | the primary button is held on it |
| `focus:`, `focus-visible:`, `focus-within:` | it holds keyboard focus (`Pressable`, `TextInput`) |
| `disabled:` | a `Pressable` is `disabled` |
| `sm:` `md:` `lg:` `xl:` `2xl:`, `max-*:`, `min-[…]:` | the editor window is that wide (the renderer reports its size) |
| `dark:` | the theme's `scheme` is `"dark"` |
| `portrait:`, `landscape:` | the window is taller than wide, or not |
| `motion-safe:` | always; `motion-reduce:` and `print:` never |

Not supported (they warn): `group-*`, `peer-*`, `*:`, `first:`/`last:`/
`odd:`, `aria-*`, `data-*`, `placeholder:`, `before:`/`after:` and
container queries (`@sm:`). These depend on other elements in the page,
which the renderer doesn't match.

```tsx
<Pressable className="px-3 h-7 rounded bg-secondary border border-border hover:bg-accent active:bg-primary focus:ring-2 focus:ring-ring">
  <Text className="text-xs text-foreground">Click</Text>
</Pressable>
```

## Helpers: `cn`, `cva`, `tw`, `useTw`

- **`cn(...inputs)`** joins class names, flattens arrays and skips falsy
  values, like shadcn/ui's `cn`:

```tsx
import { cn, View } from "@fantasycorp/superb";

function Card({ active, className }: { active?: boolean; className?: string }) {
  return <View className={cn("p-2 rounded bg-card border", active ? "border-primary" : "border-border", className)} />;
}
```

- **`cva(base, { variants, defaultVariants })`** builds shadcn-style
  variant classes:

```tsx
import { cva, Pressable, Text } from "@fantasycorp/superb";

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

- **`useTw(className, state?)`** gives the `Style` classes make, in a
  component of your own; it renders again when the window crosses a
  breakpoint. **`tw(className, theme, state?)`** is the same outside a
  component.
- **`withAlpha(color, alpha)`** applies an opacity (`0..1`) to a hex or
  `rgb()` colour.

## Development warnings

A development build (`superb-editor dev`) prints one warning per class
that has no effect, saying why: Tailwind made no CSS for it (a typo, or a
class put together at runtime), its variant isn't supported, or Superb
can't draw a property it sets. `superb-editor build` leaves the warnings
out.

## Direct `Style` objects

For dynamic geometry (such as clip rectangles from `geometry.clips`), pass a
`Style` object or array via `style`. It composes with `className`:

```tsx
<View className="rounded-sm border border-border" style={{ position: "absolute", left: r.x, top: r.y, width: r.w, height: r.h }} />
```
