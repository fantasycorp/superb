// Tailwind-style utility className resolver for @superb/react.
// Maps utility classes to Style objects using the active shadcn-extended
// Theme, with hover:/active:/focus: variants, opacity modifiers (bg-primary/20),
// arbitrary values (w-[120px], bg-[#f4f1ea], text-[13px]) and per-theme caching.

import type { Dim, Style } from "./host";
import type { Theme } from "./theme";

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

export type InteractionState = {
  hovered?: boolean;
  pressed?: boolean;
  focused?: boolean;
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

const PALETTE: Record<string, Record<string, string>> = {
  slate: { "50": "#f8fafc", "100": "#f1f5f9", "200": "#e2e8f0", "300": "#cbd5e1", "400": "#94a3b8", "500": "#64748b", "600": "#475569", "700": "#334155", "800": "#1e293b", "900": "#0f172a", "950": "#020617" },
  gray: { "50": "#f9fafb", "100": "#f3f4f6", "200": "#e5e7eb", "300": "#d1d5db", "400": "#9ca3af", "500": "#6b7280", "600": "#4b5563", "700": "#374151", "800": "#1f2937", "900": "#111827", "950": "#030712" },
  zinc: { "50": "#fafafa", "100": "#f4f4f5", "200": "#e4e4e7", "300": "#d4d4d8", "400": "#a1a1aa", "500": "#71717a", "600": "#52525b", "700": "#3f3f46", "800": "#27272a", "900": "#18181b", "950": "#09090b" },
  stone: { "50": "#fafaf9", "100": "#f5f5f4", "200": "#e7e5e4", "300": "#d6d3d1", "400": "#a8a29e", "500": "#78716c", "600": "#57534e", "700": "#44403c", "800": "#292524", "900": "#1c1917", "950": "#0c0a09" },
  red: { "100": "#fee2e2", "200": "#fecaca", "400": "#f87171", "500": "#ef4444", "600": "#dc2626", "700": "#b91c1c", "900": "#7f1d1d" },
  orange: { "100": "#ffedd5", "200": "#fed7aa", "400": "#fb923c", "500": "#f97316", "600": "#ea580c", "700": "#c2410c", "900": "#7c2d12" },
  amber: { "100": "#fef3c7", "200": "#fde68a", "400": "#fbbf24", "500": "#f59e0b", "600": "#d97706", "700": "#b45309", "900": "#78350f" },
  emerald: { "100": "#d1fae5", "200": "#a7f3d0", "400": "#34d399", "500": "#10b981", "600": "#059669", "700": "#047857", "900": "#064e3b" },
  blue: { "100": "#dbeafe", "200": "#bfdbfe", "400": "#60a5fa", "500": "#3b82f6", "600": "#2563eb", "700": "#1d4ed8", "900": "#1e3a8a" },
  violet: { "100": "#ede9fe", "200": "#ddd6fe", "400": "#a78bfa", "500": "#8b5cf6", "600": "#7c3aed", "700": "#6d28d9", "900": "#4c1d95" },
};

const SPACING: Record<string, number> = {
  "0": 0,
  px: 1,
  "0.5": 2,
  "1": 4,
  "1.5": 6,
  "2": 8,
  "2.5": 10,
  "3": 12,
  "3.5": 14,
  "4": 16,
  "5": 20,
  "6": 24,
  "7": 28,
  "8": 32,
  "9": 36,
  "10": 40,
  "11": 44,
  "12": 48,
  "14": 56,
  "16": 64,
  "20": 80,
  "24": 96,
  "28": 112,
  "32": 128,
  "36": 144,
  "40": 160,
  "44": 176,
  "48": 192,
  "56": 224,
  "64": 256,
  "72": 288,
  "80": 320,
  "96": 384,
};

const FRACTIONS: Record<string, Dim> = {
  full: "100%",
  auto: "auto",
  "1/2": "50%",
  "1/3": "33.3333%",
  "2/3": "66.6667%",
  "1/4": "25%",
  "3/4": "75%",
};

const TEXT_SIZES: Record<string, number> = {
  xs: 10,
  sm: 12,
  base: 14,
  lg: 16,
  xl: 18,
  "2xl": 22,
  "3xl": 28,
};

const FONT_WEIGHTS: Record<string, Style["fontWeight"]> = {
  light: "300",
  normal: "400",
  medium: "500",
  semibold: "600",
  bold: "700",
};

const TRACKING: Record<string, number> = {
  tight: -0.5,
  normal: 0,
  wide: 0.5,
  wider: 1,
  widest: 2,
};

const LEADING: Record<string, number> = {
  none: 12,
  tight: 15,
  snug: 17,
  normal: 19,
  relaxed: 22,
  loose: 26,
};

function parseArbitraryNum(raw: string): number | undefined {
  if (!raw.startsWith("[") || !raw.endsWith("]")) return undefined;
  const inner = raw.slice(1, -1).trim();
  const n = Number(inner.endsWith("px") ? inner.slice(0, -2) : inner);
  return Number.isFinite(n) ? n : undefined;
}

function parseDim(raw: string, negative = false): Dim | undefined {
  if (raw in FRACTIONS) return FRACTIONS[raw];
  if (raw in SPACING) return negative ? -SPACING[raw] : SPACING[raw];
  if (raw.startsWith("[") && raw.endsWith("]")) {
    const inner = raw.slice(1, -1).trim();
    if (inner === "auto") return "auto";
    if (inner.endsWith("%")) return inner as Dim;
    const n = Number(inner.endsWith("px") ? inner.slice(0, -2) : inner);
    if (Number.isFinite(n)) return negative ? -n : n;
  }
  return undefined;
}

function parseNum(raw: string, negative = false): number | undefined {
  if (raw in SPACING) return negative ? -SPACING[raw] : SPACING[raw];
  const n = parseArbitraryNum(raw);
  return n === undefined ? undefined : negative ? -n : n;
}

function resolveColor(token: string, theme: Theme): string | undefined {
  let base = token;
  let alpha: number | undefined;
  const slash = token.lastIndexOf("/");
  if (slash > 0) {
    const pct = Number(token.slice(slash + 1));
    if (Number.isFinite(pct)) {
      base = token.slice(0, slash);
      alpha = pct / 100;
    }
  }
  let color: string | undefined;
  switch (base) {
    case "background": color = theme.background; break;
    case "foreground": color = theme.foreground; break;
    case "card": color = theme.card; break;
    case "card-foreground": color = theme.cardForeground; break;
    case "popover": color = theme.popover; break;
    case "popover-foreground": color = theme.popoverForeground; break;
    case "primary": color = theme.primary; break;
    case "primary-foreground": color = theme.primaryForeground; break;
    case "secondary": color = theme.secondary; break;
    case "secondary-foreground": color = theme.secondaryForeground; break;
    case "muted": color = theme.muted; break;
    case "muted-foreground": color = theme.mutedForeground; break;
    case "accent": color = theme.accent; break;
    case "accent-foreground": color = theme.accentForeground; break;
    case "destructive": color = theme.destructive; break;
    case "destructive-foreground": color = theme.destructiveForeground; break;
    case "border": color = theme.border; break;
    case "input": color = theme.input; break;
    case "ring": color = theme.ring; break;
    case "playhead": color = theme.playhead; break;
    case "meter-bg": color = theme.meterBackground; break;
    case "meter-low": color = theme.meterLow; break;
    case "meter-mid": color = theme.meterMid; break;
    case "meter-high": color = theme.meterHigh; break;
    case "white": color = "#ffffff"; break;
    case "black": color = "#000000"; break;
    case "transparent": color = "transparent"; break;
    default: {
      if (base.startsWith("[") && base.endsWith("]")) {
        const inner = base.slice(1, -1).trim();
        if (inner.startsWith("#") || inner.startsWith("rgb")) color = inner;
      } else {
        const dash = base.lastIndexOf("-");
        if (dash > 0) {
          const fam = PALETTE[base.slice(0, dash)];
          if (fam) color = fam[base.slice(dash + 1)];
        }
      }
    }
  }
  if (!color) return undefined;
  return alpha === undefined ? color : withAlpha(color, alpha);
}

function applyToken(out: Style, rawToken: string, theme: Theme): void {
  const negative = rawToken.startsWith("-");
  const token = negative ? rawToken.slice(1) : rawToken;

  // Layout / flex / positioning / overflow
  switch (token) {
    case "flex": out.display = "flex"; return;
    case "hidden": out.display = "none"; return;
    case "flex-row": out.flexDirection = "row"; return;
    case "flex-col": out.flexDirection = "column"; return;
    case "flex-row-reverse": out.flexDirection = "row-reverse"; return;
    case "flex-col-reverse": out.flexDirection = "column-reverse"; return;
    case "flex-wrap": out.flexWrap = "wrap"; return;
    case "flex-nowrap": out.flexWrap = "nowrap"; return;
    case "flex-1": out.flex = 1; return;
    case "flex-auto": out.flexGrow = 1; out.flexShrink = 1; out.flexBasis = "auto"; return;
    case "flex-none": out.flexGrow = 0; out.flexShrink = 0; return;
    case "grow": out.flexGrow = 1; return;
    case "grow-0": out.flexGrow = 0; return;
    case "shrink": out.flexShrink = 1; return;
    case "shrink-0": out.flexShrink = 0; return;
    case "items-start": out.alignItems = "flex-start"; return;
    case "items-center": out.alignItems = "center"; return;
    case "items-end": out.alignItems = "flex-end"; return;
    case "items-stretch": out.alignItems = "stretch"; return;
    case "items-baseline": out.alignItems = "baseline"; return;
    case "justify-start": out.justifyContent = "flex-start"; return;
    case "justify-center": out.justifyContent = "center"; return;
    case "justify-end": out.justifyContent = "flex-end"; return;
    case "justify-between": out.justifyContent = "space-between"; return;
    case "justify-around": out.justifyContent = "space-around"; return;
    case "justify-evenly": out.justifyContent = "space-evenly"; return;
    case "self-auto": out.alignSelf = "auto"; return;
    case "self-start": out.alignSelf = "flex-start"; return;
    case "self-center": out.alignSelf = "center"; return;
    case "self-end": out.alignSelf = "flex-end"; return;
    case "self-stretch": out.alignSelf = "stretch"; return;
    case "self-baseline": out.alignSelf = "baseline"; return;
    case "relative": out.position = "relative"; return;
    case "absolute": out.position = "absolute"; return;
    case "overflow-hidden": out.overflow = "hidden"; return;
    case "overflow-scroll": out.overflow = "scroll"; return;
    case "overflow-visible": out.overflow = "visible"; return;
    case "italic": out.fontStyle = "italic"; return;
    case "not-italic": out.fontStyle = "normal"; return;
    case "font-sans": if (theme.fontSans) out.fontFamily = theme.fontSans; return;
    case "font-mono": if (theme.fontMono) out.fontFamily = theme.fontMono; return;
    case "text-left": out.textAlign = "left"; return;
    case "text-center": out.textAlign = "center"; return;
    case "text-right": out.textAlign = "right"; return;
    case "text-justify": out.textAlign = "justify"; return;
    case "border": out.borderWidth = 1; return;
    case "border-t": out.borderTopWidth = 1; return;
    case "border-r": out.borderRightWidth = 1; return;
    case "border-b": out.borderBottomWidth = 1; return;
    case "border-l": out.borderLeftWidth = 1; return;
    case "rounded-none": out.borderRadius = 0; return;
    case "rounded-sm": out.borderRadius = Math.max(0, theme.radius - 2); return;
    case "rounded": out.borderRadius = theme.radius; return;
    case "rounded-md": out.borderRadius = theme.radius + 2; return;
    case "rounded-lg": out.borderRadius = theme.radius + 4; return;
    case "rounded-xl": out.borderRadius = theme.radius + 8; return;
    case "rounded-full": out.borderRadius = 9999; return;
  }

  // Prefixed utilities
  const dash = token.indexOf("-");
  if (dash < 1) return;
  const head = token.slice(0, dash);
  const rest = token.slice(dash + 1);

  switch (head) {
    case "p": { const v = parseDim(rest); if (v !== undefined) out.padding = v; return; }
    case "px": { const v = parseDim(rest); if (v !== undefined) out.paddingHorizontal = v; return; }
    case "py": { const v = parseDim(rest); if (v !== undefined) out.paddingVertical = v; return; }
    case "pt": { const v = parseDim(rest); if (v !== undefined) out.paddingTop = v; return; }
    case "pr": { const v = parseDim(rest); if (v !== undefined) out.paddingRight = v; return; }
    case "pb": { const v = parseDim(rest); if (v !== undefined) out.paddingBottom = v; return; }
    case "pl": { const v = parseDim(rest); if (v !== undefined) out.paddingLeft = v; return; }
    case "m": { const v = parseDim(rest, negative); if (v !== undefined) out.margin = v; return; }
    case "mx": { const v = parseDim(rest, negative); if (v !== undefined) out.marginHorizontal = v; return; }
    case "my": { const v = parseDim(rest, negative); if (v !== undefined) out.marginVertical = v; return; }
    case "mt": { const v = parseDim(rest, negative); if (v !== undefined) out.marginTop = v; return; }
    case "mr": { const v = parseDim(rest, negative); if (v !== undefined) out.marginRight = v; return; }
    case "mb": { const v = parseDim(rest, negative); if (v !== undefined) out.marginBottom = v; return; }
    case "ml": { const v = parseDim(rest, negative); if (v !== undefined) out.marginLeft = v; return; }
    case "w": { const v = parseDim(rest); if (v !== undefined) out.width = v; return; }
    case "h": { const v = parseDim(rest); if (v !== undefined) out.height = v; return; }
    case "size": { const v = parseDim(rest); if (v !== undefined) { out.width = v; out.height = v; } return; }
    case "top": { const v = parseDim(rest, negative); if (v !== undefined) out.top = v; return; }
    case "right": { const v = parseDim(rest, negative); if (v !== undefined) out.right = v; return; }
    case "bottom": { const v = parseDim(rest, negative); if (v !== undefined) out.bottom = v; return; }
    case "left": { const v = parseDim(rest, negative); if (v !== undefined) out.left = v; return; }
    case "inset": {
      if (rest.startsWith("x-")) {
        const v = parseDim(rest.slice(2), negative);
        if (v !== undefined) { out.left = v; out.right = v; }
      } else if (rest.startsWith("y-")) {
        const v = parseDim(rest.slice(2), negative);
        if (v !== undefined) { out.top = v; out.bottom = v; }
      } else {
        const v = parseDim(rest, negative);
        if (v !== undefined) { out.top = v; out.right = v; out.bottom = v; out.left = v; }
      }
      return;
    }
    case "gap": {
      if (rest.startsWith("x-")) {
        const v = parseNum(rest.slice(2));
        if (v !== undefined) out.columnGap = v;
      } else if (rest.startsWith("y-")) {
        const v = parseNum(rest.slice(2));
        if (v !== undefined) out.rowGap = v;
      } else {
        const v = parseNum(rest);
        if (v !== undefined) out.gap = v;
      }
      return;
    }
    case "min": {
      if (rest.startsWith("w-")) { const v = parseDim(rest.slice(2)); if (v !== undefined) out.minWidth = v; }
      else if (rest.startsWith("h-")) { const v = parseDim(rest.slice(2)); if (v !== undefined) out.minHeight = v; }
      return;
    }
    case "max": {
      if (rest.startsWith("w-")) { const v = parseDim(rest.slice(2)); if (v !== undefined) out.maxWidth = v; }
      else if (rest.startsWith("h-")) { const v = parseDim(rest.slice(2)); if (v !== undefined) out.maxHeight = v; }
      return;
    }
    case "bg": {
      const c = resolveColor(rest, theme);
      if (c) out.backgroundColor = c;
      return;
    }
    case "text": {
      if (rest in TEXT_SIZES) { out.fontSize = TEXT_SIZES[rest]; return; }
      const n = parseArbitraryNum(rest);
      if (n !== undefined) { out.fontSize = n; return; }
      const c = resolveColor(rest, theme);
      if (c) out.color = c;
      return;
    }
    case "font": {
      if (rest in FONT_WEIGHTS) { out.fontWeight = FONT_WEIGHTS[rest]; return; }
      if (rest.startsWith("[") && rest.endsWith("]")) out.fontFamily = rest.slice(1, -1).replaceAll("_", " ");
      return;
    }
    case "tracking": {
      if (rest in TRACKING) { out.letterSpacing = TRACKING[rest]; return; }
      const n = parseArbitraryNum(rest);
      if (n !== undefined) out.letterSpacing = negative ? -n : n;
      return;
    }
    case "leading": {
      if (rest in LEADING) { out.lineHeight = LEADING[rest]; return; }
      const n = parseArbitraryNum(rest);
      if (n !== undefined) out.lineHeight = n;
      return;
    }
    case "opacity": {
      const n = Number(rest);
      if (Number.isFinite(n)) out.opacity = Math.max(0, Math.min(1, n / 100));
      return;
    }
    case "rounded": {
      const n = parseArbitraryNum(rest);
      if (n !== undefined) out.borderRadius = n;
      return;
    }
    case "border": {
      // Widths: border-0, border-2, border-4, border-[1.5px]
      if (/^\d+$/.test(rest)) { out.borderWidth = Number(rest); return; }
      const bw = parseArbitraryNum(rest);
      if (bw !== undefined) { out.borderWidth = bw; return; }
      // Per-side: border-t-*, border-r-*, border-b-*, border-l-*
      const side = rest[0];
      if ((side === "t" || side === "r" || side === "b" || side === "l") && rest[1] === "-") {
        const sub = rest.slice(2);
        const wKey = side === "t" ? "borderTopWidth" : side === "r" ? "borderRightWidth" : side === "b" ? "borderBottomWidth" : "borderLeftWidth";
        const cKey = side === "t" ? "borderTopColor" : side === "r" ? "borderRightColor" : side === "b" ? "borderBottomColor" : "borderLeftColor";
        if (/^\d+$/.test(sub)) { out[wKey] = Number(sub); return; }
        const sw = parseArbitraryNum(sub);
        if (sw !== undefined) { out[wKey] = sw; return; }
        const sc = resolveColor(sub, theme);
        if (sc) { out[cKey] = sc; return; }
        return;
      }
      const c = resolveColor(rest, theme);
      if (c) out.borderColor = c;
      return;
    }
  }
}

const cache = new WeakMap<Theme, Map<string, Style>>();

/** Resolves a Tailwind utility className string into a Style object using
 * the active Theme and optional interaction state (hover:/active:/focus:). */
export function tw(className: string | undefined, theme: Theme, state?: InteractionState): Style {
  if (!className) return {};
  const key = state
    ? className + "|" + (state.hovered ? "h" : "") + (state.pressed ? "p" : "") + (state.focused ? "f" : "")
    : className;
  let byTheme = cache.get(theme);
  if (!byTheme) {
    byTheme = new Map();
    cache.set(theme, byTheme);
  }
  const hit = byTheme.get(key);
  if (hit) return hit;

  const out: Style = {};
  const parts = className.trim().split(/\s+/);
  for (const part of parts) {
    if (!part) continue;
    const colon = part.indexOf(":");
    if (colon > 0) {
      const variant = part.slice(0, colon);
      const rest = part.slice(colon + 1);
      if (variant === "hover") {
        if (state?.hovered) applyToken(out, rest, theme);
      } else if (variant === "active") {
        if (state?.pressed) applyToken(out, rest, theme);
      } else if (variant === "focus") {
        if (state?.focused) applyToken(out, rest, theme);
      }
      continue;
    }
    applyToken(out, part, theme);
  }
  if (byTheme.size > 4000) byTheme.clear();
  byTheme.set(key, out);
  return out;
}
