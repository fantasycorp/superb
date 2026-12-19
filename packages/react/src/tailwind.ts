// Tailwind classes on @fantasycorp/superb elements. Tailwind itself compiles the
// classes (superb-editor runs it on the bundle, see build.ts); sheet.ts
// applies its CSS. This file is the API components use: cn, cva, tw and
// the useTw hook, and the window size breakpoints are matched against.

import { useSyncExternalStore } from "react";
import type { Style } from "./host";
import { band, generation, resolveClasses } from "./sheet";
import { themeVars, useTheme, type Theme } from "./theme";

export type ClassValue = string | number | boolean | null | undefined | readonly ClassValue[];

/** Joins class names, skipping falsy values (like clsx / shadcn cn). */
export function cn(...inputs: ClassValue[]): string {
  const out: string[] = [];
  const push = (v: ClassValue) => {
    if (!v || typeof v === "boolean") return;
    if (Array.isArray(v)) {
      for (const item of v) push(item);
    } else {
      const s = String(v).trim();
      if (s) out.push(s);
    }
  };
  for (const input of inputs) push(input);
  return out.join(" ");
}

/** Small class-variance-authority helper for shadcn-style component variants. */
export function cva<V extends Record<string, Record<string, string>>>(
  base: string,
  config?: { variants?: V; defaultVariants?: { [K in keyof V]?: keyof V[K] } },
) {
  return (props?: { [K in keyof V]?: keyof V[K] } & { className?: string }): string => {
    const parts: ClassValue[] = [base];
    const variants = config?.variants;
    if (variants) {
      for (const key of Object.keys(variants) as (keyof V)[]) {
        const chosen = props?.[key] ?? config?.defaultVariants?.[key];
        if (chosen !== undefined) parts.push(variants[key][chosen as string]);
      }
    }
    if (props?.className) parts.push(props.className);
    return cn(...parts);
  };
}

/** What `hover:`, `active:`, `focus:` and `disabled:` classes look at. */
export type InteractionState = {
  hovered?: boolean;
  pressed?: boolean;
  focused?: boolean;
  disabled?: boolean;
};

/** Applies an opacity (0..1) to a CSS hex or rgb() colour. */
export function withAlpha(color: string, alpha: number): string {
  const a = Math.max(0, Math.min(1, alpha));
  if (color === "transparent") return color;
  const h = color.startsWith("#") ? color.slice(1) : null;
  if (h) {
    const byte = Math.round(a * 255)
      .toString(16)
      .padStart(2, "0");
    if (h.length === 3) return "#" + h[0] + h[0] + h[1] + h[1] + h[2] + h[2] + byte;
    if (h.length === 6) return "#" + h + byte;
    if (h.length === 8) return "#" + h.slice(0, 6) + byte;
  }
  const m = color.match(/^rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/i);
  if (m) return "rgba(" + m[1] + "," + m[2] + "," + m[3] + "," + Number(a.toFixed(3)) + ")";
  return color;
}

// ---- the window size ----------------------------------------------------

let viewport = { width: 0, height: 0 };
const listeners = new Set<() => void>();

/** The window's size in logical pixels, as the renderer last said
 * (its `resize` event). Breakpoint classes (`sm:`, `md:`) match against it. */
export function viewportSize(): { width: number; height: number } {
  return viewport;
}

/** Sets the window size; components whose breakpoint classes change with
 * it render again. The host calls this on the renderer's `resize` event. */
export function setViewport(width: number, height: number): void {
  const before = band(viewport.width);
  const turned = viewport.height > viewport.width !== height > width;
  viewport = { width, height };
  if (band(width) !== before || turned) for (const l of listeners) l();
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};
const snapshot = () => band(viewport.width) * 2 + (viewport.height > viewport.width ? 1 : 0);

// ---- resolving -----------------------------------------------------------

const cache = new WeakMap<Theme, Map<string, Style>>();
let cachedGeneration = -1;

/** The style Tailwind classes give an element under `theme`, in `state`,
 * at the current window size. Outside a component; components use [useTw]. */
export function tw(className: string | undefined, theme: Theme, state?: InteractionState): Style {
  if (!className) return {};
  if (cachedGeneration !== generation) {
    cachedGeneration = generation;
    for (const t of known) cache.delete(t);
    known.clear();
  }
  const key =
    className +
    "|" +
    (state?.hovered ? "h" : "") +
    (state?.pressed ? "p" : "") +
    (state?.focused ? "f" : "") +
    (state?.disabled ? "d" : "") +
    "|" +
    snapshot();
  let byTheme = cache.get(theme);
  if (!byTheme) {
    byTheme = new Map();
    cache.set(theme, byTheme);
    known.add(theme);
  }
  const hit = byTheme.get(key);
  if (hit) return hit;
  const { vars, dark } = themeVars(theme);
  const out = resolveClasses(className, { ...state, dark, vars, width: viewport.width, height: viewport.height });
  if (byTheme.size > 4000) byTheme.clear();
  byTheme.set(key, out);
  return out;
}
const known = new Set<Theme>();

/** The active theme, for a component that styles with [tw]: it renders
 * again when the window crosses one of the app's breakpoints. */
export function useTailwindTheme(): Theme {
  useSyncExternalStore(subscribe, snapshot, snapshot);
  return useTheme();
}

/** [tw] in a component: the active theme, and a render again when the
 * window crosses one of the app's breakpoints. */
export function useTw(className: string | undefined, state?: InteractionState): Style | undefined {
  const theme = useTheme();
  useSyncExternalStore(subscribe, snapshot, snapshot);
  return className ? tw(className, theme, state) : undefined;
}
