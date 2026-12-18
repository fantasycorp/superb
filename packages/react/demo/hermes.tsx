// The step 6 React app, bundled for Hermes: Superb's themed DAW and plugin
// components styled with Tailwind className utilities and shadcn-extended
// semantic tokens. Starts on the light "hardware" preset with a toggle to
// switch live between "hardware" and "dark".

import "../src/install";
import { useState } from "react";
import { Arrangement, Button, connect, createRoot, DeviceChain, Mixer, Text, ThemeProvider, themes, Transport, useSelection, useSnapshot, useTrack, View } from "../src";

connect();

function Devices() {
  const { track } = useSelection();
  const t = useTrack(track ?? -1);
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
          <Button label={mode === "hardware" ? "Dark" : "Hardware"} variant="outline" onPress={() => setMode((m) => (m === "hardware" ? "dark" : "hardware"))} />
          <Text className="font-mono text-[11px] text-muted-foreground">{"rev " + rev}</Text>
        </Transport>
        <Arrangement className="flex-1" />
        <View className="flex-row gap-3">
          <Mixer height={110} />
          <Devices />
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<App />);
