// The browser demo: @fantasycorp/superb's DAW components on a <canvas>,
// drawn by Superb's renderer compiled to WebAssembly, over a session made up
// in the page. `bun run build:wasm && bun run build:browser`, then serve
// /tmp/superb-browser.

import { useState } from "react";
import {
  Arrangement,
  Button,
  createRoot,
  DeviceChain,
  Mixer,
  Text,
  ThemeProvider,
  themes,
  Transport,
  useSelection,
  useSnapshot,
  useTrack,
  View,
  type Command,
  type Event,
  type Link,
  type Snapshot,
} from "../src/index.browser";

const initialSnapshot: Snapshot = {
  revision: 1,
  transport: { playing: true, recording: false, looping: true, click: false, tempo: 124, meter: [4, 4], beats: 3.5, position: "1.4.2" },
  tracks: [
    { id: 1, name: "Drums", kind: "audio", index: 0, colour: null, mute: false, solo: false, arm: false, volumeDb: -1.5, pan: 0 },
    { id: 2, name: "Bass", kind: "midi", index: 1, colour: null, mute: false, solo: false, arm: false, volumeDb: -3.0, pan: -0.15 },
    { id: 3, name: "Keys", kind: "midi", index: 2, colour: null, mute: false, solo: false, arm: true, volumeDb: -4.5, pan: 0.25 },
    { id: 4, name: "Lead", kind: "midi", index: 3, colour: null, mute: false, solo: false, arm: false, volumeDb: -6.0, pan: 0.1 },
  ],
  clips: [
    { id: 10, track: 1, name: "Breakbeat", mute: false, start: 0, end: 4, notes: [] },
    { id: 11, track: 1, name: "Fill", mute: false, start: 4, end: 8, notes: [] },
    { id: 12, track: 2, name: "Sub Line", mute: false, start: 0, end: 8, notes: [{ beat: 0, length: 1, pitch: 36, velocity: 100 }, { beat: 2, length: 1, pitch: 43, velocity: 95 }] },
    { id: 13, track: 3, name: "Rhodes Chords", mute: false, start: 2, end: 10, notes: [{ beat: 0, length: 2, pitch: 60, velocity: 90 }, { beat: 0, length: 2, pitch: 64, velocity: 85 }] },
    { id: 14, track: 4, name: "Synth Arp", mute: false, start: 4, end: 12, notes: [{ beat: 0, length: 0.5, pitch: 72, velocity: 95 }, { beat: 1, length: 0.5, pitch: 76, velocity: 90 }] },
  ],
  devices: [
    {
      track: 1,
      devices: [
        {
          insert: 0,
          plugin: true,
          name: "Drive",
          on: true,
          detail: "Superb Audio",
          controls: [
            { param: { kind: "insert", insert: 0, param: 0 }, label: "Drive", min: 1, max: 12, value: 4.5, unit: "x", log: false, display: "4.5x" },
            { param: { kind: "insert", insert: 0, param: 1 }, label: "Mix", min: 0, max: 1, value: 0.75, unit: "%", log: false, display: "75%" },
            { param: { kind: "insert", insert: 0, param: 2 }, label: "Output", min: -12, max: 12, value: -1.5, unit: "dB", log: false, display: "-1.5 dB" },
          ],
        },
      ],
    },
  ],
};

function Devices() {
  const { track } = useSelection();
  const t = useTrack(track ?? 1);
  return (
    <View className="flex-1 gap-1.5">
      <View className="flex-row items-center gap-2">
        <Text className="font-mono text-[10px] tracking-wider text-muted-foreground">
          {t ? t.name.toUpperCase() + "  /  DEVICES" : "SELECT A TRACK"}
        </Text>
        <View className="flex-1 border-b border-border" />
      </View>
      {t ? <DeviceChain track={t.id} /> : null}
    </View>
  );
}

function App() {
  const [mode, setMode] = useState<"hardware" | "dark">("hardware");
  const rev = useSnapshot()?.revision ?? 0;
  return (
    <ThemeProvider theme={themes[mode]}>
      <View className="flex-1 gap-2.5 p-3 bg-background">
        <Transport>
          <View className="flex-1" />
          <Button
            label={mode === "hardware" ? "Dark" : "Hardware"}
            variant="outline"
            onPress={() => setMode((m) => (m === "hardware" ? "dark" : "hardware"))}
          />
          <Text className="font-mono text-[11px] text-muted-foreground">{"WASM / rev " + rev}</Text>
        </Transport>
        <Arrangement className="flex-1" />
        <View className="flex-row gap-3">
          <Mixer height={120} />
          <Devices />
        </View>
      </View>
    </ThemeProvider>
  );
}

// A session made up in the page, behind the same Link a Tauri app's is.
let state: Snapshot = initialSnapshot;
let beats = state.transport.beats;
let changed = false;
const begun = performance.now();

function handleCommand(cmd: Command) {
  const next = { ...state, revision: state.revision + 1 };
  if (cmd.type === "play") next.transport = { ...state.transport, playing: true };
  else if (cmd.type === "stop") { next.transport = { ...state.transport, playing: false, beats: 0 }; beats = 0; }
  else if (cmd.type === "loop") next.transport = { ...state.transport, looping: cmd.on };
  else if (cmd.type === "mute") next.tracks = state.tracks.map((t) => (t.id === cmd.track ? { ...t, mute: cmd.on } : t));
  else if (cmd.type === "solo") next.tracks = state.tracks.map((t) => (t.id === cmd.track ? { ...t, solo: cmd.on } : t));
  else if (cmd.type === "arm") next.tracks = state.tracks.map((t) => (t.id === cmd.track ? { ...t, arm: cmd.on } : t));
  state = next;
  changed = true;
}

const demo: Link = {
  snapshot: async () => state,
  send: handleCommand,
  pull: async () => {
    const events: Event[] = changed ? [{ type: "snapshot", snapshot: state }] : [];
    changed = false;
    const t = (performance.now() - begun) / 1000;
    if (state.transport.playing) beats = (3.5 + t * (state.transport.tempo / 60)) % 16;
    const p = state.transport.playing ? 1 : 0;
    const meter = (track: number, left: number, right: number) => ({ track, left: p * left, right: p * right });
    return {
      events,
      frame: {
        playing: state.transport.playing,
        recording: false,
        beats,
        meters: [
          meter(1, 0.45 + 0.35 * Math.abs(Math.sin(t * 4.2)), 0.42 + 0.32 * Math.abs(Math.cos(t * 3.8))),
          meter(2, 0.35 + 0.25 * Math.abs(Math.sin(t * 2.1)), 0.33 + 0.24 * Math.abs(Math.sin(t * 2.3))),
          meter(3, 0.28 + 0.22 * Math.abs(Math.cos(t * 1.7)), 0.3 + 0.25 * Math.abs(Math.sin(t * 1.9))),
          meter(4, 0.2 + 0.18 * Math.abs(Math.sin(t * 3.1)), 0.18 + 0.16 * Math.abs(Math.cos(t * 2.9))),
        ],
      },
    };
  },
};

createRoot({ canvas: document.getElementById("superb") as HTMLCanvasElement, link: demo }).render(<App />);
