// The spike's React app, bundled for Hermes: a transport and the tracks of
// the Snapshot the Rust host sends (superb::bridge), with mute, solo, a
// volume fader and a pan knob per track. The renderer sends input through
// __superbEvents; buttons and drags send bridge Commands through
// __superbSend (a fader drag is one gesture, so one undo step), and the
// host answers with the session's changes, which __superbTick hands to
// React.

import { installTimers } from "../src/timers";
installTimers();

import { useState } from "react";
import { createRoot, Pan, Pressable, ScrollView, sendCommand, sync, Text, TextInput, View, Volume } from "../src";
import type { Command, Event, Snapshot, TrackState } from "../src";

const g = globalThis as Record<string, any>;

const hex = (c: number | null, i: number) =>
  c === null ? ["#5b8cff", "#c77dff", "#3ddc84", "#ffb347"][i % 4] : "#" + c.toString(16).padStart(6, "0");

let receive: (s: Snapshot) => void = () => {};

function Button({ label, on = false, colour = "#e0e3ea", command, width }: { label: string; on?: boolean; colour?: string; command: Command; width?: number }) {
  return (
    <Pressable
      onPress={() => sendCommand(command)}
      style={({ pressed, hovered }) => ({
        paddingHorizontal: 10,
        paddingVertical: 6,
        borderRadius: 5,
        width,
        alignItems: "center",
        backgroundColor: on ? colour : pressed ? "#4a5163" : hovered ? "#3a4050" : "#2c3140",
      })}
    >
      <Text style={{ color: on ? "#101216" : "#e0e3ea", fontSize: 12, fontWeight: "600" }}>{label}</Text>
    </Pressable>
  );
}

function Track({ t }: { t: TrackState }) {
  const colour = hex(t.colour, t.index);
  return (
    <View style={{ flexDirection: "row", height: 44, gap: 8, borderRadius: 6, backgroundColor: "#1c1f27", alignItems: "center", paddingHorizontal: 8, borderWidth: 1, borderColor: "#262a34" }}>
      <View style={{ width: 4, height: 28, borderRadius: 2, backgroundColor: colour }} />
      <Text style={{ color: "#e0e3ea", fontSize: 14, width: 70 }}>{t.name}</Text>
      <Button label="M" on={t.mute} colour="#ffb347" width={30} command={{ type: "mute", track: t.id, on: !t.mute }} />
      <Button label="S" on={t.solo} colour="#5b8cff" width={30} command={{ type: "solo", track: t.id, on: !t.solo }} />
      <Volume track={t.id} db={t.volumeDb} fillColor={t.mute ? "#4a4f5d" : colour} style={{ width: 200, height: 18 }} />
      <Text style={{ color: "#8a90a0", fontSize: 12, width: 64, textAlign: "right" }}>{`${t.volumeDb.toFixed(1)} dB`}</Text>
      <Pan track={t.id} pan={t.pan} size={28} />
    </View>
  );
}

function App() {
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [note, setNote] = useState("");
  receive = (s) => sync(() => setSnap(s));
  const t = snap?.transport;
  const playing = t?.playing ?? false;
  return (
    <View style={{ flex: 1, gap: 10, padding: 14, backgroundColor: "#14161c" }}>
      <View style={{ flexDirection: "row", gap: 8, padding: 8, borderRadius: 8, backgroundColor: "#232733", alignItems: "center" }}>
        <Button label={playing ? "Pause" : "Play"} on colour={playing ? "#ffb347" : "#3ddc84"} width={64} command={playing ? { type: "pause" } : { type: "play" }} />
        <Button label="Stop" command={{ type: "stop" }} />
        <Button label="Undo" command={{ type: "undo" }} />
        <Button label="Redo" command={{ type: "redo" }} />
        <Text style={{ color: "#e0e3ea", fontSize: 13, marginLeft: 6 }}>
          {t ? `${t.tempo.toFixed(1)} BPM   ${t.meter[0]}/${t.meter[1]}   ${t.position}` : "waiting for a snapshot"}
        </Text>
        <View style={{ flex: 1 }} />
        <Text style={{ color: "#8a90a0", fontSize: 11 }}>{`rev ${snap?.revision ?? 0}`}</Text>
      </View>
      <ScrollView style={{ flex: 1 }} contentContainerStyle={{ gap: 6 }}>
        {snap?.tracks.map((tr) => <Track key={tr.id} t={tr} />)}
      </ScrollView>
      <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
        <TextInput value={note} onChangeText={setNote} placeholder="Tab here and type" style={{ width: 220, fontSize: 12 }} />
        <Text style={{ color: "#6b7280", fontSize: 11 }}>drag a fader · wheel scrolls · Tab moves focus</Text>
      </View>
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
createRoot().render(<App />);
