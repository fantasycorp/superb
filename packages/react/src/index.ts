// @superb/react: React components drawn by Superb's native renderer, over
// the session state superb::bridge sends.

import { createElement, type ReactNode } from "react";
import type { Style } from "./host";

export { createRoot, press, sync, type Op, type Root, type Style } from "./host";
export { decodeFrame, type Frame } from "./frame";
export { installTimers } from "./timers";
export type { Snapshot } from "../generated/Snapshot";
export type { Event } from "../generated/Event";
export type { Command } from "../generated/Command";
export type { Change } from "../generated/Change";
export type { TrackState } from "../generated/TrackState";
export type { ClipState } from "../generated/ClipState";
export type { TransportState } from "../generated/TransportState";

type BoxProps = { style?: Style; onPress?: () => void; children?: ReactNode };

/** A box: flexbox layout, background, corners. */
export const View = (p: BoxProps) => createElement("view", p);

/** Text. */
export const Text = (p: { style?: Style; children?: string | number }) => createElement("text", p);
