// @fantasycorp/superb/plugin: a plugin's editor. The parameters, presets
// and controls bound to them, and the createRoot that draws in the window
// the DAW gives the plugin. Text, View, Meter, themes and the rest are in
// @fantasycorp/superb.

export { createRoot, type Root } from "../host";
export {
  Knob,
  ParamControl,
  ParamControls,
  PluginError,
  Presets,
  sendPluginCommand,
  setPlugin,
  useParam,
  usePlugin,
  usePresets,
  type BoundParam,
  type KnobProps,
  type ParamRef,
} from "./editor";
export type { PluginCommand } from "../../generated/PluginCommand";
export type { PluginParamState } from "../../generated/PluginParamState";
export type { PluginSnapshot } from "../../generated/PluginSnapshot";
