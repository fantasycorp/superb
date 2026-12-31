// @fantasycorp/superb/daw: a DAW's screen. The session read with hooks, the
// components made of them (transport, arrangement, mixer, devices), and the
// createRoot that connects a screen to a session. Text, View, Button,
// Meter, themes and the rest are in @fantasycorp/superb.

export { createRoot } from "./root";
export { tauriLink, type Link, type RootOptions } from "./link";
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
export { Pan, Param, Volume, sendCommand } from "./params";
export {
  Arm,
  Arrangement,
  Clip,
  Clock,
  Loop,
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
  TrackHeader,
  TrackList,
  Transport,
  colourOf,
  useClipDrag,
  useTempoDrag,
} from "./components";
export { Control, DeviceChain, DevicePanel, fromKnob, toKnob } from "./devices";
export * as geometry from "./geometry";
export { LANES, ClipDrag, hit, type Hit, type Lanes, type Point, type Rect } from "./geometry";
export { decodeFrame, type Frame } from "./frame";
export { mountBrowser, type BrowserHandle, type BrowserHighRate, type MountBrowserOptions, type WasmScreen } from "./browser";
export type { Change } from "../../generated/Change";
export type { ClipState } from "../../generated/ClipState";
export type { Command } from "../../generated/Command";
export type { ControlState } from "../../generated/ControlState";
export type { DeviceState } from "../../generated/DeviceState";
export type { Event } from "../../generated/Event";
export type { Snapshot } from "../../generated/Snapshot";
export type { TrackState } from "../../generated/TrackState";
export type { TransportState } from "../../generated/TransportState";
