// @fantasycorp/superb in a browser or a webview such as Tauri's: what the
// package's "browser" entry (index.browser.ts) gives instead of the native
// createRoot. It draws on a <canvas> with Superb's renderer compiled to
// WebAssembly (pkg/, shipped in this package) and shows the session of the
// Tauri app the page runs in, or the Link you pass.

import type { ReactNode } from "react";
import init, { BrowserScreen } from "../../pkg/superb.js";
import wasm from "../../pkg/wasm.js";
import { mountBrowser, type BrowserHandle, type BrowserHighRate } from "./browser";
import type { Frame } from "./frame";
import { createRoot as hostRoot, type Root } from "../host";
import { rootOptions, tauriLink, type RootOptions, type Send } from "./link";
import { applyEvent, getSnapshot, setSnapshot } from "./session";

let renderer: Promise<unknown> | null = null;

/** A canvas filling the page, made once. */
function pageCanvas(): HTMLCanvasElement {
  const found = document.querySelector<HTMLCanvasElement>("canvas[data-superb]");
  if (found) return found;
  document.documentElement.style.height = "100%";
  Object.assign(document.body.style, { margin: "0", height: "100%", overflow: "hidden" });
  const canvas = document.createElement("canvas");
  canvas.setAttribute("data-superb", "");
  Object.assign(canvas.style, { display: "block", width: "100%", height: "100%", outline: "none" });
  document.body.appendChild(canvas);
  return canvas;
}

/** Base64 to bytes. */
function bytes(base64: string): Uint8Array {
  const from = (Uint8Array as unknown as { fromBase64?: (s: string) => Uint8Array }).fromBase64;
  if (from) return from(base64);
  const text = atob(base64);
  const out = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) out[i] = text.charCodeAt(i);
  return out;
}

/** The meters and playhead as the canvas takes them. */
function highRate(frame: Frame): BrowserHighRate {
  return {
    playing: frame.playing,
    beats: frame.beats,
    meters: frame.meters.map((m) => [m.track, m.left, m.right] as const),
  };
}

/** A root for `root.render(<App />)` on a canvas: the page's own unless
 * `options.canvas` names one. The renderer loads first, so what is
 * rendered before it is ready appears once it is. */
export function createRoot(given: RootOptions | Send = {}): Root {
  const options = rootOptions(given);
  if (options.send) return hostRoot(options.send);
  let handle: BrowserHandle | null = null;
  let pending: ReactNode = null;
  let gone = false;

  const start = async () => {
    renderer ??= init({ module_or_path: bytes(wasm) });
    await renderer;
    const link = options.link === undefined ? tauriLink() : options.link;
    const snapshot = link ? await link.snapshot() : undefined;
    if (gone) return;
    let frame: Frame | null = null;
    let pulling = false;
    const pull = () => {
      if (!link || pulling) return;
      pulling = true;
      link
        .pull()
        .then(({ events, frame: f }) => {
          if (events.length) setSnapshot(events.reduce(applyEvent, getSnapshot()));
          frame = f;
        })
        .catch((e) => console.error(`@fantasycorp/superb: ${String(e)}`))
        .finally(() => (pulling = false));
    };
    handle = mountBrowser(pending, options.canvas ?? pageCanvas(), {
      screen: new BrowserScreen(),
      snapshot,
      onCommand: link ? (command) => link.send(command) : undefined,
      highRate: link
        ? () => {
            pull();
            return frame ? highRate(frame) : null;
          }
        : undefined,
    });
  };
  start().catch((e) => console.error(`@fantasycorp/superb: ${String(e)}`));

  return {
    render(node) {
      pending = node;
      handle?.root.render(node);
    },
    unmount() {
      gone = true;
      handle?.unmount();
    },
  };
}

/** Kept for code written before createRoot connected itself: does
 * nothing in a browser. */
export function connect(): void {}
