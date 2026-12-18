// shadcn/ui-extended semantic theme tokens for @superb/react.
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
  },
};

const ThemeContext = createContext<Theme>(themes.dark);

/** Provides a theme (or partial overrides merged onto the current theme)
 * to all @superb/react primitives and components underneath. */
export function ThemeProvider({ theme, children }: { theme: Theme | Partial<Theme>; children?: ReactNode }) {
  const parent = useContext(ThemeContext);
  const value: Theme = theme === themes.dark || theme === themes.hardware ? (theme as Theme) : { ...parent, ...theme };
  return createElement(ThemeContext.Provider, { value }, children);
}

/** The active theme (default: themes.dark). */
export const useTheme = (): Theme => useContext(ThemeContext);
