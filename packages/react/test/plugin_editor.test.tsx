import { describe, expect, it } from "bun:test";
import { connect, Control, createRoot, setSnapshot, usePlugin, usePluginParam, View } from "../src";
import type { Snapshot } from "../generated/Snapshot";

const pluginSnapshot: Snapshot = {
  revision: 1,
  transport: { playing: false, recording: false, looping: false, click: false, tempo: 120, meter: [4, 4], beats: 0, position: "1.1.1" },
  tracks: [{ id: 0, name: "Drive UI", kind: "audio", index: 0, colour: null, mute: false, solo: false, arm: false, volumeDb: 0, pan: 0 }],
  clips: [],
  devices: [{
    track: 0,
    devices: [{
      insert: null,
      plugin: true,
      name: "Drive UI",
      on: true,
      detail: "Superb · 0.1.0",
      controls: [
        { param: { kind: "plugin", insert: 0, param: 0 }, label: "Drive", min: 0, max: 36, value: 12, unit: "dB", log: false, display: "12.0 dB" },
        { param: { kind: "plugin", insert: 0, param: 1 }, label: "Tone", min: 400, max: 18000, value: 6000, unit: "Hz", log: true, display: "6000 Hz" },
      ],
    }],
  }],
};

describe("usePlugin and usePluginParam", () => {
  it("reads track 0 plugin state and looks up parameters by name or index", () => {
    connect();
    setSnapshot(pluginSnapshot);
    let seenName = "";
    let seenDrive = "";
    let seenTone = "";
    function Editor() {
      const plugin = usePlugin();
      const drive = usePluginParam("Drive");
      const tone = usePluginParam(1);
      seenName = plugin?.name ?? "";
      seenDrive = drive?.display ?? "";
      seenTone = tone?.label ?? "";
      return <View>{drive ? <Control control={drive} /> : null}</View>;
    }
    const root = createRoot();
    root.render(<Editor />);
    expect(seenName).toBe("Drive UI");
    expect(seenDrive).toBe("12.0 dB");
    expect(seenTone).toBe("Tone");
  });
});
