// Embedded @superb/react VST3 plugin editor for Drive UI (~20 lines).
import "../../../../packages/react/src/install";
import { connect, Control, createRoot, Meter, Text, ThemeProvider, themes, usePlugin, View } from "../../../../packages/react/src";

connect();

function DriveEditor() {
  const plugin = usePlugin();
  if (!plugin) return null;
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 bg-background p-3 gap-3">
        <View className="flex-row items-center justify-between pb-2 border-b border-border">
          <Text className="text-[14px] font-semibold text-foreground">{plugin.name}</Text>
          <Text className="font-mono text-[10px] text-muted-foreground">{plugin.detail ?? "VST3"}</Text>
        </View>
        <View className="flex-1 flex-row items-center justify-between gap-4 px-2">
          <View className="flex-row items-center gap-4">
            {plugin.controls.map((c, i) => (
              <Control key={i} control={c} size={46} />
            ))}
          </View>
          <Meter track={0} className="h-[112px]" />
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<DriveEditor />);
