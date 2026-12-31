// The components rendered by the real reconciler into a mirror of the
// native tree, with input dispatched as the renderer sends it, and the
// bridge commands they send captured.

import { beforeEach, describe, expect, test } from "bun:test";
import { createElement as h } from "react";
import { dispatch, type NativeEvent, type Op } from "../src";
import {
  Arrangement, Control, DevicePanel, LANES, Mixer, MixerStrip, Transport, applyEvent,
  createRoot, fromKnob, setSnapshot, toKnob, select,
} from "../src/daw";
import type { Command } from "../src/daw";
import { snapshot } from "./fixture";

type Node = { id: number; kind: string; style: Record<string, unknown>; text?: string; props?: Record<string, unknown>; children: number[]; parent?: number };
const g = globalThis as Record<string, unknown>;
let sent: Command[] = [];
let nodes = new Map<number, Node>();

function apply(ops: Op[]) {
  for (const o of ops) {
    if (o.op === "create") nodes.set(o.id, { id: o.id, kind: o.kind, style: o.style as Record<string, unknown>, text: o.text, props: o.props, children: [] });
    else if (o.op === "text") nodes.get(o.id)!.text = o.text;
    else if (o.op === "style") nodes.get(o.id)!.style = o.style as Record<string, unknown>;
    else if (o.op === "props") nodes.get(o.id)!.props = o.props;
    else if (o.op === "append" || o.op === "insert") {
      const p = nodes.get(o.parent);
      if (p) {
        p.children = p.children.filter((c) => c !== o.child);
        const at = o.op === "insert" ? p.children.indexOf(o.before) : -1;
        if (at >= 0) p.children.splice(at, 0, o.child);
        else p.children.push(o.child);
      }
      nodes.get(o.child)!.parent = o.parent;
    } else if (o.op === "remove") {
      const p = nodes.get(o.parent);
      if (p) p.children = p.children.filter((c) => c !== o.child);
    }
  }
}

const texts = () => [...nodes.values()].filter((n) => n.kind === "text").map((n) => n.text);
const byText = (t: string) => [...nodes.values()].find((n) => n.kind === "text" && n.text === t)!;
const up = (id: number, n = 1) => {
  let x = nodes.get(id)!;
  for (let i = 0; i < n; i++) x = nodes.get(x.parent!)!;
  return x;
};
/** The node and its ancestors, innermost first, each at a made-up box. */
const path = (id: number, box = { x: 0, y: 0, w: 100, h: 20 }) => {
  const out = [];
  for (let n: Node | undefined = nodes.get(id); n; n = n.parent ? nodes.get(n.parent) : undefined) out.push({ id: n.id, ...box });
  return out;
};
const ev = (type: NativeEvent["type"], id: number, x: number, y: number, more: Partial<NativeEvent> = {}, box?: { x: number; y: number; w: number; h: number }): NativeEvent => ({
  type,
  path: path(id, box),
  x,
  y,
  button: 0,
  repeat: false,
  mods: { shift: false, ctrl: false, alt: false, meta: false },
  ...more,
});
const press = (id: number, box?: { x: number; y: number; w: number; h: number }) =>
  dispatch([ev("pointerdown", id, 5, 5, {}, box), ev("pointerup", id, 5, 5, { hits: [id] }, box)]);

let root: ReturnType<typeof createRoot> | null = null;
function render(el: ReturnType<typeof h>) {
  root?.unmount();
  nodes = new Map([[0, { id: 0, kind: "view", style: {}, children: [] }]]);
  root = createRoot(apply);
  root.render(el);
}

beforeEach(() => {
  sent = [];
  g.__superbSend = (json: string) => sent.push(JSON.parse(json));
  setSnapshot(snapshot());
  select(null);
});

describe("session", () => {
  test("events update the snapshot, devices per track, and a gap asks to resync", () => {
    const s = snapshot();
    const next = applyEvent(s, { type: "changed", revision: 2, changes: [{ type: "devices", track: 5, devices: s.devices[0].devices }, { type: "transport", transport: { ...s.transport, playing: true } }] })!;
    expect(next.revision).toBe(2);
    expect(next.transport.playing).toBe(true);
    expect(next.devices.find((d) => d.track === 5)!.devices.length).toBe(2);
    expect(s.transport.playing).toBe(false);
    applyEvent(next, { type: "changed", revision: 9, changes: [] });
    expect(sent).toEqual([{ type: "resync" }]);
  });

  test("log controls turn on a log scale", () => {
    const c = { min: 20, max: 20000, log: true };
    expect(toKnob(c, 20)).toBe(0);
    expect(toKnob(c, 632.4555320336759)).toBeCloseTo(0.5);
    expect(fromKnob(c, 0.5)).toBeCloseTo(632.456, 2);
    expect(fromKnob({ min: 0, max: 1, log: false }, 0.25)).toBe(0.25);
  });
});

describe("transport", () => {
  test("play flips to pause with the session, and buttons send commands", () => {
    render(h(Transport));
    expect(texts()).toContain("Play");
    expect(texts()).toContain("120.0 BPM");
    press(up(byText("Play").id).id);
    expect(sent).toEqual([{ type: "play" }]);
    setSnapshot({ ...snapshot(), transport: { ...snapshot().transport, playing: true } });
    expect(texts()).toContain("Pause");
    press(up(byText("Loop").id).id);
    press(up(byText("Undo").id).id);
    expect(sent.slice(1)).toEqual([{ type: "loop", on: false }, { type: "undo" }]);
  });

  test("dragging the tempo is one gesture", () => {
    render(h(Transport));
    const tempo = up(byText("120.0 BPM").id).id;
    dispatch([ev("pointerdown", tempo, 5, 100), ev("pointermove", tempo, 5, 90), ev("pointermove", tempo, 5, 80), ev("pointerup", tempo, 5, 80)]);
    expect(sent).toEqual([
      { type: "tempo", gesture: { phase: "begin" } },
      { type: "tempo", gesture: { phase: "perform", value: 125 } },
      { type: "tempo", gesture: { phase: "perform", value: 130 } },
      { type: "tempo", gesture: { phase: "end" } },
    ]);
  });
});

describe("mixer", () => {
  test("a strip per track: meters, mute, a volume drag and a pan drag", () => {
    render(h(Mixer));
    expect([...nodes.values()].filter((n) => n.kind === "meter").map((n) => n.props?.track)).toEqual([2, 5]);
    expect(texts()).toEqual(expect.arrayContaining(["Bass", "Keys", "0.0 dB", "-6.0 dB", "C", "R50"]));
    const strip = up(byText("0.0 dB").id);
    const fader = nodes.get(strip.children[4])!.children[0];
    // A 100 px fader: press at the middle, drag to the bottom quarter.
    const box = { x: 0, y: 0, w: 18, h: 100 };
    dispatch([ev("pointerdown", fader, 9, 50, {}, box), ev("pointermove", fader, 9, 75, {}, box), ev("pointerup", fader, 9, 75, {}, box)]);
    expect(sent).toEqual([
      { type: "volume", track: 2, gesture: { phase: "begin" } },
      { type: "volume", track: 2, gesture: { phase: "perform", value: -27 } },
      { type: "volume", track: 2, gesture: { phase: "perform", value: -43.5 } },
      { type: "volume", track: 2, gesture: { phase: "end" } },
    ]);
    sent = [];
    const knob = strip.children[2];
    dispatch([ev("pointerdown", knob, 0, 100), ev("pointermove", knob, 0, 25), ev("pointerup", knob, 0, 25)]);
    expect(sent.map((c) => (c as { gesture: { phase: string; value?: number } }).gesture)).toEqual([
      { phase: "begin" },
      { phase: "perform", value: 1 },
      { phase: "end" },
    ]);
    sent = [];
    press(nodes.get(strip.children[6])!.children[0]);
    expect(sent).toEqual([{ type: "mute", track: 2, on: true }]);
  });

  test("MixerStrip alone, with arm", () => {
    render(h(MixerStrip, { id: 5, arm: true }));
    expect(texts()).toContain("●");
    press(up(byText("●").id).id);
    expect(sent).toEqual([{ type: "arm", track: 5, on: true }]);
  });
});

describe("plugin panel", () => {
  test("knobs per control on their scale, one Param gesture per drag, bypass", () => {
    const devices = snapshot().devices[0].devices;
    render(h(DevicePanel, { device: devices[0], track: 2 }));
    expect(texts()).toEqual(expect.arrayContaining(["Subtractive", "instrument", "Cutoff", "1.20 kHz", "Resonance", "0.30"]));
    expect([...nodes.values()].some((n) => n.kind === "meter")).toBe(true);
    const knob = up(byText("Cutoff").id).children[0];
    // 150 px of travel for the whole knob: 75 px up from 1.2 kHz.
    const t0 = toKnob({ min: 20, max: 20000, log: true }, 1200);
    dispatch([ev("pointerdown", knob, 0, 100), ev("pointermove", knob, 0, 25), ev("pointerup", knob, 0, 25)]);
    const v = fromKnob({ min: 20, max: 20000, log: true }, t0 + 0.5);
    expect(sent[0]).toEqual({ type: "param", param: { kind: "instrument", track: 2, param: 0 }, gesture: { phase: "begin" } });
    expect((sent[1] as { gesture: { value: number } }).gesture.value).toBeCloseTo(v, 3);
    expect(sent[2]).toEqual({ type: "param", param: { kind: "instrument", track: 2, param: 0 }, gesture: { phase: "end" } });
    render(h(DevicePanel, { device: devices[1] }));
    sent = [];
    press(up(byText("On").id).id);
    expect(sent).toEqual([{ type: "device", insert: 4, on: false }]);
  });

  test("Control on its own", () => {
    render(h(Control, { control: snapshot().devices[0].devices[0].controls[1] }));
    expect(texts()).toEqual(["Resonance", "0.30"]);
  });
});

describe("arrangement", () => {
  const content = () => [...nodes.values()].find((n) => n.kind === "playhead")!.parent!;
  test("a playhead node, a clip per clip, a header per track", () => {
    render(h(Arrangement));
    const ph = [...nodes.values()].find((n) => n.kind === "playhead")!;
    expect(ph.props).toEqual({ beat0: 0, pxPerBeat: 28, pointerEventsNone: true });
    const layer = nodes.get(nodes.get(content())!.children[2])!;
    expect(layer.children.map((c) => nodes.get(c)!.style)).toEqual([
      expect.objectContaining({ left: 170, top: 25, width: 112, height: 51 }),
      expect.objectContaining({ left: 394, top: 83, width: 224, height: 51 }),
    ]);
  });

  test("pressing the ruler seeks to the nearest beat", () => {
    render(h(Arrangement));
    const c = content();
    dispatch([ev("pointerdown", c, LANES.headerWidth + 5.6 * 28, 10, {}, { x: 0, y: 0, w: 2000, h: 200 }), ev("pointerup", c, 0, 0)]);
    expect(sent).toEqual([{ type: "seek", beat: 6 }]);
  });

  test("dragging a clip previews it and sends one MoveClip on release", () => {
    render(h(Arrangement));
    const c = content();
    const box = { x: 0, y: 0, w: 2000, h: 200 };
    dispatch([ev("pointerdown", c, 200, 40, {}, box), ev("pointermove", c, 200 + 4 * 28 + 3, 100, {}, box)]);
    expect(sent).toEqual([]);
    const layer = nodes.get(nodes.get(c)!.children[2])!;
    expect(nodes.get(layer.children.at(-1)!)!.style).toEqual(expect.objectContaining({ left: 170 + 4 * 28, top: 83, borderWidth: 2 }));
    dispatch([ev("pointerup", c, 0, 0, {}, box)]);
    expect(sent).toEqual([{ type: "moveClip", clip: 10, track: 5, beat: 4 }]);
  });
});
