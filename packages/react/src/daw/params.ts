// Controls bound to the session: a drag becomes one bridge gesture (begin,
// perform..., end), so it is one undo step.

import { createElement, useState } from "react";
import { Fader, Knob } from "../components";
import type { StyleProp } from "../host";
import type { Command } from "../../generated/Command";
import type { Gesture } from "../../generated/Gesture";
import type { Param as ParamId } from "../../generated/Param";

const g = globalThis as Record<string, unknown>;

/** Sends a bridge command to the session (through __superbSend). */
export function sendCommand(c: Command): void {
  (g.__superbSend as ((json: string) => void) | undefined)?.(JSON.stringify(c));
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
