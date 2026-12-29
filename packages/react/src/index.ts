// @fantasycorp/superb: React components drawn by Superb's native renderer: a
// DAW's screens over the session state superb::bridge sends, and a
// plugin's editor over the plugin it is the editor of.

export { createRoot } from "./root";
export { tauriLink, type Link, type RootOptions } from "./link";
export {
  dispatch,
  flatten,
  sync,
  type Box,
  type Dim,
  type EventProps,
  type NativeEvent,
  type Op,
  type Root,
  type Style,
  type StyleProp,
  type UiEvent,
  type Shadow,
  type Gradient,
  type Transform,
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
  Path,
  type ImageProps,
  type PathProps,
  Pan,
  Param,
  Pressable,
  ScrollView,
  Text,
  TextInput,
  View,
  Volume,
  sendCommand,
  type FaderProps,
  type PressState,
  type PressableProps,
  type ScrollViewProps,
  type TextInputProps,
  type ViewProps,
} from "./components";
export {
  applyChange,
  applyEvent,
  connect,
  getSnapshot,
  select,
  setSnapshot,
  useDevices,
  useSelection,
  useSnapshot,
  useTrack,
  useTracks,
  useTransport,
  type Track,
  type Transport as TransportControls,
} from "./session";
export * as geometry from "./geometry";
export { LANES, ClipDrag, hit, type Lanes, type Hit, type Rect, type Point } from "./geometry";
export {
  Arm,
  Arrangement,
  Button,
  Clip,
  Clock,
  Loop,
  Meter,
  type MeterProps,
  Mixer,
  MixerStrip,
  Mute,
  PALETTE,
  Play,
  Playhead,
  Record,
  Ruler,
  Solo,
  Stop,
  Tempo,
  Toggle,
  TrackHeader,
  TrackList,
  Transport,
  colourOf,
  useClipDrag,
  useDrag,
  useTempoDrag,
  type ButtonVariant,
} from "./daw";
export { Control, DeviceChain, DevicePanel, fromKnob, toKnob } from "./plugin";
export {
  Knob,
  ParamControl,
  ParamControls,
  Presets,
  PluginError,
  sendPluginCommand,
  setPlugin,
  useParam,
  usePlugin,
  usePresets,
  type BoundParam,
  type KnobProps,
  type ParamKnobProps,
  type ParamRef,
} from "./editor";
export { decodeFrame, type Frame } from "./frame";
export { installTimers } from "./timers";
export { mountBrowser, type BrowserHandle, type BrowserHighRate, type MountBrowserOptions, type WasmScreen } from "./browser";
export type { Snapshot } from "../generated/Snapshot";
export type { Event } from "../generated/Event";
export type { Command } from "../generated/Command";
export type { Change } from "../generated/Change";
export type { TrackState } from "../generated/TrackState";
export type { ClipState } from "../generated/ClipState";
export type { TransportState } from "../generated/TransportState";
export type { ControlState } from "../generated/ControlState";
export type { DeviceState } from "../generated/DeviceState";
export type { PluginSnapshot } from "../generated/PluginSnapshot";
export type { PluginParamState } from "../generated/PluginParamState";
export type { PluginCommand } from "../generated/PluginCommand";
