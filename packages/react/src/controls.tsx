// Controls a plugin and a DAW both use: buttons, a toggle, a meter, and the
// state of a drag. Each reads the active theme and takes Tailwind className
// and style overrides.

import { createElement, useState } from "react";
import { Pressable, Text } from "./components";
import type { Edge, StyleProp } from "./host";
import { cn, cva, tw, useTailwindTheme } from "./tailwind";

/** A local value that follows a drag before the session answers. */
export function useDrag(value: number, g: { begin(): void; set(v: number): void; end(): void }) {
  const [drag, setDrag] = useState<number | null>(null);
  return {
    value: drag ?? value,
    onBegin: () => {
      setDrag(value);
      g.begin();
    },
    onChange: (v: number) => {
      setDrag(v);
      g.set(v);
    },
    onEnd: () => {
      setDrag(null);
      g.end();
    },
  };
}

export type MeterProps = { className?: string; style?: StyleProp } & (
  | {
      /** The track to show. Leave it out in a plugin editor: the meter
       * shows the plugin's output. */
      track?: number;
      colors?: [string, string, string];
      meter?: undefined;
    }
  | {
      /** One of the plugin's own meters, from `meters` in `params.gen.ts`. */
      meter: { readonly index: number };
      /** The value where the bar is empty (0 by default). */
      min?: number;
      /** The value where it is full. */
      max: number;
      /** The edge it fills from: by default the bottom, or the left when it
       * is wider than tall. A gain-reduction meter hangs from the top. */
      from?: Edge;
      /** The bar's colour: the theme's `meterMid` by default. */
      color?: string;
    }
);

/** A track's level, left and right, drawn by Rust from the high-rate frame
 * (-60 to +6 dB, falling at 24 dB a second). Vertical when taller than wide.
 * Band colours come from the active theme unless overridden by `colors`.
 *
 * In a plugin editor, `meter` shows one of the plugin's own meters instead,
 * as one bar from `min` to `max`: a compressor's gain reduction is
 * `<Meter meter={meters.reduction} max={20} from="top" />`. */
export function Meter({ className, style, ...p }: MeterProps) {
  const theme = useTailwindTheme();
  if (p.meter) {
    return createElement("meter", {
      meter: p.meter.index,
      range: [p.min ?? 0, p.max],
      from: p.from,
      fill: p.color ?? theme.meterMid,
      style: [
        { width: 8, height: 100, backgroundColor: theme.meterBackground, borderRadius: Math.max(0, theme.radius - 2) },
        className ? tw(className, theme) : undefined,
        style,
      ],
    });
  }
  const { track = 0, colors } = p;
  return createElement("meter", {
    track,
    meterColors: colors ?? [theme.meterLow, theme.meterMid, theme.meterHigh],
    style: [
      { width: 8, height: 100, backgroundColor: theme.meterBackground, borderRadius: Math.max(0, theme.radius - 2) },
      className ? tw(className, theme) : undefined,
      style,
    ],
  });
}

/** A small toggle: lit in its colour when on. */
export function Toggle({
  label,
  on,
  colour,
  onPress,
  size = 24,
  className,
  style,
}: {
  label: string;
  on: boolean;
  colour?: string;
  onPress: () => void;
  size?: number;
  className?: string;
  style?: StyleProp;
}) {
  const theme = useTailwindTheme();
  const lit = colour ?? theme.primary;
  return (
    <Pressable
      onPress={onPress}
      className={cn(
        "items-center justify-center rounded-sm border border-border",
        !on && "bg-secondary hover:bg-accent active:bg-accent",
        className,
      )}
      style={[{ width: size, height: size, ...(on ? { backgroundColor: lit } : {}) }, style]}
    >
      <Text className="font-mono text-[11px] font-bold" style={{ color: on ? theme.primaryForeground : theme.secondaryForeground }}>
        {label}
      </Text>
    </Pressable>
  );
}

export type ButtonVariant = "default" | "secondary" | "outline" | "ghost" | "destructive";

const buttonVariants = cva("px-2.5 h-7 rounded items-center justify-center border", {
  variants: {
    variant: {
      default: "bg-primary border-border hover:bg-primary/85 active:bg-primary/75",
      secondary: "bg-secondary border-border hover:bg-accent active:bg-accent",
      outline: "bg-card border-border hover:bg-muted active:bg-accent",
      ghost: "bg-transparent border-transparent hover:bg-accent active:bg-accent",
      destructive: "bg-destructive border-border hover:bg-destructive/85 active:bg-destructive/75",
    },
  },
  defaultVariants: { variant: "secondary" },
});

/** A shadcn-style text button. */
export function Button({
  label,
  onPress,
  on = false,
  colour,
  variant,
  width,
  className,
  style,
}: {
  label: string;
  onPress: () => void;
  on?: boolean;
  colour?: string;
  variant?: ButtonVariant;
  width?: number;
  className?: string;
  style?: StyleProp;
}) {
  const theme = useTailwindTheme();
  const resolved: ButtonVariant = variant ?? (on ? "default" : "secondary");
  const fg =
    on || resolved === "default"
      ? theme.primaryForeground
      : resolved === "destructive"
        ? theme.destructiveForeground
        : theme.foreground;
  return (
    <Pressable
      onPress={onPress}
      className={buttonVariants({ variant: resolved, className })}
      style={[width ? { width } : undefined, on && colour ? { backgroundColor: colour } : undefined, style]}
    >
      <Text className="font-mono text-xs font-semibold" style={{ color: fg }}>
        {label}
      </Text>
    </Pressable>
  );
}
