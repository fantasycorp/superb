// A small session as the bridge sends it, for the tests.

import type { Snapshot } from "../generated/Snapshot";

export const snapshot = (): Snapshot => ({
  revision: 1,
  transport: { playing: false, recording: false, looping: true, click: false, tempo: 120, meter: [4, 4], beats: 0, position: "1.1.1" },
  tracks: [
    { id: 2, name: "Bass", kind: "midi", index: 0, colour: null, mute: false, solo: false, arm: false, volumeDb: 0, pan: 0 },
    { id: 5, name: "Keys", kind: "midi", index: 1, colour: 0x112233, mute: true, solo: false, arm: false, volumeDb: -6, pan: 0.5 },
  ],
  clips: [
    { id: 10, track: 2, name: "Bass", mute: false, start: 0, end: 4, notes: [{ beat: 0, length: 0.5, pitch: 36, velocity: 100 }, { beat: 1, length: 1, pitch: 48, velocity: 100 }] },
    { id: 11, track: 5, name: "Keys", mute: false, start: 8, end: 16, notes: [] },
  ],
  devices: [
    {
      track: 2,
      devices: [
        {
          insert: null,
          plugin: false,
          name: "Subtractive",
          on: true,
          detail: null,
          controls: [
            { param: { kind: "instrument", track: 2, param: 0 }, label: "Cutoff", min: 20, max: 20000, value: 1200, unit: "Hz", log: true, display: "1.20 kHz" },
            { param: { kind: "instrument", track: 2, param: 1 }, label: "Resonance", min: 0, max: 1, value: 0.3, unit: "", log: false, display: "0.30" },
          ],
        },
        { insert: 4, plugin: false, name: "Compressor", on: true, detail: null, controls: [] },
      ],
    },
    { track: 5, devices: [] },
  ],
});
