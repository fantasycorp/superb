// The same DAW screen as a native app's, in Tauri's webview: createRoot
// finds tauri-plugin-superb, draws on a canvas filling the page, and keeps
// it in step with the session.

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
