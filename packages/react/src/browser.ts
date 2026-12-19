// Browser mount for @superb/react: mounts a React component tree onto an HTML
// <canvas> backed by superb-native-ui compiled to WASM (wasm-bindgen).
//
// React runs natively in the browser's JS engine (no Hermes needed); the WASM
// module handles tree ops, taffy flexbox layout, pointer/wheel/keyboard
// hit-testing, high-rate meter/playhead updates, and HiDPI Canvas 2D painting.

import type { ReactNode } from "react";
import type { Command } from "../generated/Command";
import type { Snapshot } from "../generated/Snapshot";
import { createRoot, dispatch, type NativeEvent, type Root } from "./host";
import { setSnapshot } from "./session";

/** Minimal interface implemented by `superb-native-ui`'s wasm-bindgen `BrowserScreen`. */
export interface WasmScreen {
  attach(ctx: CanvasRenderingContext2D): void;
  commit(opsJson: string): void;
  /** Returns the events for the content as JSON (a `resize` when the size changed). */
  resize(width: number, height: number, dpr: number): string | void;
  high_rate(playing: boolean, beats: number, metersFlat: Float64Array, dt: number): boolean;
  needs_redraw(): boolean;
  paint(ctx: CanvasRenderingContext2D): void;
  set_mods(shift: boolean, ctrl: boolean, alt: boolean, meta: boolean): void;
  pointer_move(x: number, y: number): string;
  pointer_down(button: number): string;
  pointer_up(button: number): string;
  pointer_leave(): string;
  wheel(dx: number, dy: number): string;
  key(down: boolean, key: string, code: string, repeat: boolean): string;
  free?(): void;
}

/** One high-rate frame (60 fps meters + playhead) painted without re-rendering React. */
export type BrowserHighRate = {
  playing: boolean;
  beats: number;
  /** `[trackId, leftPeak, rightPeak]` tuples (linear 0..1+). */
  meters: readonly (readonly [number, number, number])[];
};

export type MountBrowserOptions = {
  /** A constructed `BrowserScreen` from `superb-native-ui`'s wasm-bindgen bundle. */
  screen: WasmScreen;
  /** Called whenever a component sends a bridge `Command` (Transport, Mixer, etc.). */
  onCommand?: (command: Command) => void;
  /** Optional initial session snapshot. */
  snapshot?: Snapshot;
  /** Optional high-rate source polled in `requestAnimationFrame` for meters and playhead. */
  highRate?: () => BrowserHighRate | null | undefined;
  /** Device pixel ratio override (defaults to `window.devicePixelRatio || 1`). */
  dpr?: number;
};

export type BrowserHandle = {
  /** The underlying `@superb/react` root (call `root.render(...)` to update). */
  root: Root;
  /** Re-reads the canvas layout size and repaints if needed. */
  resize: () => void;
  /** Schedules a paint on the next animation frame if the screen is dirty. */
  repaint: () => void;
  /** Detaches DOM listeners, cancels animation frames, and unmounts the React tree. */
  unmount: () => void;
};

function dispatchJson(json: string): void {
  if (!json || json === "[]") return;
  const events = JSON.parse(json) as NativeEvent[];
  if (events.length > 0) dispatch(events);
}

/** Mounts a `@superb/react` element onto an HTML `<canvas>` using the WASM renderer. */
export function mountBrowser(
  element: ReactNode,
  canvas: HTMLCanvasElement,
  options: MountBrowserOptions,
): BrowserHandle {
  const ctx = canvas.getContext("2d");
  if (!ctx) {
    throw new Error("mountBrowser: failed to acquire 2D canvas context");
  }

  const { screen, onCommand, highRate } = options;
  const g = globalThis as Record<string, any>;
  screen.attach(ctx);

  let rafId = 0;
  let unmounted = false;
  let lastTime = typeof performance !== "undefined" ? performance.now() : 0;
  let meterBuf = new Float64Array(0);

  const paintIfDirty = () => {
    if (unmounted) return;
    if (screen.needs_redraw()) {
      screen.paint(ctx);
    }
  };

  const step = (now: number) => {
    rafId = 0;
    if (unmounted) return;
    const dt = lastTime > 0 ? Math.min(Math.max((now - lastTime) / 1000, 0), 0.1) : 1 / 60;
    lastTime = now;

    let keepPolling = false;
    if (highRate) {
      const hr = highRate();
      if (hr) {
        const needed = hr.meters.length * 3;
        if (meterBuf.length !== needed) meterBuf = new Float64Array(needed);
        for (let i = 0; i < hr.meters.length; i++) {
          const [t, l, r] = hr.meters[i];
          meterBuf[i * 3] = t;
          meterBuf[i * 3 + 1] = l;
          meterBuf[i * 3 + 2] = r;
        }
        keepPolling = screen.high_rate(hr.playing, hr.beats, meterBuf, dt);
      }
    }

    paintIfDirty();
    if (keepPolling || highRate) {
      scheduleFrame();
    }
  };

  const scheduleFrame = () => {
    if (unmounted || rafId !== 0) return;
    if (typeof requestAnimationFrame === "function") {
      rafId = requestAnimationFrame(step);
    } else {
      paintIfDirty();
    }
  };

  const prevCommit = g.__superbCommit;
  const prevCommand = g.__superbCommand;
  g.__superbCommit = (opsJson: string) => {
    screen.commit(opsJson);
    scheduleFrame();
  };
  if (onCommand) {
    g.__superbCommand = (cmdJson: string) => {
      onCommand(JSON.parse(cmdJson) as Command);
    };
  }

  const syncSize = () => {
    if (unmounted) return;
    const rect = canvas.getBoundingClientRect();
    const w = Math.max(1, Math.round(rect.width || canvas.clientWidth || canvas.width || 800));
    const h = Math.max(1, Math.round(rect.height || canvas.clientHeight || canvas.height || 500));
    const dpr = options.dpr ?? (typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1);
    const pw = Math.round(w * dpr);
    const ph = Math.round(h * dpr);
    if (canvas.width !== pw) canvas.width = pw;
    if (canvas.height !== ph) canvas.height = ph;
    const sized = screen.resize(w, h, dpr);
    if (typeof sized === "string") dispatchJson(sized);
    paintIfDirty();
  };

  const localXY = (e: { clientX: number; clientY: number }): [number, number] => {
    const rect = canvas.getBoundingClientRect();
    return [e.clientX - rect.left, e.clientY - rect.top];
  };

  const syncMods = (e: { shiftKey?: boolean; ctrlKey?: boolean; altKey?: boolean; metaKey?: boolean }) => {
    screen.set_mods(!!e.shiftKey, !!e.ctrlKey, !!e.altKey, !!e.metaKey);
  };

  const onPointerMove = (e: PointerEvent) => {
    syncMods(e);
    const [x, y] = localXY(e);
    dispatchJson(screen.pointer_move(x, y));
    scheduleFrame();
  };
  const onPointerDown = (e: PointerEvent) => {
    canvas.focus?.();
    try {
      canvas.setPointerCapture?.(e.pointerId);
    } catch {
      // Synthetic events in tests may not have an active pointerId.
    }
    syncMods(e);
    const [x, y] = localXY(e);
    dispatchJson(screen.pointer_move(x, y));
    dispatchJson(screen.pointer_down(e.button));
    scheduleFrame();
  };
  const onPointerUp = (e: PointerEvent) => {
    syncMods(e);
    const [x, y] = localXY(e);
    dispatchJson(screen.pointer_move(x, y));
    dispatchJson(screen.pointer_up(e.button));
    scheduleFrame();
  };
  const onPointerLeave = () => {
    dispatchJson(screen.pointer_leave());
    scheduleFrame();
  };
  const onWheel = (e: WheelEvent) => {
    e.preventDefault?.();
    syncMods(e);
    dispatchJson(screen.wheel(e.deltaX, e.deltaY));
    scheduleFrame();
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Tab") e.preventDefault?.();
    syncMods(e);
    dispatchJson(screen.key(true, e.key, e.code, e.repeat));
    scheduleFrame();
  };
  const onKeyUp = (e: KeyboardEvent) => {
    syncMods(e);
    dispatchJson(screen.key(false, e.key, e.code, e.repeat));
    scheduleFrame();
  };

  if (canvas.tabIndex < 0) canvas.tabIndex = 0;
  canvas.addEventListener("pointermove", onPointerMove as EventListener);
  canvas.addEventListener("pointerdown", onPointerDown as EventListener);
  canvas.addEventListener("pointerup", onPointerUp as EventListener);
  canvas.addEventListener("pointerleave", onPointerLeave as EventListener);
  canvas.addEventListener("wheel", onWheel as EventListener, { passive: false });
  canvas.addEventListener("keydown", onKeyDown as EventListener);
  canvas.addEventListener("keyup", onKeyUp as EventListener);

  let ro: ResizeObserver | null = null;
  if (typeof ResizeObserver !== "undefined") {
    ro = new ResizeObserver(syncSize);
    ro.observe(canvas);
  }
  const onWinResize = () => syncSize();
  if (typeof window !== "undefined") {
    window.addEventListener("resize", onWinResize);
  }

  if (options.snapshot) {
    setSnapshot(options.snapshot);
  }

  const root = createRoot();
  syncSize();
  root.render(element);
  paintIfDirty();
  if (highRate) scheduleFrame();

  return {
    root,
    resize: syncSize,
    repaint: scheduleFrame,
    unmount: () => {
      if (unmounted) return;
      unmounted = true;
      if (rafId !== 0 && typeof cancelAnimationFrame === "function") {
        cancelAnimationFrame(rafId);
      }
      ro?.disconnect();
      if (typeof window !== "undefined") {
        window.removeEventListener("resize", onWinResize);
      }
      canvas.removeEventListener("pointermove", onPointerMove as EventListener);
      canvas.removeEventListener("pointerdown", onPointerDown as EventListener);
      canvas.removeEventListener("pointerup", onPointerUp as EventListener);
      canvas.removeEventListener("pointerleave", onPointerLeave as EventListener);
      canvas.removeEventListener("wheel", onWheel as EventListener);
      canvas.removeEventListener("keydown", onKeyDown as EventListener);
      canvas.removeEventListener("keyup", onKeyUp as EventListener);
      root.unmount();
      g.__superbCommit = prevCommit;
      g.__superbCommand = prevCommand;
    },
  };
}
