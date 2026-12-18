import { describe, expect, test } from "bun:test";
import { createElement as h } from "react";
import {
  Button,
  Meter,
  Pressable,
  Text,
  ThemeProvider,
  Transport,
  View,
  cn,
  createRoot,
  cva,
  dispatch,
  setSnapshot,
  themes,
  tw,
  withAlpha,
  type Op,
} from "../src";
import { snapshot } from "./fixture";

type Node = { id: number; kind: string; style: Record<string, unknown>; text?: string; props?: Record<string, unknown>; parent?: number };

function mount(el: ReturnType<typeof h>) {
  const nodes = new Map<number, Node>();
  nodes.set(0, { id: 0, kind: "root", style: {} });
  const root = createRoot((ops: Op[]) => {
    for (const o of ops) {
      if (o.op === "create") nodes.set(o.id, { id: o.id, kind: o.kind, style: o.style as Record<string, unknown>, text: o.text, props: o.props });
      else if (o.op === "text") nodes.get(o.id)!.text = o.text;
      else if (o.op === "style") nodes.get(o.id)!.style = o.style as Record<string, unknown>;
      else if (o.op === "props") nodes.get(o.id)!.props = o.props;
      else if (o.op === "append" || o.op === "insert") nodes.get(o.child)!.parent = o.parent;
    }
  });
  root.render(el);
  return {
    nodes,
    findText: (t: string) => [...nodes.values()].find((n) => n.kind === "text" && n.text === t),
    unmount: () => root.unmount(),
  };
}

describe("cn and cva", () => {
  test("cn joins strings and arrays while skipping falsy values", () => {
    expect(cn("flex", false, null, undefined, ["gap-2", "p-3"], "", "bg-card")).toBe("flex gap-2 p-3 bg-card");
  });

  test("cva resolves variants, defaults, and extra className", () => {
    const badge = cva("px-2 rounded", {
      variants: { tone: { neutral: "bg-muted", danger: "bg-destructive" } },
      defaultVariants: { tone: "neutral" },
    });
    expect(badge()).toBe("px-2 rounded bg-muted");
    expect(badge({ tone: "danger", className: "border" })).toBe("px-2 rounded bg-destructive border");
  });
});

describe("tw utility resolver", () => {
  test("resolves layout, spacing, sizing, typography, and per-side borders", () => {
    const s = tw(
      "flex-row items-center justify-between gap-2 p-3 px-4 w-[120px] h-10 rounded-md border-b-2 border-b-border border-r text-[13px] font-mono font-semibold tracking-wider opacity-50",
      themes.hardware,
    );
    expect(s.flexDirection).toBe("row");
    expect(s.alignItems).toBe("center");
    expect(s.justifyContent).toBe("space-between");
    expect(s.gap).toBe(8);
    expect(s.padding).toBe(12);
    expect(s.paddingHorizontal).toBe(16);
    expect(s.width).toBe(120);
    expect(s.height).toBe(40);
    expect(s.borderRadius).toBe(themes.hardware.radius + 2);
    expect(s.borderBottomWidth).toBe(2);
    expect(s.borderBottomColor).toBe(themes.hardware.border);
    expect(s.borderRightWidth).toBe(1);
    expect(s.fontSize).toBe(13);
    expect(s.fontFamily).toBe(themes.hardware.fontMono);
    expect(s.fontWeight).toBe("600");
    expect(s.letterSpacing).toBe(1);
    expect(s.opacity).toBe(0.5);
  });

  test("resolves shadcn semantic tokens, opacity modifiers, and arbitrary colors", () => {
    const s = tw("bg-primary/20 text-card-foreground border-[#18181b]", themes.dark);
    expect(s.backgroundColor).toBe(withAlpha(themes.dark.primary, 0.2));
    expect(s.color).toBe(themes.dark.cardForeground);
    expect(s.borderColor).toBe("#18181b");

    const hw = tw("bg-background text-foreground border-border", themes.hardware);
    expect(hw.backgroundColor).toBe(themes.hardware.background);
    expect(hw.color).toBe(themes.hardware.foreground);
    expect(hw.borderColor).toBe(themes.hardware.border);
  });

  test("applies hover:, active:, and focus: variants only for matching state", () => {
    const cls = "bg-secondary hover:bg-accent active:bg-primary focus:border-ring";
    expect(tw(cls, themes.dark).backgroundColor).toBe(themes.dark.secondary);
    expect(tw(cls, themes.dark, { hovered: true }).backgroundColor).toBe(themes.dark.accent);
    expect(tw(cls, themes.dark, { pressed: true }).backgroundColor).toBe(themes.dark.primary);
    expect(tw(cls, themes.dark, { focused: true }).borderColor).toBe(themes.dark.ring);
  });
});

describe("ThemeProvider and className on components", () => {
  test("ThemeProvider switches presets, supports partial overrides, and themes Meter colors", () => {
    const tree = mount(
      h(
        ThemeProvider,
        { theme: { ...themes.hardware, primary: "#e05a2b" } },
        h(
          View,
          { className: "bg-background p-2", style: { padding: 20 } },
          h(Meter, { track: 2 }),
          h(Text, { className: "text-primary" }, "ok"),
        ),
      ),
    );
    const box = [...tree.nodes.values()].find((n) => n.kind === "view" && n.parent === 0);
    expect(box?.style.backgroundColor).toBe(themes.hardware.background);
    expect(box?.style.padding).toBe(20); // style overrides className

    const meter = [...tree.nodes.values()].find((n) => n.kind === "meter");
    expect(meter?.props?.meterColors).toEqual([themes.hardware.meterLow, themes.hardware.meterMid, themes.hardware.meterHigh]);
    expect(meter?.style.backgroundColor).toBe(themes.hardware.meterBackground);

    const text = [...tree.nodes.values()].find((n) => n.kind === "text");
    expect(text?.style.color).toBe("#e05a2b");
    tree.unmount();
  });

  test("Pressable resolves hover: className on pointerenter and className overrides Transport", () => {
    setSnapshot(snapshot());
    const tree = mount(
      h(
        ThemeProvider,
        { theme: themes.hardware },
        h(
          Transport,
          { className: "p-4 rounded-none" },
          h(Pressable, { className: "bg-secondary hover:bg-accent" }, h(Text, null, "HoverMe")),
          h(Button, { label: "Custom", onPress: () => {}, className: "rounded-full" }),
        ),
      ),
    );
    const rootView = [...tree.nodes.values()].find((n) => n.kind === "view" && n.parent === 0);
    expect(rootView?.style.padding).toBe(16);
    expect(rootView?.style.borderRadius).toBe(0);

    const label = tree.findText("HoverMe")!;
    const pressable = tree.nodes.get(label.parent!)!;
    expect(pressable.style.backgroundColor).toBe(themes.hardware.secondary);
    dispatch([
      {
        type: "pointerenter",
        path: [{ id: pressable.id, x: 0, y: 0, w: 40, h: 20 }],
        x: 5,
        y: 5,
        repeat: false,
        mods: { shift: false, ctrl: false, alt: false, meta: false },
      },
    ]);
    expect(tree.nodes.get(pressable.id)?.style.backgroundColor).toBe(themes.hardware.accent);

    const customBtn = tree.nodes.get(tree.findText("Custom")!.parent!)!;
    expect(customBtn.style.borderRadius).toBe(9999);
    tree.unmount();
  });
});
