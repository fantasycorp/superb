// @superb/react: React components drawn by Superb's native renderer, over
// the session state superb::bridge sends.

export {
  createRoot,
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
} from "./host";
export { ThemeProvider, themes, useTheme, type Theme } from "./theme";
export { cn, cva, tw, withAlpha, type ClassValue, type InteractionState } from "./tailwind";
export {
  Fader,
  Image,
  Knob,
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
  type KnobProps,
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
export { Control, DeviceChain, DevicePanel, fromKnob, toKnob, usePlugin, usePluginParam } from "./plugin";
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
