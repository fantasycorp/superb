// React Native-style primitives over the host elements (view, text, image,
// scroll), plus controls for a session: Fader and Knob drags become one
// bridge gesture each (begin, perform..., end), so a drag is one undo step.
// Every primitive accepts Tailwind className (compiled by Tailwind, see build.ts and sheet.ts)
// and style (which overrides className).

import { createElement, useRef, useState, type ReactNode } from "react";
import { flatten, type EventProps, type Style, type StyleProp, type UiEvent } from "./host";
import { cn, tw, useTailwindTheme } from "./tailwind";
import type { Command } from "../generated/Command";
import type { Gesture } from "../generated/Gesture";
import type { Param as ParamId } from "../generated/Param";

const g = globalThis as Record<string, unknown>;

/** Sends a bridge command to the session (through __superbSend). */
export function sendCommand(c: Command): void {
  (g.__superbSend as ((json: string) => void) | undefined)?.(JSON.stringify(c));
}

export type ViewProps = EventProps & {
  className?: string;
  style?: StyleProp;
  children?: ReactNode;
  /** Tab reaches it and a press focuses it (the renderer draws a ring). */
  focusable?: boolean;
  /** "none": the pointer passes through to what is underneath. */
  pointerEvents?: "auto" | "none";
  role?: string;
  accessibilityLabel?: string;
  "aria-label"?: string;
};

/** A box: flexbox layout, background, border, corners, opacity. */
export function View({ className, style, ...p }: ViewProps) {
  const theme = useTailwindTheme();
  return createElement("view", { ...p, style: className ? [tw(className, theme), style] : style });
}

const join = (c: ReactNode): string =>
  c === null || c === undefined || typeof c === "boolean"
    ? ""
    : Array.isArray(c)
      ? c.map(join).join("")
      : String(c);

/** Text: its children joined into one run, styled by color, fontSize,
 * fontWeight, fontFamily, fontStyle, lineHeight, letterSpacing, textAlign. */
export function Text({
  children,
  className,
  style,
  ...p
}: EventProps & { className?: string; style?: StyleProp; children?: ReactNode; pointerEvents?: "auto" | "none" }) {
  const theme = useTailwindTheme();
  const base = theme.fontSans ? { fontFamily: theme.fontSans } : undefined;
  const flat = flatten([base, className ? tw(className, theme) : undefined, style]);
  const { textTransform, ...drawn } = flat;
  return createElement("text", { ...p, style: drawn, children: transformText(join(children), textTransform) });
}

/** Text as `text-transform` draws it. */
function transformText(text: string, how: Style["textTransform"]): string {
  if (how === "uppercase") return text.toUpperCase();
  if (how === "lowercase") return text.toLowerCase();
  if (how === "capitalize") return text.replace(/(^|\s)(\p{L})/gu, (_, gap: string, ch: string) => gap + ch.toUpperCase());
  return text;
}

/** A PNG picture. Without a width and height in its style it takes the
 * file's size (or keeps its aspect ratio when one is given). */
export type ImageProps = EventProps & {
  source: string | { uri: string };
  /** A filmstrip: the image holds this many equal frames stacked top to
   * bottom, and shows one of them (a rendered knob, a lamp). */
  frames?: number;
  /** The frame shown, from 0. */
  frame?: number;
  className?: string;
  style?: StyleProp;
};

/** An image scaled into its box, or one frame of a filmstrip. */
export function Image({ className, style, ...p }: ImageProps) {
  const theme = useTailwindTheme();
  return createElement("image", { ...p, style: className ? [tw(className, theme), style] : style });
}

export type PathProps = EventProps & {
  /** SVG path data, such as "M4 12 L20 12". */
  d: string;
  /** The coordinate box `d` is drawn in, [x, y, w, h], scaled to fit the
   * node's box. Default [0, 0, 24, 24], the usual icon grid. */
  viewBox?: [number, number, number, number];
  /** The fill colour; none by default. */
  fill?: string;
  /** The outline colour; none by default. */
  stroke?: string;
  /** The outline width, in viewBox units. Default 1. */
  strokeWidth?: number;
  className?: string;
  style?: StyleProp;
};

/** A vector shape from SVG path data: an icon, an arc, a waveform you
 * computed. Give it a size (`size-6`, `w-32 h-8`). */
export function Path({ className, style, viewBox = [0, 0, 24, 24], ...p }: PathProps) {
  const theme = useTailwindTheme();
  return createElement("path", { ...p, viewBox, style: className ? [tw(className, theme), style] : style });
}

export type ScrollViewProps = ViewProps & {
  horizontal?: boolean;
  contentContainerClassName?: string;
  contentContainerStyle?: StyleProp;
  /** The new offset after the wheel scrolled it. */
  onScroll?: (e: UiEvent & { contentOffset: { x: number; y: number } }) => void;
};

/** A view whose content scrolls with the wheel (natively, without a round
 * trip through JS) and is clipped to it. */
export function ScrollView({
  horizontal,
  contentContainerClassName,
  contentContainerStyle,
  onScroll,
  children,
  className,
  style,
  ...p
}: ScrollViewProps) {
  const theme = useTailwindTheme();
  const inner =
    contentContainerStyle || contentContainerClassName
      ? createElement(
          "view",
          { style: [{ flexDirection: horizontal ? "row" : "column" }, contentContainerClassName ? tw(contentContainerClassName, theme) : undefined, contentContainerStyle] },
          children,
        )
      : children;
  return createElement(
    "scroll",
    {
      ...p,
      style: [{ flexDirection: horizontal ? "row" : "column" }, className ? tw(className, theme) : undefined, style],
      onScroll: onScroll && ((e: UiEvent) => onScroll({ ...e, contentOffset: { x: e.dx ?? 0, y: e.dy ?? 0 } })),
    },
    inner,
  );
}

/** State passed to Pressable's style and children functions. */
export type PressState = { pressed: boolean; hovered: boolean; focused: boolean };

export type PressableProps = Omit<ViewProps, "style" | "children"> & {
  onPress?: () => void;
  onPressIn?: () => void;
  onPressOut?: () => void;
  onHoverIn?: () => void;
  onHoverOut?: () => void;
  disabled?: boolean;
  style?: StyleProp | ((state: PressState) => StyleProp);
  children?: ReactNode | ((state: PressState) => ReactNode);
};

/** A box that responds to presses, hover and focus (Enter and Space press
 * it when focused). Supports hover:/active:/focus: Tailwind variants. */
export function Pressable({
  onPress,
  onPressIn,
  onPressOut,
  onHoverIn,
  onHoverOut,
  disabled,
  className,
  style,
  children,
  ...p
}: PressableProps) {
  const theme = useTailwindTheme();
  const [pressed, setPressed] = useState(false);
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const state: PressState = { pressed, hovered, focused };
  const s = typeof style === "function" ? style(state) : style;
  const c = typeof children === "function" ? children(state) : children;
  return createElement(
    "view",
    {
      ...p,
      focusable: p.focusable ?? !disabled,
      style: [className ? tw(className, theme, { ...state, disabled }) : undefined, s],
      onPointerDown: (e: UiEvent) => {
        if (disabled || e.button !== 0) return;
        setPressed(true);
        onPressIn?.();
        p.onPointerDown?.(e);
      },
      onPointerUp: (e: UiEvent) => {
        if (disabled) return;
        if (pressed) {
          setPressed(false);
          onPressOut?.();
          if (e.inside) onPress?.();
        }
        p.onPointerUp?.(e);
      },
      onPointerEnter: (e: UiEvent) => {
        setHovered(true);
        onHoverIn?.();
        p.onPointerEnter?.(e);
      },
      onPointerLeave: (e: UiEvent) => {
        setHovered(false);
        onHoverOut?.();
        p.onPointerLeave?.(e);
      },
      onFocus: (e: UiEvent) => {
        setFocused(true);
        p.onFocus?.(e);
      },
      onBlur: (e: UiEvent) => {
        setFocused(false);
        setPressed(false);
        p.onBlur?.(e);
      },
      onKeyDown: (e: UiEvent) => {
        if (!disabled && (e.key === "Enter" || e.key === " ")) onPress?.();
        p.onKeyDown?.(e);
      },
    },
    c,
  );
}

let fallbackClipboard = "";

export type TextInputProps = {
  value?: string;
  defaultValue?: string;
  placeholder?: string;
  placeholderTextColor?: string;
  maxLength?: number;
  onChangeText?: (text: string) => void;
  onSubmitEditing?: (text: string) => void;
  onFocus?: () => void;
  onBlur?: () => void;
  className?: string;
  style?: StyleProp;
  accessibilityLabel?: string;
  "aria-label"?: string;
};

const isWordChar = (ch: string) => /[A-Za-z0-9_]/.test(ch);
function wordLeft(s: string, pos: number): number {
  let i = Math.max(0, Math.min(pos, s.length));
  while (i > 0 && !isWordChar(s[i - 1])) i--;
  while (i > 0 && isWordChar(s[i - 1])) i--;
  return i;
}
function wordRight(s: string, pos: number): number {
  let i = Math.max(0, Math.min(pos, s.length));
  while (i < s.length && isWordChar(s[i])) i++;
  while (i < s.length && !isWordChar(s[i])) i++;
  return i;
}

/** One line of editable text with caret navigation, selection, clipboard
 * (Cmd/Ctrl+C/X/V), and IME composition (preedit + commit). */
export function TextInput({
  value,
  defaultValue = "",
  placeholder = "",
  placeholderTextColor,
  maxLength,
  onChangeText,
  onSubmitEditing,
  onFocus,
  onBlur,
  className,
  style,
  accessibilityLabel,
  "aria-label": ariaLabel,
}: TextInputProps) {
  const theme = useTailwindTheme();
  const [local, setLocal] = useState(defaultValue);
  const [focused, setFocused] = useState(false);
  const text = value ?? local;
  const [caret, setCaret] = useState(text.length);
  const [anchor, setAnchor] = useState(text.length);
  const [preedit, setPreedit] = useState("");
  const lastClick = useRef(0);

  const clampedCaret = Math.min(caret, text.length);
  const clampedAnchor = Math.min(anchor, text.length);
  const selLo = Math.min(clampedCaret, clampedAnchor);
  const selHi = Math.max(clampedCaret, clampedAnchor);
  const hasSel = selHi > selLo;

  const set = (next: string, nextCaret: number) => {
    const clipped = maxLength !== undefined ? next.slice(0, maxLength) : next;
    const c = Math.min(Math.max(0, nextCaret), clipped.length);
    if (value === undefined) setLocal(clipped);
    setCaret(c);
    setAnchor(c);
    onChangeText?.(clipped);
  };

  const replaceRange = (lo: number, hi: number, insert: string) => {
    const next = text.slice(0, lo) + insert + text.slice(hi);
    set(next, lo + insert.length);
  };

  const moveTo = (pos: number, extend: boolean) => {
    const c = Math.min(Math.max(0, pos), text.length);
    setCaret(c);
    if (!extend) setAnchor(c);
  };

  const flat = flatten([className ? tw(className, theme, { focused }) : undefined, style]);
  const fontSize = flat.fontSize ?? 13;
  const display = preedit ? text.slice(0, selLo) + preedit + text.slice(selHi) : text;
  const empty = display.length === 0;
  const visualCaret = preedit ? selLo + preedit.length : clampedCaret;

  return createElement(
    "view",
    {
      focusable: true,
      role: "textbox",
      accessibilityLabel: accessibilityLabel ?? ariaLabel ?? (placeholder || "Text input"),
      accessibilityValue: text,
      style: [
        {
          minHeight: 28,
          paddingHorizontal: 8,
          paddingVertical: 5,
          borderRadius: theme.radius,
          borderWidth: 1,
          borderColor: focused ? theme.ring : theme.border,
          backgroundColor: theme.input,
          justifyContent: "center",
        },
        flat,
      ],
      onPointerDown: (e: UiEvent) => {
        if (e.button !== 0) return;
        const approxCharW = Math.max(4, fontSize * 0.56);
        const idx = Math.min(text.length, Math.max(0, Math.round((e.locationX - 8) / approxCharW)));
        const now = Date.now();
        if (now - lastClick.current < 350 && text.length > 0) {
          setAnchor(wordLeft(text, idx));
          setCaret(wordRight(text, idx));
        } else {
          moveTo(idx, e.mods.shift);
        }
        lastClick.current = now;
      },
      onFocus: () => {
        setFocused(true);
        onFocus?.();
      },
      onBlur: () => {
        setFocused(false);
        setPreedit("");
        onBlur?.();
      },
      onCompositionStart: () => setPreedit(""),
      onCompositionUpdate: (e: UiEvent) => setPreedit(e.text ?? ""),
      onCompositionEnd: (e: UiEvent) => {
        const committed = e.text ?? "";
        setPreedit("");
        if (committed) replaceRange(selLo, selHi, committed);
      },
      onPaste: (e: UiEvent) => {
        if (e.text) replaceRange(selLo, selHi, e.text);
      },
      onSetValue: (e: UiEvent) => {
        if (e.text !== undefined) set(e.text, e.text.length);
      },
      onKeyDown: (e: UiEvent) => {
        const cmd = e.mods.meta || e.mods.ctrl;
        const k = e.key ?? "";
        if (cmd) {
          const low = k.toLowerCase();
          if (low === "a") {
            setAnchor(0);
            setCaret(text.length);
          } else if (low === "c" && hasSel) {
            const slice = text.slice(selLo, selHi);
            fallbackClipboard = slice;
            (g.__superbClipboardWrite as ((t: string) => void) | undefined)?.(slice);
          } else if (low === "x" && hasSel) {
            const slice = text.slice(selLo, selHi);
            fallbackClipboard = slice;
            (g.__superbClipboardWrite as ((t: string) => void) | undefined)?.(slice);
            replaceRange(selLo, selHi, "");
          } else if (low === "v") {
            const clip = (g.__superbClipboardRead as (() => string | null) | undefined)?.() ?? fallbackClipboard;
            if (clip) replaceRange(selLo, selHi, clip);
          } else if (k === "ArrowLeft") {
            moveTo(0, e.mods.shift);
          } else if (k === "ArrowRight") {
            moveTo(text.length, e.mods.shift);
          } else if (k === "Backspace") {
            replaceRange(0, selHi, "");
          }
          return;
        }
        if (k === "ArrowLeft") {
          if (hasSel && !e.mods.shift) moveTo(selLo, false);
          else moveTo(e.mods.alt ? wordLeft(text, clampedCaret) : clampedCaret - 1, e.mods.shift);
        } else if (k === "ArrowRight") {
          if (hasSel && !e.mods.shift) moveTo(selHi, false);
          else moveTo(e.mods.alt ? wordRight(text, clampedCaret) : clampedCaret + 1, e.mods.shift);
        } else if (k === "Home") {
          moveTo(0, e.mods.shift);
        } else if (k === "End") {
          moveTo(text.length, e.mods.shift);
        } else if (k === "Backspace") {
          if (hasSel) replaceRange(selLo, selHi, "");
          else if (clampedCaret > 0) {
            const from = e.mods.alt ? wordLeft(text, clampedCaret) : clampedCaret - 1;
            replaceRange(from, clampedCaret, "");
          }
        } else if (k === "Delete") {
          if (hasSel) replaceRange(selLo, selHi, "");
          else if (clampedCaret < text.length) replaceRange(clampedCaret, clampedCaret + 1, "");
        } else if (k === "Enter") {
          onSubmitEditing?.(text);
        } else if (k.length === 1) {
          replaceRange(selLo, selHi, k);
        }
      },
    },
    createElement("text", {
      pointerEvents: "none",
      caret: focused ? visualCaret : undefined,
      selection: focused && hasSel && !preedit ? [selLo, selHi] : undefined,
      preedit: focused && preedit ? preedit : undefined,
      caretColor: theme.ring,
      style: {
        color: empty ? (placeholderTextColor ?? theme.mutedForeground) : (flat.color ?? theme.foreground),
        fontSize,
        fontFamily: flat.fontFamily ?? theme.fontSans,
      },
      children: empty ? placeholder : display,
    }),
  );
}

type DragHandlers = {
  onBegin?: () => void;
  onChange?: (value: number) => void;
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
  className?: string;
  style?: StyleProp;
};

/** A fader: a press jumps to the pointer and a drag follows it, captured
 * until release, wherever the pointer goes. Arrow keys nudge it while it has
 * focus. The handlers see begin, every change, then end. */
export function Fader({
  value,
  min = 0,
  max = 1,
  step,
  vertical,
  fillColor,
  trackColor,
  className,
  style,
  onBegin,
  onChange,
  onEnd,
}: FaderProps) {
  const theme = useTailwindTheme();
  const dragging = useRef(false);
  const at = (e: UiEvent) => {
    const t = vertical ? 1 - e.locationY / Math.max(1, e.target.h) : e.locationX / Math.max(1, e.target.w);
    return min + clamp(t, 0, 1) * (max - min);
  };
  const frac = clamp((value - min) / (max - min || 1), 0, 1);
  const pct = (frac * 100).toFixed(2) + "%";
  return createElement(
    "view",
    {
      focusable: true,
      style: [
        {
          height: vertical ? 120 : 20,
          width: vertical ? 20 : 160,
          borderRadius: theme.radius,
          backgroundColor: trackColor ?? theme.secondary,
          borderWidth: 1,
          borderColor: theme.border,
          overflow: "hidden",
        },
        className ? tw(className, theme) : undefined,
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
        ? { position: "absolute", left: 0, right: 0, bottom: 0, height: pct, backgroundColor: fillColor ?? theme.primary }
        : { position: "absolute", top: 0, bottom: 0, left: 0, width: pct, backgroundColor: fillColor ?? theme.primary },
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
  className?: string;
  style?: StyleProp;
};

/** A knob: drag up to raise, down to lower (vertical travel, relative to
 * where the press started), captured until release. */
export function Knob({
  value,
  min = 0,
  max = 1,
  travel = 150,
  size = 32,
  color,
  label,
  className,
  style,
  onBegin,
  onChange,
  onEnd,
}: KnobProps) {
  const theme = useTailwindTheme();
  const accent = color ?? theme.primary;
  const start = useRef<{ y: number; value: number } | null>(null);
  const frac = clamp((value - min) / (max - min || 1), 0, 1);
  return createElement(
    "view",
    {
      focusable: true,
      style: [
        {
          width: size,
          height: size,
          borderRadius: size / 2,
          borderWidth: 1.5,
          borderColor: accent,
          backgroundColor: theme.card,
          alignItems: "center",
          justifyContent: "center",
        },
        className ? tw(className, theme) : undefined,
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
          left: size / 2 - 2 - 1.5 + Math.sin(a) * r,
          top: size / 2 - 2 - 1.5 - Math.cos(a) * r,
          width: 4,
          height: 4,
          borderRadius: 2,
          backgroundColor: accent,
        };
      })(),
    }),
    label ? createElement("text", { pointerEvents: "none", style: { color: theme.foreground, fontSize: 9, fontFamily: theme.fontSans }, children: label }) : null,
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
export function Volume({ track, db, className, style, fillColor }: { track: number; db: number; className?: string; style?: StyleProp; fillColor?: string }) {
  const g = useGesture(db, (gesture) => ({ type: "volume", track, gesture }));
  return createElement(Fader, { min: -60, max: 6, step: 0.5, className, style, fillColor, ...g });
}

/** A track's pan knob (-1 left to +1 right). One drag, one undo step. */
export function Pan({ track, pan, size, className, style }: { track: number; pan: number; size?: number; className?: string; style?: StyleProp }) {
  const g = useGesture(pan, (gesture) => ({ type: "pan", track, gesture }));
  return createElement(Knob, { min: -1, max: 1, size, className, style, ...g });
}

/** A device or instrument parameter knob. One drag, one undo step. */
export function Param({
  param,
  value,
  min = 0,
  max = 1,
  label,
  size,
  className,
  style,
}: {
  param: ParamId;
  value: number;
  min?: number;
  max?: number;
  label?: string;
  size?: number;
  className?: string;
  style?: StyleProp;
}) {
  const g = useGesture(value, (gesture) => ({ type: "param", param, gesture }));
  return createElement(Knob, { min, max, label, size, className, style, ...g });
}

export { cn };
