// shadcn/ui-extended semantic theme tokens for @fantasycorp/superb.
// Core tokens match shadcn/ui (background, foreground, card, primary,
// secondary, muted, accent, destructive, border, input, ring, radius);
// audio tokens extend it for meters, the playhead, track accents and fonts.

import { createContext, createElement, useContext, type ReactNode } from "react";

export type Theme = {
  // shadcn/ui core semantic tokens
  background: string;
  foreground: string;
  card: string;
  cardForeground: string;
  popover: string;
  popoverForeground: string;
  primary: string;
  primaryForeground: string;
  secondary: string;
  secondaryForeground: string;
  muted: string;
  mutedForeground: string;
  accent: string;
  accentForeground: string;
  destructive: string;
  destructiveForeground: string;
  border: string;
  input: string;
  ring: string;
  /** Base corner radius in points (shadcn --radius). */
  radius: number;
  // Audio / DAW extensions
  meterLow: string;
  meterMid: string;
  meterHigh: string;
  meterBackground: string;
  playhead: string;
  tracks: readonly string[];
  fontSans?: string;
  fontMono?: string;
  /** What `dark:` classes follow (default: dark when the background is). */
  scheme?: "light" | "dark";
};

/** Built-in theme presets. */
export const themes: { dark: Theme; hardware: Theme } = {
  dark: {
    background: "#14161c",
    foreground: "#e0e3ea",
    card: "#1c1f27",
    cardForeground: "#e0e3ea",
    popover: "#232733",
    popoverForeground: "#e0e3ea",
    primary: "#3ddc84",
    primaryForeground: "#101216",
    secondary: "#2c3140",
    secondaryForeground: "#e0e3ea",
    muted: "#232733",
    mutedForeground: "#8a90a0",
    accent: "#3a4050",
    accentForeground: "#e0e3ea",
    destructive: "#ff5454",
    destructiveForeground: "#101216",
    border: "#2c3140",
    input: "#15171d",
    ring: "#5b8cff",
    radius: 5,
    meterLow: "#3ddc84",
    meterMid: "#ffc847",
    meterHigh: "#ff5454",
    meterBackground: "#101216",
    playhead: "#ffb347",
    tracks: ["#5b8cff", "#c77dff", "#3ddc84", "#ffb347", "#ff6b8b", "#4dd0e1"],
    scheme: "dark",
  },
  hardware: {
    background: "#d9d3c5",
    foreground: "#1d1c19",
    card: "#ebe6da",
    cardForeground: "#1d1c19",
    popover: "#ebe6da",
    popoverForeground: "#1d1c19",
    primary: "#5f6f2a",
    primaryForeground: "#ebe6da",
    secondary: "#e2dccd",
    secondaryForeground: "#1d1c19",
    muted: "#e2dccd",
    mutedForeground: "#6f6a5f",
    accent: "#cfc8b8",
    accentForeground: "#1d1c19",
    destructive: "#e8501c",
    destructiveForeground: "#ebe6da",
    border: "#1d1c19",
    input: "#e2dccd",
    ring: "#1f45c4",
    radius: 2,
    meterLow: "#5f6f2a",
    meterMid: "#d99026",
    meterHigh: "#e8501c",
    meterBackground: "#26241f",
    playhead: "#e8501c",
    tracks: ["#e8501c", "#1f45c4", "#5f6f2a", "#b8860b", "#8b3a62", "#2b7a78"],
    fontSans: "Helvetica Neue",
    fontMono: "Berkeley Mono",
    scheme: "light",
  },
};

const SANS = "ui-sans-serif, system-ui, sans-serif";
const MONO = "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace";
const kebab = (k: string) => k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
const vars = new WeakMap<Theme, { vars: Record<string, string>; dark: boolean }>();

/** A theme as the CSS variables Tailwind's classes read (`--primary`,
 * `--muted-foreground`, `--radius`, `--track-1` ...), and its scheme. */
export function themeVars(theme: Theme): { vars: Record<string, string>; dark: boolean } {
  let hit = vars.get(theme);
  if (hit) return hit;
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(theme)) if (typeof v === "string") out["--" + kebab(k)] = v;
  out["--theme-radius"] = `${theme.radius}px`;
  theme.tracks.forEach((c, i) => (out[`--track-${i + 1}`] = c));
  out["--theme-font-sans"] = theme.fontSans ?? SANS;
  out["--theme-font-mono"] = theme.fontMono ?? MONO;
  const rgb = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(theme.background);
  const light = rgb ? (0.2126 * parseInt(rgb[1]!, 16) + 0.7152 * parseInt(rgb[2]!, 16) + 0.0722 * parseInt(rgb[3]!, 16)) / 255 : 0;
  hit = { vars: out, dark: theme.scheme ? theme.scheme === "dark" : light < 0.5 };
  vars.set(theme, hit);
  return hit;
}

const ThemeContext = createContext<Theme>(themes.dark);

/** Provides a theme (or partial overrides merged onto the current theme)
 * to all @fantasycorp/superb primitives and components underneath. */
export function ThemeProvider({ theme, children }: { theme: Theme | Partial<Theme>; children?: ReactNode }) {
  const parent = useContext(ThemeContext);
  const value: Theme = theme === themes.dark || theme === themes.hardware ? (theme as Theme) : { ...parent, ...theme };
  return createElement(ThemeContext.Provider, { value }, children);
}

/** The active theme (default: themes.dark). */
export const useTheme = (): Theme => useContext(ThemeContext);
