// Browser mount for @fantasycorp/superb: mounts a React component tree onto an HTML
// <canvas> backed by superb-native-ui compiled to WASM (wasm-bindgen).
//
// Features:
// - React runs natively in the browser's JS engine (no Hermes needed)
// - Live HiDPI devicePixelRatio tracking (ResizeObserver + matchMedia)
// - Hidden DOM accessibility mirror (ARIA roles/labels/values) + hidden IME
//   <input> for native browser composition (CJK/dead-keys) and clipboard paste

import type { ReactNode } from "react";
import type { Command } from "../generated/Command";
import type { Snapshot } from "../generated/Snapshot";
import { createRoot, dispatch, type NativeEvent, type Op, type Root } from "./host";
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
  composition_start?(): string;
  composition_update?(text: string): string;
  composition_end?(text: string): string;
  paste?(text: string): string;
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
  /** The underlying `@fantasycorp/superb` root (call `root.render(...)` to update). */
  root: Root;
  /** Re-reads the canvas layout size and DPR, repainting if needed. */
  resize: () => void;
  /** Schedules a paint on the next animation frame if the screen is dirty. */
  repaint: () => void;
  /** Detaches DOM listeners, removes the hidden a11y/IME mirror, and unmounts React. */
  unmount: () => void;
};

function dispatchJson(json?: string): void {
  if (!json || json === "[]") return;
  const events = JSON.parse(json) as NativeEvent[];
  if (events.length > 0) dispatch(events);
}

type A11yEntry = {
  id: number;
  role?: string;
  label?: string;
  value?: string;
  min?: number;
  max?: number;
  now?: number;
  disabled?: boolean;
  focusable?: boolean;
};

const SR_ONLY_CSS =
  "position:absolute;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;clip:rect(0,0,0,0);white-space:nowrap;border:0;";

/** Mounts a `@fantasycorp/superb` element onto an HTML `<canvas>` using the WASM renderer. */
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
  const a11yNodes = new Map<number, A11yEntry>();
  let a11yContainer: HTMLElement | null = null;
  let imeInput: HTMLInputElement | null = null;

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

  const syncA11yDom = () => {
    if (!a11yContainer || typeof document === "undefined") return;
    while (a11yContainer.firstChild) a11yContainer.removeChild(a11yContainer.firstChild);
    for (const entry of a11yNodes.values()) {
      if (!entry.role && !entry.label && !entry.focusable) continue;
      const el = document.createElement(entry.role === "button" ? "button" : "div");
      el.setAttribute("data-superb-id", String(entry.id));
      if (entry.role) el.setAttribute("role", entry.role);
      if (entry.label) el.setAttribute("aria-label", entry.label);
      if (entry.value !== undefined) el.setAttribute("aria-valuetext", entry.value);
      if (entry.min !== undefined) el.setAttribute("aria-valuemin", String(entry.min));
      if (entry.max !== undefined) el.setAttribute("aria-valuemax", String(entry.max));
      if (entry.now !== undefined) el.setAttribute("aria-valuenow", String(entry.now));
      if (entry.disabled) el.setAttribute("aria-disabled", "true");
      a11yContainer.appendChild(el);
    }
  };

  const trackOpsForA11y = (opsJson: string) => {
    try {
      const ops = JSON.parse(opsJson) as Op[];
      let changed = false;
      for (const op of ops) {
        if (op.op === "create") {
          const p = op.props;
          if (p?.role || p?.accessibilityLabel || p?.focusable) {
            a11yNodes.set(op.id, {
              id: op.id,
              role: p.role,
              label: p.accessibilityLabel,
              value: p.accessibilityValue,
              min: p.accessibilityMin,
              max: p.accessibilityMax,
              now: p.accessibilityNow,
              disabled: p.disabled,
              focusable: p.focusable,
            });
            changed = true;
          }
        } else if (op.op === "props") {
          const p = op.props;
          if (p.role || p.accessibilityLabel || p.focusable) {
            a11yNodes.set(op.id, {
              id: op.id,
              role: p.role,
              label: p.accessibilityLabel,
              value: p.accessibilityValue,
              min: p.accessibilityMin,
              max: p.accessibilityMax,
              now: p.accessibilityNow,
              disabled: p.disabled,
              focusable: p.focusable,
            });
            changed = true;
          } else if (a11yNodes.delete(op.id)) {
            changed = true;
          }
        } else if (op.op === "remove") {
          if (a11yNodes.delete(op.child)) changed = true;
        }
      }
      if (changed) syncA11yDom();
    } catch {
      // Ignore malformed ops in tests.
    }
  };

  // Optional hidden DOM mirror for screen readers + browser IME/paste.
  const onCompStart = () => {
    dispatchJson(screen.composition_start?.());
    scheduleFrame();
  };
  const onCompUpdate = (e: CompositionEvent) => {
    dispatchJson(screen.composition_update?.(e.data ?? ""));
    scheduleFrame();
  };
  const onCompEnd = (e: CompositionEvent) => {
    dispatchJson(screen.composition_end?.(e.data ?? ""));
    if (imeInput) imeInput.value = "";
    scheduleFrame();
  };
  const onPaste = (e: ClipboardEvent) => {
    const text = e.clipboardData?.getData("text/plain") ?? "";
    if (text) {
      e.preventDefault?.();
      dispatchJson(screen.paste?.(text));
      scheduleFrame();
    }
  };

  if (typeof document !== "undefined" && canvas.parentElement) {
    const mirror = document.createElement("div");
    mirror.setAttribute("data-superb-a11y", "true");
    mirror.setAttribute("style", SR_ONLY_CSS);
    a11yContainer = document.createElement("div");
    mirror.appendChild(a11yContainer);

    imeInput = document.createElement("input");
    imeInput.type = "text";
    imeInput.setAttribute("aria-hidden", "true");
    imeInput.tabIndex = -1;
    imeInput.autocomplete = "off";
    imeInput.addEventListener("compositionstart", onCompStart as EventListener);
    imeInput.addEventListener("compositionupdate", onCompUpdate as EventListener);
    imeInput.addEventListener("compositionend", onCompEnd as EventListener);
    imeInput.addEventListener("paste", onPaste as EventListener);
    mirror.appendChild(imeInput);

    canvas.parentElement.appendChild(mirror);
  }

  const prevCommit = g.__superbCommit;
  const prevCommand = g.__superbCommand;
  const prevClipWrite = g.__superbClipboardWrite;
  g.__superbCommit = (opsJson: string) => {
    screen.commit(opsJson);
    trackOpsForA11y(opsJson);
    scheduleFrame();
  };
  if (onCommand) {
    g.__superbCommand = (cmdJson: string) => {
      onCommand(JSON.parse(cmdJson) as Command);
    };
  }
  g.__superbClipboardWrite = (text: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(text).catch(() => {});
    }
  };

  let dprMql: MediaQueryList | null = null;
  const watchDpr = (dpr: number) => {
    if (options.dpr !== undefined || typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return;
    }
    dprMql?.removeEventListener?.("change", onDprChange);
    dprMql = window.matchMedia(`(resolution: ${dpr}dppx)`);
    dprMql.addEventListener?.("change", onDprChange);
  };
  const onDprChange = () => syncSize();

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
    watchDpr(dpr);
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
  canvas.addEventListener("compositionstart", onCompStart as EventListener);
  canvas.addEventListener("compositionupdate", onCompUpdate as EventListener);
  canvas.addEventListener("compositionend", onCompEnd as EventListener);
  canvas.addEventListener("paste", onPaste as EventListener);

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
      dprMql?.removeEventListener?.("change", onDprChange);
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
      canvas.removeEventListener("compositionstart", onCompStart as EventListener);
      canvas.removeEventListener("compositionupdate", onCompUpdate as EventListener);
      canvas.removeEventListener("compositionend", onCompEnd as EventListener);
      canvas.removeEventListener("paste", onPaste as EventListener);
      if (imeInput) {
        imeInput.removeEventListener("compositionstart", onCompStart as EventListener);
        imeInput.removeEventListener("compositionupdate", onCompUpdate as EventListener);
        imeInput.removeEventListener("compositionend", onCompEnd as EventListener);
        imeInput.removeEventListener("paste", onPaste as EventListener);
      }
      a11yContainer?.parentElement?.remove();
      root.unmount();
      g.__superbCommit = prevCommit;
      g.__superbCommand = prevCommand;
      g.__superbClipboardWrite = prevClipWrite;
    },
  };
}
