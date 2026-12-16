// The spike's React app, bundled for Hermes: a transport and the tracks of
// the Snapshot the Rust host sends (superb::bridge). Clicks reach onPress
// through __superbPress; a button sends a bridge Command through
// __superbSend, and the host answers with the session's new state, which
// __superbTick hands to React.

import { installTimers } from "../src/timers";
installTimers();

import { useState } from "react";
import { createRoot, press, sync, Text, View } from "../src";
import type { Command, Event, Snapshot, TrackState } from "../src";

const g = globalThis as Record<string, any>;

const hex = (c: number | null, i: number) =>
  c === null ? ["#5b8cff", "#c77dff", "#3ddc84", "#ffb347"][i % 4] : "#" + c.toString(16).padStart(6, "0");

/** Sends a bridge command to the session. */
const send = (c: Command) => g.__superbSend?.(JSON.stringify(c));

let receive: (s: Snapshot) => void = () => {};

function Toggle({ label, on, colour, onPress }: { label: string; on: boolean; colour: string; onPress: () => void }) {
  return (
    <View style={{ padding: 6, radius: 4, background: on ? colour : "#2c3140" }} onPress={onPress}>
      <Text style={{ color: on ? "#101216" : "#e0e3ea", fontSize: 12 }}>{label}</Text>
    </View>
  );
}

function Track({ t }: { t: TrackState }) {
  return (
    <View style={{ direction: "row", height: 48, gap: 8, radius: 6, background: "#1c1f27", align: "center", padding: 8 }}>
      <Text style={{ color: "#e0e3ea", fontSize: 15, width: 80 }}>{t.name}</Text>
      <Toggle label="M" on={t.mute} colour="#ffb347" onPress={() => send({ type: "mute", track: t.id, on: !t.mute })} />
      <Toggle label="S" on={t.solo} colour="#5b8cff" onPress={() => send({ type: "solo", track: t.id, on: !t.solo })} />
      <View style={{ height: 28, width: 160, radius: 4, background: t.mute ? "#3a3f4d" : hex(t.colour, t.index) }} />
      <Text style={{ color: "#8a90a0", fontSize: 12 }}>{`${t.volumeDb.toFixed(1)} dB`}</Text>
    </View>
  );
}

function App() {
  const [snap, setSnap] = useState<Snapshot | null>(null);
  receive = (s) => sync(() => setSnap(s));
  const t = snap?.transport;
  const playing = t?.playing ?? false;
  return (
    <View style={{ direction: "column", gap: 10, padding: 16, background: "#14161c", grow: 1 }}>
      <View style={{ direction: "row", gap: 8, padding: 8, radius: 8, background: "#232733", align: "center" }}>
        <View
          style={{ padding: 8, radius: 6, background: playing ? "#ffb347" : "#3ddc84" }}
          onPress={() => send(playing ? { type: "pause" } : { type: "play" })}
        >
          <Text style={{ color: "#101216" }}>{playing ? "Pause" : "Play"}</Text>
        </View>
        <View style={{ padding: 8, radius: 6, background: "#e0e3ea" }} onPress={() => send({ type: "stop" })}>
          <Text style={{ color: "#101216" }}>Stop</Text>
        </View>
        <Text style={{ color: "#e0e3ea" }}>
          {t ? `${t.tempo.toFixed(1)} BPM   ${t.meter[0]}/${t.meter[1]}   ${t.position}` : "waiting for a snapshot"}
        </Text>
        <Text style={{ color: "#8a90a0", fontSize: 12 }}>{`${playing ? "playing" : "stopped"} · rev ${snap?.revision ?? 0}`}</Text>
      </View>
      {snap?.tracks.map((tr) => <Track key={tr.id} t={tr} />)}
    </View>
  );
}

/** Applies one bridge event to the snapshot React shows. */
function apply(snap: Snapshot | null, e: Event): Snapshot | null {
  if (e.type === "snapshot") return e.snapshot;
  if (!snap) return snap;
  const next: Snapshot = { ...snap, revision: e.revision };
  for (const c of e.changes) {
    if (c.type === "transport") next.transport = c.transport;
    else if (c.type === "tracks") next.tracks = c.tracks;
    else if (c.type === "clips") next.clips = c.clips;
  }
  return next;
}

let current: Snapshot | null = null;
g.__superbSnapshot = (json: string) => {
  current = JSON.parse(json) as Snapshot;
  receive(current);
};
// The host queued events; take them and re-render.
const tick = g.__superbTick as ((ms?: number) => void) | undefined;
g.__superbTick = (ms = 0) => {
  tick?.(ms);
  const events = JSON.parse(g.__superbTake?.() ?? "[]") as Event[];
  for (const e of events) current = apply(current, e);
  if (events.length) receive(current as Snapshot);
};
// The nodes under the pointer, top-most first: the first with a handler wins.
g.__superbPress = (ids: string) => ids.split(",").some((id) => press(Number(id)));
createRoot().render(<App />);
