// The session as React sees it: the bridge's Snapshot kept up to date
// from its events, read with hooks. connect() installs the host entry
// points (__superbSnapshot, and the events __superbTick takes); every hook
// re-renders only the components that read the session.

import { useSyncExternalStore } from "react";
import { sync } from "../host";
import { sendCommand } from "./params";
import type { Change } from "../../generated/Change";
import type { DeviceState } from "../../generated/DeviceState";
import type { Event } from "../../generated/Event";
import type { Gesture } from "../../generated/Gesture";
import type { Snapshot } from "../../generated/Snapshot";
import type { TrackState } from "../../generated/TrackState";
import type { TransportState } from "../../generated/TransportState";

/** Applies one change to a snapshot (a new object; the old one is kept). */
export function applyChange(s: Snapshot, c: Change): Snapshot {
  switch (c.type) {
    case "transport":
      return { ...s, transport: c.transport };
    case "tracks":
      return { ...s, tracks: c.tracks };
    case "clips":
      return { ...s, clips: c.clips };
    case "devices": {
      const rest = s.devices.filter((d) => d.track !== c.track);
      return { ...s, devices: [...rest, { track: c.track, devices: c.devices }] };
    }
  }
}

/** Applies one bridge event: a snapshot replaces, changes update. A gap in
 * revisions asks the host for a new snapshot (Resync). */
export function applyEvent(s: Snapshot | null, e: Event): Snapshot | null {
  if (e.type === "snapshot") return e.snapshot;
  if (!s) return s;
  if (e.revision > s.revision + 1) sendCommand({ type: "resync" });
  return e.changes.reduce(applyChange, { ...s, revision: e.revision });
}

let current: Snapshot | null = null;
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => {
  listeners.add(fn);
  return () => void listeners.delete(fn);
};

/** Replaces the session React shows and re-renders what reads it. */
export function setSnapshot(s: Snapshot | null): void {
  current = s;
  sync(() => listeners.forEach((fn) => fn()));
}

/** The session now. */
export const getSnapshot = () => current;

/** Hooks the bundle to the host: the first snapshot through
 * __superbSnapshot, then the events the host queues, taken on each
 * __superbTick. createRoot calls it; calling it again does nothing. */
export function connect(): void {
  const g = globalThis as Record<string, any>;
  if (g.__superbConnected) return;
  g.__superbConnected = true;
  g.__superbSnapshot = (json: string) => setSnapshot(JSON.parse(json) as Snapshot);
  const tick = g.__superbTick as ((ms?: number) => void) | undefined;
  g.__superbTick = (ms = 0) => {
    tick?.(ms);
    const events = JSON.parse(g.__superbTake?.() ?? "[]") as Event[];
    if (events.length) setSnapshot(events.reduce(applyEvent, current));
  };
}

/** The whole snapshot (null until the host sent one). */
export const useSnapshot = () => useSyncExternalStore(subscribe, getSnapshot);

const gesture = (make: (g: Gesture) => Parameters<typeof sendCommand>[0]) => ({
  begin: () => sendCommand(make({ phase: "begin" })),
  set: (value: number) => sendCommand(make({ phase: "perform", value })),
  end: () => sendCommand(make({ phase: "end" })),
});

export type Transport = TransportState & {
  play(): void;
  pause(): void;
  stop(): void;
  record(): void;
  toggle(): void;
  setLoop(on: boolean): void;
  setClick(on: boolean): void;
  seek(beat: number): void;
  undo(): void;
  redo(): void;
  /** The tempo as a gesture: begin, set(bpm)..., end (one undo step). */
  setTempo: { begin(): void; set(bpm: number): void; end(): void };
};

const idle: TransportState = { playing: false, recording: false, looping: false, click: false, tempo: 120, meter: [4, 4], beats: 0, position: "1.1.1" };

/** The transport's state and what it can do. */
export function useTransport(): Transport {
  const t = useSnapshot()?.transport ?? idle;
  return {
    ...t,
    play: () => sendCommand({ type: "play" }),
    pause: () => sendCommand({ type: "pause" }),
    stop: () => sendCommand({ type: "stop" }),
    record: () => sendCommand({ type: "record" }),
    toggle: () => sendCommand({ type: "toggle" }),
    setLoop: (on) => sendCommand({ type: "loop", on }),
    setClick: (on) => sendCommand({ type: "click", on }),
    seek: (beat) => sendCommand({ type: "seek", beat }),
    undo: () => sendCommand({ type: "undo" }),
    redo: () => sendCommand({ type: "redo" }),
    setTempo: gesture((gesture) => ({ type: "tempo", gesture })),
  };
}

export type Track = TrackState & {
  setMute(on: boolean): void;
  setSolo(on: boolean): void;
  setArm(on: boolean): void;
  /** Volume in dB as a gesture. */
  setVolume: { begin(): void; set(db: number): void; end(): void };
  /** Pan (-1 to 1) as a gesture. */
  setPan: { begin(): void; set(pan: number): void; end(): void };
};

const track = (t: TrackState): Track => ({
  ...t,
  setMute: (on) => sendCommand({ type: "mute", track: t.id, on }),
  setSolo: (on) => sendCommand({ type: "solo", track: t.id, on }),
  setArm: (on) => sendCommand({ type: "arm", track: t.id, on }),
  setVolume: gesture((g) => ({ type: "volume", track: t.id, gesture: g })),
  setPan: gesture((g) => ({ type: "pan", track: t.id, gesture: g })),
});

/** Every track, top to bottom. */
export const useTracks = (): Track[] => (useSnapshot()?.tracks ?? []).map(track);

/** One track by id. */
export function useTrack(id: number): Track | undefined {
  const t = useSnapshot()?.tracks.find((t) => t.id === id);
  return t && track(t);
}

/** A track's devices: its instrument, then its inserts. */
export const useDevices = (track: number): DeviceState[] =>
  useSnapshot()?.devices.find((d) => d.track === track)?.devices ?? [];

// Selection is UI state: it lives here, not in the session.
let selection: { track: number | null; clip: number | null } = { track: null, clip: null };
const selectionListeners = new Set<() => void>();

/** Selects a track (and a clip on it, or none). */
export function select(track: number | null, clip: number | null = null): void {
  selection = { track, clip };
  sync(() => selectionListeners.forEach((fn) => fn()));
}

/** The selected track and clip; the first track when none was chosen. */
export function useSelection(): { track: number | null; clip: number | null; select: typeof select } {
  const s = useSyncExternalStore(
    (fn) => {
      selectionListeners.add(fn);
      return () => void selectionListeners.delete(fn);
    },
    () => selection,
  );
  const first = useSnapshot()?.tracks[0]?.id ?? null;
  return { track: s.track ?? first, clip: s.clip, select };
}
