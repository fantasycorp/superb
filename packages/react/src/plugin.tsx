// Plugin components: a device's controls as knobs (auto-laid out, or one
// at a time with Control), a bypass switch for inserts, the track's meter,
// and a chain of a track's devices. Controls come from the bridge
// (instrument parameters, built-in effects, hosted plugins); each knob drag
// is one Param gesture, so one undo step, and log-scaled controls (Hz)
// turn on a log scale.

import { useState } from "react";
import { Knob, Text, View, sendCommand } from "./components";
import { Button, Meter } from "./daw";
import type { StyleProp } from "./host";
import { useDevices } from "./session";
import { cn } from "./tailwind";
import { useTheme } from "./theme";
import type { ControlState } from "../generated/ControlState";
import type { DeviceState } from "../generated/DeviceState";

/** A control's value as 0..1 along its knob (log when it is log). */
export function toKnob(c: Pick<ControlState, "min" | "max" | "log">, v: number): number {
  if (c.max === c.min) return 0;
  if (c.log && c.min > 0) return Math.log(v / c.min) / Math.log(c.max / c.min);
  return (v - c.min) / (c.max - c.min);
}

/** The value at a place along a control's knob. */
export function fromKnob(c: Pick<ControlState, "min" | "max" | "log">, t: number): number {
  const k = Math.min(1, Math.max(0, t));
  if (c.log && c.min > 0) return c.min * Math.pow(c.max / c.min, k);
  return c.min + k * (c.max - c.min);
}

const show = (v: number, unit: string) => {
  const n = Math.abs(v) >= 1000 ? (v / 1000).toFixed(2) + " k" : Math.abs(v) >= 100 ? v.toFixed(0) : Math.abs(v) >= 10 ? v.toFixed(1) : v.toFixed(2);
  return unit ? n + " " + unit : n;
};

/** One control as a knob with its label and value. */
export function Control({
  control: c,
  size = 34,
  color,
  className,
  style,
}: {
  control: ControlState;
  size?: number;
  color?: string;
  className?: string;
  style?: StyleProp;
}) {
  const theme = useTheme();
  const [drag, setDrag] = useState<number | null>(null);
  const send = (gesture: { phase: "begin" } | { phase: "perform"; value: number } | { phase: "end" }) =>
    sendCommand({ type: "param", param: c.param, gesture });
  const value = drag ?? c.value;
  return (
    <View className={cn("w-16 items-center gap-[3px]", className)} style={style}>
      <Knob
        size={size}
        color={color ?? theme.tracks[1] ?? theme.primary}
        value={toKnob(c, value)}
        onBegin={() => {
          setDrag(c.value);
          send({ phase: "begin" });
        }}
        onChange={(t) => {
          const v = fromKnob(c, t);
          setDrag(v);
          send({ phase: "perform", value: v });
        }}
        onEnd={() => {
          setDrag(null);
          send({ phase: "end" });
        }}
      />
      <Text className="text-[10px] font-semibold text-foreground">{c.label}</Text>
      <Text className="font-mono text-[9px] text-muted-foreground">{drag === null ? c.display : show(drag, c.unit)}</Text>
    </View>
  );
}

/** A device's panel: its name, what it is, a bypass switch (inserts), its
 * controls as knobs wrapping into rows, and, with `track`, the track's
 * meter. */
export function DevicePanel({
  device: d,
  track,
  className,
  style,
}: {
  device: DeviceState;
  track?: number;
  className?: string;
  style?: StyleProp;
}) {
  const insert = d.insert;
  return (
    <View
      className={cn("rounded-md bg-card border border-border overflow-hidden", !d.on && "opacity-60", className)}
      style={style}
    >
      <View className="flex-row gap-2 items-center px-2 py-1.5 bg-muted border-b border-border">
        {insert !== null ? (
          <Button label={d.on ? "On" : "Off"} on={d.on} width={44} onPress={() => sendCommand({ type: "device", insert, on: !d.on })} />
        ) : null}
        <Text className="text-[13px] font-semibold text-foreground">{d.name}</Text>
        <Text className="font-mono text-[10px] text-muted-foreground flex-1">
          {d.detail ?? (d.plugin ? "plugin" : insert === null ? "instrument" : "effect")}
        </Text>
      </View>
      <View className="flex-row gap-2 items-end p-2">
        <View className="flex-row flex-wrap gap-1.5 shrink max-w-[280px]">
          {d.controls.length === 0 ? (
            <Text className="font-mono text-[10px] text-muted-foreground">{d.on ? "No controls yet" : "Bypassed"}</Text>
          ) : null}
          {d.controls.map((c, i) => (
            <Control key={i} control={c} />
          ))}
        </View>
        {track !== undefined ? <Meter track={track} className="h-[90px]" /> : null}
      </View>
    </View>
  );
}

/** A track's devices in order, instrument first. */
export function DeviceChain({ track, className, style }: { track: number; className?: string; style?: StyleProp }) {
  const devices = useDevices(track);
  return (
    <View className={cn("flex-row gap-2 items-start", className)} style={style}>
      {devices.length === 0 ? <Text className="text-xs text-muted-foreground">No devices</Text> : null}
      {devices.map((d, i) => (
        <DevicePanel key={d.insert ?? "instrument-" + i} device={d} track={i === devices.length - 1 ? track : undefined} />
      ))}
    </View>
  );
}

/** The plugin's device state when running inside a VST3/AU plugin editor
 * (track 0, first device). Returns `null` before the initial snapshot arrives. */
export function usePlugin(): DeviceState | null {
  return useDevices(0)[0] ?? null;
}

/** One parameter of the current plugin, looked up by label or 0-based index. */
export function usePluginParam(nameOrIndex: string | number): ControlState | undefined {
  const plugin = usePlugin();
  if (!plugin) return undefined;
  return typeof nameOrIndex === "number"
    ? plugin.controls[nameOrIndex]
    : plugin.controls.find((c) => c.label === nameOrIndex);
}
