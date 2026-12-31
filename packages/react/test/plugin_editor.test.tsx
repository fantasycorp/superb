// A plugin's editor: the plugin the host sends, read with hooks, and the
// typed commands its controls send back.

import { beforeEach, describe, expect, it } from "bun:test";
import type { ReactElement } from "react";
import { dispatch, Meter, View, type NativeEvent, type Op } from "../src";
import { createRoot, Knob, ParamControl, PluginError, Presets, setPlugin, useParam, usePlugin } from "../src/plugin";
import type { PluginCommand } from "../generated/PluginCommand";
import type { PluginSnapshot } from "../generated/PluginSnapshot";

const plugin = (): PluginSnapshot => ({
  revision: 1,
  name: "Drive UI",
  vendor: "Acme",
  version: "1.0.0",
  kind: "effect",
  params: [
    { index: 0, key: "drive", name: "Drive", min: 0, max: 36, default: 12, value: 12, normalized: 1 / 3, unit: "dB", steps: 0, labels: [], display: "12.0 dB" },
    { index: 1, key: "tone", name: "Tone", min: 400, max: 18000, default: 6000, value: 6000, normalized: 0.7, unit: "Hz", steps: 0, labels: [], display: "6000 Hz" },
    { index: 2, key: "mode", name: "Mode", min: 0, max: 1, default: 0, value: 0, normalized: 0, unit: "", steps: 1, labels: ["Soft", "Hard"], display: "Soft" },
  ],
  presets: ["Warm", "Bright"],
  preset: null,
  panicked: false,
});

const g = globalThis as Record<string, unknown>;
let sent: PluginCommand[] = [];
type Node = { id: number; kind: string; text?: string; props?: Record<string, unknown>; children: number[]; parent?: number };
let nodes = new Map<number, Node>();

function apply(ops: Op[]) {
  for (const o of ops) {
    if (o.op === "create") nodes.set(o.id, { id: o.id, kind: o.kind, text: o.text, props: o.props, children: [] });
    else if (o.op === "text") nodes.get(o.id)!.text = o.text;
    else if (o.op === "append" || o.op === "insert") {
      nodes.get(o.parent)?.children.push(o.child);
      nodes.get(o.child)!.parent = o.parent;
    } else if (o.op === "remove") {
      const p = nodes.get(o.parent);
      if (p) p.children = p.children.filter((c) => c !== o.child);
    }
  }
}

const texts = () => [...nodes.values()].filter((n) => n.kind === "text").map((n) => n.text);
const path = (id: number) => {
  const out = [];
  for (let n: Node | undefined = nodes.get(id); n; n = n.parent !== undefined ? nodes.get(n.parent) : undefined) out.push({ id: n.id, x: 0, y: 0, w: 46, h: 46 });
  return out;
};
const ev = (type: NativeEvent["type"], id: number, y: number, more: Partial<NativeEvent> = {}): NativeEvent => ({
  type,
  path: path(id),
  x: 5,
  y,
  button: 0,
  repeat: false,
  mods: { shift: false, ctrl: false, alt: false, meta: false },
  ...more,
});

let root: ReturnType<typeof createRoot> | null = null;
function render(el: ReactElement) {
  root?.unmount();
  nodes = new Map([[0, { id: 0, kind: "view", children: [] }]]);
  root = createRoot(apply);
  root.render(el);
}

beforeEach(() => {
  sent = [];
  g.__superbSend = (json: string) => sent.push(JSON.parse(json));
  setPlugin(plugin());
});

describe("a plugin editor", () => {
  it("reads the plugin the host sends, through its entry point too", () => {
    let name = "";
    let drive = "";
    function Editor() {
      name = usePlugin().name;
      drive = useParam("drive").display;
      return <View />;
    }
    render(<Editor />);
    expect(name).toBe("Drive UI");
    expect(drive).toBe("12.0 dB");
    (g.__superbPlugin as (json: string) => void)(JSON.stringify({ ...plugin(), name: "Renamed" }));
    render(<Editor />);
    expect(name).toBe("Renamed");
  });

  it("finds a parameter by key, name, index or generated entry", () => {
    const seen: string[] = [];
    function Editor() {
      seen.push(useParam("drive").name, useParam("Tone").name, useParam(2).name, useParam({ index: 1 }).key);
      return <View />;
    }
    render(<Editor />);
    expect(seen).toEqual(["Drive", "Tone", "Mode", "tone"]);
  });

  it("a knob shows the plugin's own text and sends one gesture per drag", () => {
    render(<Knob param={{ index: 0 }} />);
    expect(texts()).toContain("Drive");
    expect(texts()).toContain("12.0 dB");
    const knob = [...nodes.values()].find((n) => n.props?.focusable)!;
    dispatch([ev("pointerdown", knob.id, 100), ev("pointermove", knob.id, 85), ev("pointerup", knob.id, 85)]);
    expect(sent.map((c) => c.type)).toEqual(["begin", "setNormalized", "end"]);
    const set = sent[1] as Extract<PluginCommand, { type: "setNormalized" }>;
    expect(set.index).toBe(0);
    expect(set.normalized).toBeCloseTo(1 / 3 + 15 / 150);
  });

  it("a meter shows the output, or one of the plugin's own meters", () => {
    render(
      <View>
        <Meter />
        <Meter meter={{ index: 1 }} max={20} from="top" color="#112233" />
        <Meter meter={{ index: 0 }} min={-6} max={6} />
      </View>,
    );
    const props = [...nodes.values()].filter((n) => n.kind === "meter").map((n) => n.props!);
    expect(props[0].track).toBe(0);
    expect(props[0].meter).toBeUndefined();
    expect(props[1]).toEqual({ meter: 1, range: [0, 20], from: "top", fill: "#112233" });
    expect(props[2].range).toEqual([-6, 6]);
    expect(props[2].from).toBeUndefined();
  });

  it("a switch flips in one gesture, and presets load by index", () => {
    render(
      <View>
        <ParamControl param="mode" />
        <Presets />
      </View>,
    );
    expect(texts()).toContain("Soft");
    expect(texts()).toContain("Presets");
    const press = (label: string) => {
      const text = [...nodes.values()].find((n) => n.kind === "text" && n.text === label)!;
      const button = nodes.get(text.parent!)!;
      dispatch([ev("pointerdown", button.id, 5), ev("pointerup", button.id, 5, { hits: [button.id] })]);
    };
    press("Soft");
    expect(sent).toEqual([
      { type: "begin", index: 2 },
      { type: "set", index: 2, value: 1 },
      { type: "end", index: 2 },
    ]);
    sent = [];
    press("›");
    expect(sent).toEqual([{ type: "preset", index: 0 }]);
  });
});

describe("a plugin that panicked", () => {
  it("shows a notice only once the processor has failed", () => {
    render(<PluginError />);
    expect(texts()).toEqual([]);
    setPlugin({ ...plugin(), panicked: true });
    render(<PluginError />);
    expect(texts().join(" ")).toContain("Drive UI stopped");
  });
});
