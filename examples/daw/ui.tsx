// A native or browser DAW screen in @fantasycorp/superb: transport, arrangement,
// mixer with 60 fps meters, and the selected track's devices.

import { Button, ThemeProvider, themes, View } from "@fantasycorp/superb";
import { Arrangement, createRoot, DeviceChain, Mixer, Transport, useSelection } from "@fantasycorp/superb/daw";
import { useState } from "react";

function Daw() {
  const [mode, setMode] = useState<"hardware" | "dark">("hardware");
  const { track } = useSelection();
  return (
    <ThemeProvider theme={themes[mode]}>
      <View className="flex-1 gap-2.5 p-3 bg-background">
        <Transport>
          <View className="flex-1" />
          <Button label={mode === "hardware" ? "Dark" : "Hardware"} variant="outline"
                  onPress={() => setMode((m) => (m === "hardware" ? "dark" : "hardware"))} />
        </Transport>
        <Arrangement className="flex-1" />
        <View className="flex-row gap-3">
          <Mixer height={110} />
          {track !== null ? <DeviceChain track={track} /> : null}
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<Daw />);
