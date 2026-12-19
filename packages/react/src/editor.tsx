// A plugin's editor: the plugin as the host sends it (a PluginSnapshot on
// every change), read with hooks, and controls bound to its parameters.
// Every value shown is the plugin's own text for it (Param::display in
// Rust); every edit is a gesture the DAW records as one automation pass.
//
//   const drive = useParam(params.drive);   // params from params.gen.ts
//   <Knob param={params.drive} />           // a knob with its name and value
//   <ParamControl param={params.mode} />    // knob, switch or list, as fits
//   <Presets />                             // the plugin's presets
//   <Meter />                               // the plugin's output

import { useSyncExternalStore } from "react";
import { Knob as RawKnob, Text, View, type KnobProps as RawKnobProps } from "./components";
import { Button } from "./daw";
import type { StyleProp } from "./host";
import { sync } from "./host";
import { cn } from "./tailwind";
import { useTheme } from "./theme";
import type { PluginCommand } from "../generated/PluginCommand";
import type { PluginParamState } from "../generated/PluginParamState";
import type { PluginSnapshot } from "../generated/PluginSnapshot";

const g = globalThis as Record<string, any>;

let plugin: PluginSnapshot | null = null;
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => {
  listeners.add(fn);
  return () => void listeners.delete(fn);
};

/** Replaces the plugin the editor shows (the host calls this through
 * __superbPlugin; tests and previews may call it directly). */
export function setPlugin(p: PluginSnapshot | null): void {
  plugin = p;
  sync(() => listeners.forEach((fn) => fn()));
}

// The host hands the plugin over through this entry point: importing
// @fantasycorp/superb is all an editor needs.
g.__superbPlugin = (json: string) => setPlugin(JSON.parse(json) as PluginSnapshot);

/** Sends one command to the plugin. */
export function sendPluginCommand(c: PluginCommand): void {
  (g.__superbSend as ((json: string) => void) | undefined)?.(JSON.stringify(c));
}

const EMPTY: PluginSnapshot = {
  revision: 0,
  name: "",
  vendor: "",
  version: "",
  kind: "effect",
  params: [],
  presets: [],
  preset: null,
  panicked: false,
};

/** The plugin now: its name, parameters, presets. Before the host's first
 * snapshot, an empty plugin (no name, no parameters). */
export function usePlugin(): PluginSnapshot {
  return useSyncExternalStore(subscribe, () => plugin) ?? EMPTY;
}

/** A parameter: its index, its key (`Param::id`), or an entry of the
 * generated `params` table (`params.drive`). */
export type ParamRef = number | string | { readonly index: number };

/** A parameter with its value now, and the gesture that edits it. */
export type BoundParam = PluginParamState & {
  /** The user took hold of the control. */
  begin(): void;
  /** Moves it to `value`, in its unit. */
  set(value: number): void;
  /** Moves it to `normalized` (0..1) along its control. */
  setNormalized(normalized: number): void;
  /** The user let go. */
  end(): void;
  /** Back to its default, as one gesture. */
  reset(): void;
};

const warned = new Set<string>();

function find(p: PluginSnapshot, ref: ParamRef): PluginParamState | undefined {
  if (typeof ref === "number") return p.params[ref];
  if (typeof ref === "string") return p.params.find((x) => x.key === ref || x.name === ref);
  return p.params[ref.index];
}

/** One parameter, bound: read it, and edit it with `begin`, `set`, `end`. */
export function useParam(ref: ParamRef): BoundParam {
  const p = usePlugin();
  const found = find(p, ref);
  if (!found && p.params.length > 0) {
    const name = typeof ref === "object" ? `#${ref.index}` : String(ref);
    if (!warned.has(name)) {
      warned.add(name);
      console.warn(`@fantasycorp/superb: the plugin has no parameter ${name}`);
    }
  }
  const state: PluginParamState = found ?? {
    index: typeof ref === "object" ? ref.index : typeof ref === "number" ? ref : -1,
    key: typeof ref === "string" ? ref : "",
    name: typeof ref === "string" ? ref : "",
    min: 0,
    max: 1,
    default: 0,
    value: 0,
    normalized: 0,
    unit: "",
    steps: 0,
    labels: [],
    display: "",
  };
  const index = state.index;
  return {
    ...state,
    begin: () => sendPluginCommand({ type: "begin", index }),
    set: (value) => sendPluginCommand({ type: "set", index, value }),
    setNormalized: (normalized) => sendPluginCommand({ type: "setNormalized", index, normalized }),
    end: () => sendPluginCommand({ type: "end", index }),
    reset: () => sendPluginCommand({ type: "reset", index }),
  };
}

/** The plugin's presets, the one last loaded, and a way to load one. */
export function usePresets(): { names: string[]; current: number | null; load(index: number): void } {
  const p = usePlugin();
  return {
    names: p.presets,
    current: p.preset,
    load: (index) => sendPluginCommand({ type: "preset", index }),
  };
}

/** A knob bound to a parameter, with its name above and its value below. */
export type ParamKnobProps = {
  param: ParamRef;
  size?: number;
  color?: string;
  /** Hide the name and value. */
  bare?: boolean;
  className?: string;
  style?: StyleProp;
};

function ParamKnob({ param, size = 46, color, bare, className, style }: ParamKnobProps) {
  const theme = useTheme();
  const p = useParam(param);
  const knob = (
    <RawKnob
      size={size}
      color={color ?? theme.primary}
      value={p.normalized}
      onBegin={p.begin}
      onChange={(t) => p.setNormalized(t)}
      onEnd={p.end}
    />
  );
  if (bare) return knob;
  return (
    <View className={cn("items-center gap-1", className)} style={style}>
      <Text className="text-[10px] font-semibold text-foreground">{p.name}</Text>
      {knob}
      <Text className="font-mono text-[9px] text-muted-foreground">{p.display}</Text>
    </View>
  );
}

/** A knob: give it `param` and it is bound to that parameter of the plugin
 * (name, value text, gestures); give it `value`
 * and handlers and it is a plain knob. */
export type KnobProps = RawKnobProps | ParamKnobProps;

export function Knob(props: KnobProps) {
  if ("param" in props && props.param !== undefined) return <ParamKnob {...props} />;
  return <RawKnob {...(props as RawKnobProps)} />;
}

/** The control that fits a parameter: a switch for an on/off one, a
 * button that steps through a list, a knob for the rest. */
export function ParamControl({ param, className, style, size }: { param: ParamRef; className?: string; style?: StyleProp; size?: number }) {
  const p = useParam(param);
  if (p.steps >= 1 && p.labels.length === p.steps + 1) {
    const at = Math.round((p.value - p.min) / ((p.max - p.min) / p.steps || 1));
    const next = at >= p.steps ? p.min : p.min + ((at + 1) * (p.max - p.min)) / p.steps;
    return (
      <View className={cn("items-center gap-1", className)} style={style}>
        <Text className="text-[10px] font-semibold text-foreground">{p.name}</Text>
        <Button
          label={p.display}
          on={p.steps === 1 && at === 1}
          onPress={() => {
            p.begin();
            p.set(next);
            p.end();
          }}
        />
      </View>
    );
  }
  return <ParamKnob param={param} className={className} style={style} size={size} />;
}

/** Every parameter of the plugin, each as the control that fits it. */
export function ParamControls({ className, style }: { className?: string; style?: StyleProp }) {
  const p = usePlugin();
  return (
    <View className={cn("flex-row flex-wrap gap-4", className)} style={style}>
      {p.params.map((x) => (
        <ParamControl key={x.index} param={x.index} />
      ))}
    </View>
  );
}

/** The plugin's presets: the one loaded, with buttons to step through. */
export function Presets({ className, style }: { className?: string; style?: StyleProp }) {
  const { names, current, load } = usePresets();
  if (names.length === 0) return null;
  const at = current ?? -1;
  return (
    <View className={cn("flex-row items-center gap-1", className)} style={style}>
      <Button label="‹" width={24} onPress={() => load((at - 1 + names.length) % names.length)} />
      <Text className="min-w-[80px] text-center text-[11px] text-foreground">{current === null ? "Presets" : names[current]}</Text>
      <Button label="›" width={24} onPress={() => load((at + 1) % names.length)} />
    </View>
  );
}

/** Nothing while the plugin runs; a notice once its audio code has
 * panicked and gone silent (the host is unharmed; turning the plugin off
 * and on again starts it afresh). */
export function PluginError({ className, style }: { className?: string; style?: StyleProp }) {
  const plugin = usePlugin();
  if (!plugin.panicked) return null;
  return (
    <View className={cn("px-2 py-1 rounded bg-destructive", className)} style={style}>
      <Text className="text-[11px] text-destructive-foreground">
        {plugin.name} stopped: its audio code failed. Turn it off and on again to restart it.
      </Text>
    </View>
  );
}
