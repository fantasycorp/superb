import { describe, expect, test } from "bun:test";
import { Button, Text, ThemeProvider, themes, View } from "../src";
import { mountBrowser, type WasmScreen } from "../src/daw";

type Listener = (e: any) => void;

function fakeCanvas(width = 640, height = 360) {
  const listeners = new Map<string, Set<Listener>>();
  const ctx = {} as CanvasRenderingContext2D;
  const canvas = {
    width,
    height,
    clientWidth: width,
    clientHeight: height,
    tabIndex: -1,
    getContext: (kind: string) => (kind === "2d" ? ctx : null),
    getBoundingClientRect: () => ({ left: 10, top: 20, width, height, right: 10 + width, bottom: 20 + height }),
    focus: () => {},
    addEventListener: (type: string, fn: Listener) => {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type)!.add(fn);
    },
    removeEventListener: (type: string, fn: Listener) => {
      listeners.get(type)?.delete(fn);
    },
    emit: (type: string, e: any = {}) => {
      listeners.get(type)?.forEach((fn) => fn(e));
    },
    listenerCount: () => [...listeners.values()].reduce((n, s) => n + s.size, 0),
  };
  return { canvas: canvas as unknown as HTMLCanvasElement & { emit: (t: string, e?: any) => void; listenerCount: () => number }, ctx };
}

function fakeScreen() {
  let dirty = false;
  const commits: string[] = [];
  let paints = 0;
  let lastSize: [number, number, number] | null = null;
  let attached = false;
  let lastKey: [boolean, string, string] | null = null;
  let pressTargetId: number | null = null;

  const screen: WasmScreen & {
    commits: string[];
    paints: () => number;
    lastSize: () => [number, number, number] | null;
    attached: () => boolean;
    lastKey: () => [boolean, string, string] | null;
    setPressTarget: (id: number) => void;
  } = {
    commits,
    paints: () => paints,
    lastSize: () => lastSize,
    attached: () => attached,
    lastKey: () => lastKey,
    setPressTarget: (id: number) => {
      pressTargetId = id;
    },
    attach: () => {
      attached = true;
    },
    commit: (json: string) => {
      commits.push(json);
      dirty = true;
    },
    resize: (w: number, h: number, dpr: number) => {
      lastSize = [w, h, dpr];
      dirty = true;
    },
    high_rate: () => false,
    needs_redraw: () => dirty,
    paint: () => {
      paints += 1;
      dirty = false;
    },
    set_mods: () => {},
    pointer_move: () => "[]",
    pointer_down: () => {
      if (pressTargetId == null) return "[]";
      return JSON.stringify([
        {
          type: "pointerdown",
          path: [{ id: pressTargetId, x: 0, y: 0, w: 80, h: 30 }],
          x: 20,
          y: 15,
          button: 0,
          repeat: false,
          mods: { shift: false, ctrl: false, alt: false, meta: false },
        },
      ]);
    },
    pointer_up: () => {
      if (pressTargetId == null) return "[]";
      return JSON.stringify([
        {
          type: "pointerup",
          hits: [pressTargetId],
          path: [{ id: pressTargetId, x: 0, y: 0, w: 80, h: 30 }],
          x: 20,
          y: 15,
          button: 0,
          repeat: false,
          mods: { shift: false, ctrl: false, alt: false, meta: false },
        },
      ]);
    },
    pointer_leave: () => "[]",
    wheel: () => "[]",
    key: (down: boolean, key: string, code: string) => {
      lastKey = [down, key, code];
      return "[]";
    },
  };
  return screen;
}

describe("mountBrowser", () => {
  test("mounts React tree onto canvas, handles HiDPI resize, pointer press, keyboard, and unmount", () => {
    const { canvas } = fakeCanvas(800, 480);
    const screen = fakeScreen();
    let clicks = 0;

    const handle = mountBrowser(
      <ThemeProvider theme={themes.hardware}>
        <View className="flex-1 p-3 bg-background">
          <Button label="Play" onPress={() => { clicks += 1; }} />
          <Text>Browser WASM</Text>
        </View>
      </ThemeProvider>,
      canvas,
      { screen, dpr: 2 },
    );

    expect(screen.attached()).toBe(true);
    expect(screen.lastSize()).toEqual([800, 480, 2]);
    expect(canvas.width).toBe(1600);
    expect(canvas.height).toBe(960);
    expect(screen.commits.length).toBeGreaterThan(0);
    expect(screen.paints()).toBeGreaterThan(0);
    expect(canvas.listenerCount()).toBe(11);

    // Find the Button's Pressable node id from the committed ops and simulate a click.
    const ops = screen.commits.flatMap((c) => JSON.parse(c) as any[]);
    const playText = ops.find((o) => o.op === "create" && o.text === "Play");
    const parentAppend = ops.find((o) => o.op === "append" && o.child === playText.id);
    screen.setPressTarget(parentAppend.parent);

    canvas.emit("pointerdown", { clientX: 30, clientY: 35, button: 0, pointerId: 1 });
    canvas.emit("pointerup", { clientX: 30, clientY: 35, button: 0, pointerId: 1 });
    expect(clicks).toBe(1);

    canvas.emit("keydown", { key: " ", code: "Space", repeat: false });
    expect(screen.lastKey()).toEqual([true, " ", "Space"]);

    handle.unmount();
    expect(canvas.listenerCount()).toBe(0);
  });
});
