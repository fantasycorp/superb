// How a screen in a browser or a webview reaches the session: a Link sends
// the commands React's controls make and pulls what changed. createRoot
// uses tauriLink() by itself inside a Tauri app (with tauri-plugin-superb);
// pass your own Link for anything else (a WebSocket to a local engine).

import type { Command } from "../generated/Command";
import type { Event } from "../generated/Event";
import type { Snapshot } from "../generated/Snapshot";
import type { Op } from "./host";
import { decodeFrame, type Frame } from "./frame";

/** A connection from a screen to the session. */
export type Link = {
  /** The session as it is now. */
  snapshot(): Promise<Snapshot>;
  /** Sends a command (a press, a fader move) to the session. */
  send(command: Command): void;
  /** What changed since the last pull, and the meters and playhead now. */
  pull(): Promise<{ events: Event[]; frame: Frame | null }>;
};

/** Where and how createRoot draws, and the session it shows. Natively
 * (Hermes: a plugin editor, superb::ui::app) none of it is needed: the window
 * and the session are the host's. */
export type RootOptions = {
  /** Browser: the canvas to draw on. Default: one filling the page. */
  canvas?: HTMLCanvasElement;
  /** Browser: the session. Default: tauriLink(), or none outside Tauri.
   * `null` shows no session. */
  link?: Link | null;
  /** Where each commit's ops go instead of a renderer (tests). */
  send?: Send;
};

/** Takes each commit's ops. */
export type Send = (ops: Op[]) => void;

/** The options, from what createRoot was given: options, or a Send. */
export const rootOptions = (given: RootOptions | Send = {}): RootOptions =>
  typeof given === "function" ? { send: given } : given;

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

/** The session of the Tauri app this page runs in, through
 * tauri-plugin-superb; `null` outside Tauri. */
export function tauriLink(): Link | null {
  const g = globalThis as Record<string, any>;
  const invoke: Invoke | undefined = g.__TAURI_INTERNALS__?.invoke ?? g.__TAURI__?.core?.invoke;
  if (typeof invoke !== "function") return null;
  const report = (e: unknown) => console.error(`tauri-plugin-superb: ${String(e)}`);
  return {
    snapshot: () => invoke("plugin:superb|snapshot") as Promise<Snapshot>,
    send: (command) => void invoke("plugin:superb|command", { command }).catch(report),
    pull: async () => {
      // The frame comes as the bridge's binary high-rate frame, as numbers.
      const out = (await invoke("plugin:superb|pull")) as { events: Event[]; frame: number[] };
      return { events: out.events, frame: decodeFrame(Uint8Array.from(out.frame)) };
    },
  };
}
