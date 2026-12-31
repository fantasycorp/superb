// The bus compressor's editor. The gain-reduction meter hangs from the top
// and is drawn natively from what the compressor publishes in METERS.
import { Meter, Text, ThemeProvider, themes, View } from "@fantasycorp/superb";
import { createRoot, Knob, ParamControl, PluginError, Presets, usePlugin } from "@fantasycorp/superb/plugin";
import type { ReactNode } from "react";
import { meters, params } from "./params.gen";

function Labelled({ label, children }: { label: string; children: ReactNode }) {
  return (
    <View className="items-center gap-1">
      {children}
      <Text className="text-xs text-muted-foreground">{label}</Text>
    </View>
  );
}

function CompressorEditor() {
  const plugin = usePlugin();
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 bg-background p-3 gap-3">
        <View className="flex-row items-center justify-between pb-2 border-b border-border">
          <Text className="text-sm font-semibold text-foreground">{plugin.name}</Text>
          <Presets />
        </View>
        <View className="flex-1 flex-row items-center justify-between px-2">
          <View className="gap-4">
            <View className="flex-row gap-4">
              <Knob param={params.threshold} />
              <Knob param={params.ratio} />
              <Knob param={params.attack} />
              <Knob param={params.release} />
              <Knob param={params.knee} />
            </View>
            <View className="flex-row items-center gap-4">
              <Knob param={params.makeup} />
              <Knob param={params.mix} />
              <Knob param={params.filter} />
              <ParamControl param={params.detector} />
              <ParamControl param={params.key} />
            </View>
          </View>
          <View className="flex-row gap-4">
            <Labelled label="GR">
              <Meter meter={meters.reduction} max={20} from="top" className="w-3 h-36" />
            </Labelled>
            <Labelled label="Out">
              <Meter className="w-3 h-36" />
            </Labelled>
          </View>
        </View>
        <PluginError />
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<CompressorEditor />);
