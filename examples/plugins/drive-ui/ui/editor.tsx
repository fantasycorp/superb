// Drive UI's editor: React, styled with Tailwind classes, drawn natively in
// the DAW's window. `superb dev examples/plugins/drive-ui` opens it
// in a window and reloads it on every save.
import { Meter, Text, ThemeProvider, themes, View } from "@fantasycorp/superb";
import { createRoot, Knob, PluginError, Presets, usePlugin } from "@fantasycorp/superb/plugin";
import { params } from "./params.gen";

function DriveEditor() {
  const plugin = usePlugin();
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 bg-background p-3 gap-3">
        <View className="flex-row items-center justify-between pb-2 border-b border-border">
          <Text className="text-sm font-semibold text-foreground">{plugin.name}</Text>
          <Presets />
        </View>
        <View className="flex-1 flex-row items-center justify-between gap-4 px-2">
          <View className="flex-row items-center gap-5">
            <Knob param={params.drive} />
            <Knob param={params.tone} />
            <Knob param={params.output} />
          </View>
          <Meter className="h-28" />
        </View>
        <PluginError />
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<DriveEditor />);
