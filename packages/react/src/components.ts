// React Native-style primitives over the host elements (view, text, image,
// scroll), plus controls for a session: Fader and Knob drags become one
// bridge gesture each (begin, perform..., end), so a drag is one undo step.

import { createElement, useRef, useState, type ReactNode } from "react";
import { flatten, type EventProps, type StyleProp, type UiEvent } from "./host";
import type { Command } from "../generated/Command";
import type { Gesture } from "../generated/Gesture";
import type { Param as ParamId } from "../generated/Param";

const g = globalThis as Record<string, unknown>;

/** Sends a bridge command to the session (through __superbSend). */
export function sendCommand(c: Command): void {
  (g.__superbSend as ((json: string) => void) | undefined)?.(JSON.stringify(c));
}

export type ViewProps = EventProps & {
  style?: StyleProp;
  children?: ReactNode;
  /** Tab reaches it and a press focuses it (the renderer draws a ring). */
  focusable?: boolean;
  /** "none": the pointer passes through to what is underneath. */
  pointerEvents?: "auto" | "none";
};

/** A box: flexbox layout, background, border, corners, opacity. */
export const View = (p: ViewProps) => createElement("view", p);

const join = (c: ReactNode): string =>
  c === null || c === undefined || typeof c === "boolean"
    ? ""
    : Array.isArray(c)
      ? c.map(join).join("")
      : String(c);

/** Text: its children joined into one run, styled by color, fontSize,
 * fontWeight, fontFamily, fontStyle, lineHeight, letterSpacing, textAlign. */
export const Text = ({ children, ...p }: EventProps & { style?: StyleProp; children?: ReactNode; pointerEvents?: "auto" | "none" }) =>
  createElement("text", { ...p, children: join(children) });

/** A PNG picture. Without a width and height in its style it takes the
 * file's size (or keeps its aspect ratio when one is given). */
export const Image = (p: EventProps & { source: string | { uri: string }; style?: StyleProp }) => createElement("image", p);

export type ScrollViewProps = ViewProps & {
  horizontal?: boolean;
  contentContainerStyle?: StyleProp;
  /** The new offset after the wheel scrolled it. */
  onScroll?: (e: UiEvent & { contentOffset: { x: number; y: number } }) => void;
};

/** A view whose content scrolls with the wheel (natively, without a round
 * trip through JS) and is clipped to it. */
export function ScrollView({ horizontal, contentContainerStyle, onScroll, children, style, ...p }: ScrollViewProps) {
  const inner = contentContainerStyle
    ? createElement("view", { style: [{ flexDirection: horizontal ? "row" : "column" }, contentContainerStyle] }, children)
    : children;
  return createElement(
    "scroll",
    {
      ...p,
      style: [{ flexDirection: horizontal ? "row" : "column" }, style],
      onScroll: onScroll && ((e: UiEvent) => onScroll({ ...e, contentOffset: { x: e.dx ?? 0, y: e.dy ?? 0 } })),
    },
    inner,
  );
}

export type PressState = { pressed: boolean; hovered: boolean; focused: boolean };

export type PressableProps = Omit<ViewProps, "style" | "children"> & {
  onPress?: (e: UiEvent) => void;
  onPressIn?: (e: UiEvent) => void;
  onPressOut?: (e: UiEvent) => void;
  onHoverIn?: (e: UiEvent) => void;
  onHoverOut?: (e: UiEvent) => void;
  disabled?: boolean;
  style?: StyleProp | ((s: PressState) => StyleProp);
  children?: ReactNode | ((s: PressState) => ReactNode);
};

/** A press target: onPress fires when a left press is released inside it,
 * or on Enter or Space while it has focus. Style and children may be
 * functions of { pressed, hovered, focused }. */
export function Pressable({ onPress, onPressIn, onPressOut, onHoverIn, onHoverOut, disabled, style, children, ...p }: PressableProps) {
  const [s, set] = useState<PressState>({ pressed: false, hovered: false, focused: false });
  const pressed = useRef(false);
  const patch = (q: Partial<PressState>) => set((o) => ({ ...o, ...q }));
  return createElement(
    "view",
    {
      focusable: !disabled,
      ...p,
      style: typeof style === "function" ? style(s) : style,
      onPointerDown: (e: UiEvent) => {
        if (disabled || e.button !== 0) return;
        pressed.current = true;
        patch({ pressed: true });
        onPressIn?.(e);
      },
      onPointerUp: (e: UiEvent) => {
        if (e.button !== 0 || !pressed.current) return;
        pressed.current = false;
        patch({ pressed: false });
        onPressOut?.(e);
        if (e.inside && !disabled) onPress?.(e);
      },
      onPointerEnter: (e: UiEvent) => {
        patch({ hovered: true });
        onHoverIn?.(e);
      },
      onPointerLeave: (e: UiEvent) => {
        patch({ hovered: false });
        onHoverOut?.(e);
      },
      onFocus: () => patch({ focused: true }),
      onBlur: () => patch({ focused: false }),
      onKeyDown: (e: UiEvent) => {
        if (!disabled && !e.repeat && (e.key === "Enter" || e.key === " ")) onPress?.(e);
        p.onKeyDown?.(e);
      },
    },
    typeof children === "function" ? children(s) : children,
  );
}

export type TextInputProps = {
  value?: string;
  defaultValue?: string;
  placeholder?: string;
  placeholderTextColor?: string;
  maxLength?: number;
  onChangeText?: (text: string) => void;
  onSubmitEditing?: (text: string) => void;
  onFocus?: (e: UiEvent) => void;
  onBlur?: (e: UiEvent) => void;
  style?: StyleProp;
};

/** One line of text input from the keyboard: printable keys append,
 * Backspace deletes, Enter submits. No selection, cursor movement or IME
 * composition yet. */
export function TextInput({ value, defaultValue, placeholder, placeholderTextColor, maxLength, onChangeText, onSubmitEditing, onFocus, onBlur, style }: TextInputProps) {
  const [own, setOwn] = useState(defaultValue ?? "");
  const [focused, setFocused] = useState(false);
  const text = value ?? own;
  const change = (t: string) => {
    if (maxLength !== undefined && t.length > maxLength) return;
    if (value === undefined) setOwn(t);
    onChangeText?.(t);
  };
  const flat = flatten(style);
  const shown = text || (focused ? "" : (placeholder ?? ""));
  return createElement(
    "view",
    {
      focusable: true,
      style: [{ flexDirection: "row", paddingHorizontal: 6, paddingVertical: 4, borderWidth: 1, borderColor: "#3a3f4d", borderRadius: 4 }, style],
      onFocus: (e: UiEvent) => {
        setFocused(true);
        onFocus?.(e);
      },
      onBlur: (e: UiEvent) => {
        setFocused(false);
        onBlur?.(e);
      },
      onKeyDown: (e: UiEvent) => {
        const k = e.key ?? "";
        if (k === "Backspace") change(text.slice(0, -1));
        else if (k === "Enter") onSubmitEditing?.(text);
        else if ([...k].length === 1 && !e.mods.ctrl && !e.mods.meta) change(text + k);
      },
    },
    createElement("text", {
      style: {
        color: text ? (flat.color ?? "#e0e3ea") : (placeholderTextColor ?? "#6b7280"),
        fontSize: flat.fontSize,
        fontFamily: flat.fontFamily,
      },
      children: shown + (focused ? "|" : ""),
    }),
  );
}

export type DragHandlers = {
  /** The pointer took hold: start one undo step. */
  onBegin?: () => void;
  /** The new value. */
  onChange?: (value: number) => void;
  /** The pointer let go: end the undo step. */
  onEnd?: () => void;
};

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

export type FaderProps = DragHandlers & {
  value: number;
  min?: number;
  max?: number;
  /** Arrow-key step (default 1% of the range). */
  step?: number;
  vertical?: boolean;
  fillColor?: string;
  trackColor?: string;
  style?: StyleProp;
};

/** A fader: a press jumps to the pointer and a drag follows it, captured
 * until release, wherever the pointer goes. Arrow keys nudge it while it has
 * focus. The handlers see begin, every change, then end. */
export function Fader({ value, min = 0, max = 1, step, vertical, fillColor = "#5b8cff", trackColor = "#2c3140", style, onBegin, onChange, onEnd }: FaderProps) {
  const dragging = useRef(false);
  const at = (e: UiEvent) => {
    const t = vertical ? 1 - e.locationY / Math.max(1, e.target.h) : e.locationX / Math.max(1, e.target.w);
    return min + clamp(t, 0, 1) * (max - min);
  };
  const frac = clamp((value - min) / (max - min || 1), 0, 1);
  const pct = `${(frac * 100).toFixed(2)}%` as const;
  return createElement(
    "view",
    {
      focusable: true,
      style: [
        { height: vertical ? 120 : 20, width: vertical ? 20 : 160, borderRadius: 4, backgroundColor: trackColor, overflow: "hidden" },
        style,
      ],
      onPointerDown: (e: UiEvent) => {
        if (e.button !== 0) return;
        dragging.current = true;
        onBegin?.();
        onChange?.(at(e));
      },
      onPointerMove: (e: UiEvent) => {
        if (dragging.current) onChange?.(at(e));
      },
      onPointerUp: () => {
        if (!dragging.current) return;
        dragging.current = false;
        onEnd?.();
      },
      onKeyDown: (e: UiEvent) => {
        const d = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1 }[e.key ?? ""];
        if (!d) return;
        onBegin?.();
        onChange?.(clamp(value + d * (step ?? (max - min) / 100) * (e.mods.shift ? 10 : 1), min, max));
        onEnd?.();
      },
    },
    createElement("view", {
      pointerEvents: "none",
      style: vertical
        ? { position: "absolute", left: 0, right: 0, bottom: 0, height: pct, backgroundColor: fillColor }
        : { position: "absolute", top: 0, bottom: 0, left: 0, width: pct, backgroundColor: fillColor },
    }),
  );
}

export type KnobProps = DragHandlers & {
  value: number;
  min?: number;
  max?: number;
  /** Pixels of vertical drag for the whole range (default 150). */
  travel?: number;
  size?: number;
  color?: string;
  label?: string;
  style?: StyleProp;
};

/** A knob: drag up to raise, down to lower (vertical travel, relative to
 * where the press started), captured until release. */
export function Knob({ value, min = 0, max = 1, travel = 150, size = 32, color = "#c77dff", label, style, onBegin, onChange, onEnd }: KnobProps) {
  const start = useRef<{ y: number; value: number } | null>(null);
  const frac = clamp((value - min) / (max - min || 1), 0, 1);
  return createElement(
    "view",
    {
      focusable: true,
      style: [
        { width: size, height: size, borderRadius: size / 2, borderWidth: 2, borderColor: color, backgroundColor: "#1c1f27", alignItems: "center", justifyContent: "center" },
        style,
      ],
      onPointerDown: (e: UiEvent) => {
        if (e.button !== 0) return;
        start.current = { y: e.y, value };
        onBegin?.();
      },
      onPointerMove: (e: UiEvent) => {
        if (!start.current) return;
        const v = start.current.value + ((start.current.y - e.y) / travel) * (max - min);
        onChange?.(clamp(v, min, max));
      },
      onPointerUp: () => {
        if (!start.current) return;
        start.current = null;
        onEnd?.();
      },
    },
    createElement("view", {
      pointerEvents: "none",
      style: (() => {
        // A dot on a 270° arc: min at 7:30, centre at 12, max at 4:30.
        const a = ((frac * 270 - 135) * Math.PI) / 180;
        const r = size / 2 - 7;
        return {
          position: "absolute" as const,
          left: size / 2 - 2 - 2 + Math.sin(a) * r,
          top: size / 2 - 2 - 2 - Math.cos(a) * r,
          width: 4,
          height: 4,
          borderRadius: 2,
          backgroundColor: color,
        };
      })(),
    }),
    label ? createElement("text", { pointerEvents: "none", style: { color: "#e0e3ea", fontSize: 9 }, children: label }) : null,
  );
}

/** A control bound to a bridge command: the value follows the drag at once
 * (before the session answers) and each drag is one gesture. */
function useGesture(value: number, command: (g: Gesture) => Command) {
  const [drag, setDrag] = useState<number | null>(null);
  return {
    value: drag ?? value,
    onBegin: () => {
      setDrag(value);
      sendCommand(command({ phase: "begin" }));
    },
    onChange: (v: number) => {
      setDrag(v);
      sendCommand(command({ phase: "perform", value: v }));
    },
    onEnd: () => {
      setDrag(null);
      sendCommand(command({ phase: "end" }));
    },
  };
}

/** A track's volume fader, in dB (-60 to +6). One drag, one undo step. */
export function Volume({ track, db, style, fillColor }: { track: number; db: number; style?: StyleProp; fillColor?: string }) {
  const g = useGesture(db, (gesture) => ({ type: "volume", track, gesture }));
  return createElement(Fader, { min: -60, max: 6, step: 0.5, style, fillColor, ...g });
}

/** A track's pan knob (-1 left to +1 right). One drag, one undo step. */
export function Pan({ track, pan, size }: { track: number; pan: number; size?: number }) {
  const g = useGesture(pan, (gesture) => ({ type: "pan", track, gesture }));
  return createElement(Knob, { min: -1, max: 1, size, color: "#3ddc84", ...g });
}

/** A device or instrument parameter knob. One drag, one undo step. */
export function Param({ param, value, min = 0, max = 1, label, size }: { param: ParamId; value: number; min?: number; max?: number; label?: string; size?: number }) {
  const g = useGesture(value, (gesture) => ({ type: "param", param, gesture }));
  return createElement(Knob, { min, max, label, size, ...g });
}
