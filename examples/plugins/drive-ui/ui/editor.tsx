// Drive UI's editor: React, styled with Tailwind classes, drawn natively in
// the DAW's window. `cargo superb dev examples/plugins/drive-ui` opens it
// in a window and reloads it on every save.
import "@fantasycorp/superb/install";
import { createRoot, Knob, Meter, PluginError, Presets, Text, ThemeProvider, themes, usePlugin, View } from "@fantasycorp/superb";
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
