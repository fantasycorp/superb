// @fantasycorp/superb: what a plugin's editor and a DAW's screen share, on
// the native renderer: components styled with Tailwind classes, buttons,
// meters, themes. What is one or the other has its own entry:
//
//   @fantasycorp/superb/plugin   a plugin's editor: its parameters, presets
//   @fantasycorp/superb/daw      a DAW's screen: tracks, transport, mixer
//
// Each has the createRoot for its kind of screen.

export {
  dispatch,
  flatten,
  sync,
  type Box,
  type Dim,
  type EventProps,
  type Gradient,
  type NativeEvent,
  type Op,
  type Root,
  type Shadow,
  type Style,
  type StyleProp,
  type Transform,
  type UiEvent,
} from "./host";
export { ThemeProvider, themeVars, themes, useTheme, type Theme } from "./theme";
export {
  cn,
  cva,
  setViewport,
  tw,
  useTailwindTheme,
  useTw,
  viewportSize,
  withAlpha,
  type ClassValue,
  type InteractionState,
} from "./tailwind";
export { installSheet, type Sheet } from "./sheet";
export {
  Fader,
  Image,
  Knob,
  Path,
  Pressable,
  ScrollView,
  Text,
  TextInput,
  View,
  type FaderProps,
  type ImageProps,
  type KnobProps,
  type PathProps,
  type PressState,
  type PressableProps,
  type ScrollViewProps,
  type TextInputProps,
  type ViewProps,
} from "./components";
export { Button, Meter, Toggle, useDrag, type ButtonVariant, type MeterProps } from "./controls";
export { installTimers } from "./timers";
