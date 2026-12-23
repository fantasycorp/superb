// The reconciler: React's host config for Superb's native renderer. Every
// commit becomes a JSON array of ops (create, text, style, props, append,
// insert, remove) sent to the renderer through __superbCommit, which
// superb::ui applies to its tree. Input comes back as a JSON
// array of events through __superbEvents and is dispatched to the handler
// props of the nodes on each event's path.

import { setViewport } from "./tailwind";
import Reconciler from "react-reconciler";
import type { ReactNode } from "react";

/** A length: points, "N%" of the parent, or "auto". */
export type Dim = number | `${number}%` | "auto";
type Align = "flex-start" | "center" | "flex-end" | "stretch" | "baseline";

/** React Native's style names, laid out by taffy and drawn by vello; text
 * properties are shaped by parley. */
export type Style = {
  display?: "flex" | "none";
  flexDirection?: "row" | "column" | "row-reverse" | "column-reverse";
  flexWrap?: "nowrap" | "wrap" | "wrap-reverse";
  flex?: number;
  flexGrow?: number;
  flexShrink?: number;
  flexBasis?: Dim;
  alignItems?: Align;
  alignSelf?: Align | "auto";
  alignContent?: Align | "space-between" | "space-around";
  justifyContent?: "flex-start" | "center" | "flex-end" | "space-between" | "space-around" | "space-evenly";
  width?: Dim;
  height?: Dim;
  minWidth?: Dim;
  minHeight?: Dim;
  maxWidth?: Dim;
  maxHeight?: Dim;
  aspectRatio?: number;
  margin?: Dim;
  marginHorizontal?: Dim;
  marginVertical?: Dim;
  marginTop?: Dim;
  marginRight?: Dim;
  marginBottom?: Dim;
  marginLeft?: Dim;
  padding?: Dim;
  paddingHorizontal?: Dim;
  paddingVertical?: Dim;
  paddingTop?: Dim;
  paddingRight?: Dim;
  paddingBottom?: Dim;
  paddingLeft?: Dim;
  gap?: number;
  rowGap?: number;
  columnGap?: number;
  position?: "relative" | "absolute";
  top?: Dim;
  right?: Dim;
  bottom?: Dim;
  left?: Dim;
  overflow?: "visible" | "hidden" | "scroll";
  borderWidth?: number;
  borderTopWidth?: number;
  borderRightWidth?: number;
  borderBottomWidth?: number;
  borderLeftWidth?: number;
  borderColor?: string;
  borderTopColor?: string;
  borderRightColor?: string;
  borderBottomColor?: string;
  borderLeftColor?: string;
  borderRadius?: number;
  backgroundColor?: string;
  opacity?: number;
  color?: string;
  fontSize?: number;
  fontWeight?: "normal" | "bold" | "100" | "200" | "300" | "400" | "500" | "600" | "700" | "800" | "900" | number;
  fontFamily?: string;
  fontStyle?: "normal" | "italic";
  lineHeight?: number;
  letterSpacing?: number;
  textAlign?: "auto" | "left" | "right" | "center" | "justify";
  /** Text: drawn in capitals, small letters or capitalised words (applied
   * to the text before it goes to the renderer). */
  textTransform?: "none" | "uppercase" | "lowercase" | "capitalize";
  /** One drop shadow under the box: offset, blur radius, colour. */
  boxShadow?: Shadow;
  /** A linear gradient filling the box, over any backgroundColor. */
  backgroundGradient?: Gradient;
  /** Rotate, scale and move the box and its children about its centre.
   * Drawing only: layout and hit testing use the untransformed box. */
  transform?: Transform;
};

/** A drop shadow; `spread` grows it past the box before the blur (a
 * Tailwind `ring-*` is a spread with no blur). */
export type Shadow = { x: number; y: number; blur: number; spread?: number; color: string };

/** A linear gradient: `angle` in degrees as in CSS (0 runs bottom to top,
 * 90 left to right), colours spread evenly along it. */
export type Gradient = { angle: number; stops: string[] };

/** A 2D transform about the box's centre: scaled, then rotated (degrees,
 * clockwise), then moved (logical pixels). */
export type Transform = { rotate?: number; scaleX?: number; scaleY?: number; translateX?: number; translateY?: number };

/** A style, or a list of them (later entries win; falsy entries skipped). */
export type StyleProp = Style | null | undefined | false | readonly StyleProp[];

/** Flattens a [StyleProp] into one style. */
export function flatten(s: StyleProp): Style {
  if (!s) return {};
  if (Array.isArray(s)) return Object.assign({}, ...s.map(flatten));
  return s as Style;
}

/** A side of a box. */
export type Edge = "top" | "bottom" | "left" | "right";
export type Kind = "view" | "text" | "image" | "scroll" | "meter" | "playhead" | "path";
type NativeProps = {
  focusable?: boolean;
  pointerEventsNone?: boolean;
  source?: string;
  /** Image: a filmstrip of this many equal frames, stacked vertically. */
  frames?: number;
  /** Image: the filmstrip frame shown, from 0. */
  frame?: number;
  /** Path: SVG path data. */
  d?: string;
  /** Path: the coordinate box `d` is drawn in: [x, y, w, h]. */
  viewBox?: [number, number, number, number];
  /** Path: the fill colour. */
  fill?: string;
  /** Path: the outline colour. */
  stroke?: string;
  /** Path: the outline width, in viewBox units. */
  strokeWidth?: number;
  track?: number;
  /** Meter: which of the plugin's own meters it shows. */
  meter?: number;
  /** Meter: the values at its two ends. */
  range?: [number, number];
  /** Meter: the edge it fills from. */
  from?: Edge;
  meterColors?: [string, string, string];
  beat0?: number;
  pxPerBeat?: number;
  caret?: number;
  selection?: [number, number];
  preedit?: string;
  selectionColor?: string;
  caretColor?: string;
  role?: string;
  accessibilityLabel?: string;
  accessibilityValue?: string;
  accessibilityMin?: number;
  accessibilityMax?: number;
  accessibilityNow?: number;
  disabled?: boolean;
};

export type Op =
  | { op: "create"; id: number; kind: Kind; style: Style; text?: string; props?: NativeProps }
  | { op: "text"; id: number; text: string }
  | { op: "style"; id: number; style: Style }
  | { op: "props"; id: number; props: NativeProps }
  | { op: "append"; parent: number; child: number }
  | { op: "insert"; parent: number; child: number; before: number }
  | { op: "remove"; parent: number; child: number };

/** A node's box, logical pixels. */
export type Box = { id: number; x: number; y: number; w: number; h: number };

/** What the renderer sends (superb::ui::UiEvent). */
export type NativeEvent = {
  type:
    | "pointerdown"
    | "pointermove"
    | "pointerup"
    | "pointerenter"
    | "pointerleave"
    | "wheel"
    | "scroll"
    | "keydown"
    | "keyup"
    | "focus"
    | "blur"
    | "resize"
    | "compositionstart"
    | "compositionupdate"
    | "compositionend"
    | "paste"
    | "setvalue"
    | "setselection";
  path: Box[];
  x: number;
  y: number;
  button?: number;
  dx?: number;
  dy?: number;
  key?: string;
  code?: string;
  repeat: boolean;
  mods: { shift: boolean; ctrl: boolean; alt: boolean; meta: boolean };
  hits?: number[];
  text?: string;
  selection?: [number, number];
};

/** What a handler gets: the event, the node handling it and where the
 * pointer is inside that node. */
export type UiEvent = NativeEvent & {
  target: Box;
  locationX: number;
  locationY: number;
  /** On pointerup: whether the release was inside the node. */
  inside: boolean;
};

type Handler = (e: UiEvent) => void;

/** The handler props every host element takes. */
export type EventProps = {
  onPointerDown?: Handler;
  onPointerMove?: Handler;
  onPointerUp?: Handler;
  onPointerEnter?: Handler;
  onPointerLeave?: Handler;
  onWheel?: Handler;
  onScroll?: Handler;
  onKeyDown?: Handler;
  onKeyUp?: Handler;
  onFocus?: Handler;
  onBlur?: Handler;
  onCompositionStart?: Handler;
  onCompositionUpdate?: Handler;
  onCompositionEnd?: Handler;
  onPaste?: Handler;
  onSetValue?: Handler;
  onSetSelection?: Handler;
};

export type HostProps = EventProps & {
  style?: StyleProp;
  children?: unknown;
  focusable?: boolean;
  pointerEvents?: "auto" | "none";
  source?: string | { uri: string };
  /** A meter's track. */
  track?: number;
  /** Which of a plugin's own meters a meter shows. */
  meter?: number;
  /** The values at a plugin meter's two ends. */
  range?: [number, number];
  /** The edge a plugin meter fills from. */
  from?: Edge;
  /** Optional [low, mid, high] CSS colours for a meter's bands. */
  meterColors?: [string, string, string];
  /** A playhead's beat at its left edge. */
  beat0?: number;
  /** A playhead's pixels a beat. */
  pxPerBeat?: number;
  /** An image's filmstrip frame count (frames stacked vertically). */
  frames?: number;
  /** The filmstrip frame an image shows, from 0. */
  frame?: number;
  /** A path's SVG path data. */
  d?: string;
  /** The box a path's coordinates are in: [x, y, w, h]. */
  viewBox?: [number, number, number, number];
  /** A path's fill colour. */
  fill?: string;
  /** A path's outline colour. */
  stroke?: string;
  /** A path's outline width, in viewBox units. */
  strokeWidth?: number;
  caret?: number;
  selection?: [number, number];
  preedit?: string;
  selectionColor?: string;
  caretColor?: string;
  role?: string;
  accessibilityLabel?: string;
  "aria-label"?: string;
  accessibilityValue?: string;
  accessibilityMin?: number;
  accessibilityMax?: number;
  accessibilityNow?: number;
  disabled?: boolean;
};

const names: Record<Exclude<NativeEvent["type"], "resize">, keyof EventProps> = {
  pointerdown: "onPointerDown",
  pointermove: "onPointerMove",
  pointerup: "onPointerUp",
  pointerenter: "onPointerEnter",
  pointerleave: "onPointerLeave",
  wheel: "onWheel",
  scroll: "onScroll",
  keydown: "onKeyDown",
  keyup: "onKeyUp",
  focus: "onFocus",
  blur: "onBlur",
  compositionstart: "onCompositionStart",
  compositionupdate: "onCompositionUpdate",
  compositionend: "onCompositionEnd",
  paste: "onPaste",
  setvalue: "onSetValue",
  setselection: "onSetSelection",
};

/** Events that go to every node they list rather than bubbling to the first
 * handler. */
const direct = new Set(["pointerenter", "pointerleave", "focus", "blur", "scroll"]);

type Instance = { id: number; kind: Kind; props: HostProps };
type Container = { id: 0; send: (ops: Op[]) => void };

let nextId = 1;
let pending: Op[] = [];
const live = new Map<number, Instance>();

const textOf = (children: unknown): string | undefined =>
  typeof children === "string" || typeof children === "number" ? String(children) : undefined;

const native = (p: HostProps): NativeProps => {
  const n: NativeProps = {};
  if (p.focusable) n.focusable = true;
  if (p.pointerEvents === "none") n.pointerEventsNone = true;
  if (p.source) n.source = typeof p.source === "string" ? p.source : p.source.uri;
  if (p.track !== undefined) n.track = p.track;
  if (p.meter !== undefined) n.meter = p.meter;
  if (p.range !== undefined) n.range = p.range;
  if (p.from !== undefined) n.from = p.from;
  if (p.meterColors !== undefined) n.meterColors = p.meterColors;
  if (p.beat0 !== undefined) n.beat0 = p.beat0;
  if (p.pxPerBeat !== undefined) n.pxPerBeat = p.pxPerBeat;
  if (p.frames !== undefined) n.frames = p.frames;
  if (p.frame !== undefined) n.frame = p.frame;
  if (p.d !== undefined) n.d = p.d;
  if (p.viewBox !== undefined) n.viewBox = p.viewBox;
  if (p.fill !== undefined) n.fill = p.fill;
  if (p.stroke !== undefined) n.stroke = p.stroke;
  if (p.strokeWidth !== undefined) n.strokeWidth = p.strokeWidth;
  if (p.caret !== undefined) n.caret = p.caret;
  if (p.selection !== undefined) n.selection = p.selection;
  if (p.preedit !== undefined) n.preedit = p.preedit;
  if (p.selectionColor !== undefined) n.selectionColor = p.selectionColor;
  if (p.caretColor !== undefined) n.caretColor = p.caretColor;
  if (p.role !== undefined) n.role = p.role;
  const lbl = p.accessibilityLabel ?? p["aria-label"];
  if (lbl !== undefined) n.accessibilityLabel = lbl;
  if (p.accessibilityValue !== undefined) n.accessibilityValue = p.accessibilityValue;
  if (p.accessibilityMin !== undefined) n.accessibilityMin = p.accessibilityMin;
  if (p.accessibilityMax !== undefined) n.accessibilityMax = p.accessibilityMax;
  if (p.accessibilityNow !== undefined) n.accessibilityNow = p.accessibilityNow;
  if (p.disabled) n.disabled = true;
  return n;
};

function make(kind: Kind, props: HostProps, text?: string): Instance {
  const id = nextId++;
  const inst = { id, kind, props };
  live.set(id, inst);
  const n = native(props);
  pending.push({
    op: "create",
    id,
    kind,
    style: flatten(props.style),
    ...(text === undefined ? {} : { text }),
    ...(Object.keys(n).length ? { props: n } : {}),
  });
  return inst;
}

const kinds = new Set<string>(["text", "image", "scroll", "meter", "playhead", "path"]);
const kindOf = (type: string): Kind => (kinds.has(type) ? (type as Kind) : "view");

let priority = 32; // DefaultEventPriority
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const config: any = {
  supportsMutation: true,
  supportsPersistence: false,
  supportsHydration: false,
  isPrimaryRenderer: true,
  supportsMicrotasks: true,
  scheduleMicrotask: (fn: () => void) => void Promise.resolve().then(fn),
  scheduleTimeout: (fn: () => void, ms: number) => setTimeout(fn, ms),
  cancelTimeout: (id: number) => clearTimeout(id),
  noTimeout: -1,
  getRootHostContext: () => ({}),
  getChildHostContext: (ctx: object) => ctx,
  getPublicInstance: (i: Instance) => i,
  prepareForCommit: () => null,
  resetAfterCommit: (c: Container) => {
    if (pending.length) c.send(pending);
    pending = [];
  },
  preparePortalMount: () => {},
  shouldSetTextContent: (type: string, props: HostProps) => type === "text" && textOf(props.children) !== undefined,
  createInstance: (type: string, props: HostProps) =>
    make(kindOf(type), props, type === "text" ? (textOf(props.children) ?? "") : undefined),
  createTextInstance: (text: string) => make("text", {}, text),
  appendInitialChild: (p: Instance, c: Instance) => pending.push({ op: "append", parent: p.id, child: c.id }),
  finalizeInitialChildren: () => false,
  appendChild: (p: Instance, c: Instance) => pending.push({ op: "append", parent: p.id, child: c.id }),
  appendChildToContainer: (_: Container, c: Instance) => pending.push({ op: "append", parent: 0, child: c.id }),
  insertBefore: (p: Instance, c: Instance, b: Instance) =>
    pending.push({ op: "insert", parent: p.id, child: c.id, before: b.id }),
  insertInContainerBefore: (_: Container, c: Instance, b: Instance) =>
    pending.push({ op: "insert", parent: 0, child: c.id, before: b.id }),
  removeChild: (p: Instance, c: Instance) => pending.push({ op: "remove", parent: p.id, child: c.id }),
  removeChildFromContainer: (_: Container, c: Instance) => pending.push({ op: "remove", parent: 0, child: c.id }),
  commitTextUpdate: (t: Instance, _old: string, text: string) => pending.push({ op: "text", id: t.id, text }),
  commitUpdate: (i: Instance, _type: string, old: HostProps, next: HostProps) => {
    i.props = next;
    const style = flatten(next.style);
    if (!same(flatten(old.style), style)) pending.push({ op: "style", id: i.id, style });
    const n = native(next);
    if (!same(native(old), n)) pending.push({ op: "props", id: i.id, props: n });
    const text = i.kind === "text" ? textOf(next.children) : undefined;
    if (text !== undefined && text !== textOf(old.children)) pending.push({ op: "text", id: i.id, text });
  },
  resetTextContent: () => {},
  clearContainer: () => {},
  hideInstance: () => {},
  unhideInstance: () => {},
  hideTextInstance: () => {},
  unhideTextInstance: () => {},
  detachDeletedInstance: (i: Instance) => void live.delete(i.id),
  getInstanceFromNode: () => null,
  beforeActiveInstanceBlur: () => {},
  afterActiveInstanceBlur: () => {},
  prepareScopeUpdate: () => {},
  getInstanceFromScope: () => null,
  setCurrentUpdatePriority: (p: number) => void (priority = p),
  getCurrentUpdatePriority: () => priority,
  resolveUpdatePriority: () => priority || 32,
  trackSchedulerEvent: () => {},
  resolveEventType: () => null,
  resolveEventTimeStamp: () => -1.1,
  shouldAttemptEagerTransition: () => false,
  requestPostPaintCallback: () => {},
  maySuspendCommit: () => false,
  maySuspendCommitOnUpdate: () => false,
  maySuspendCommitInSyncRender: () => false,
  preloadInstance: () => true,
  startSuspendingCommit: () => {},
  suspendInstance: () => {},
  waitForCommitToBeReady: () => null,
  NotPendingTransition: null,
  HostTransitionContext: { $$typeof: Symbol.for("react.context"), _currentValue: null, _currentValue2: null },
  resetFormInstance: () => {},
  bindToConsole: (methodName: string, args: unknown[]) =>
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    (console as any)[methodName].bind(console, ...args),
};

const reconciler = Reconciler(config);

/** Runs fn and flushes the React updates it schedules before returning,
 * so a snapshot or event from the host is committed synchronously. */
export function sync(fn: () => void): void {
  reconciler.flushSyncFromReconciler(fn);
}

function call(e: NativeEvent, box: Box): boolean {
  const fn = e.type === "resize" ? undefined : live.get(box.id)?.props[names[e.type]];
  if (!fn) return false;
  fn({ ...e, target: box, locationX: e.x - box.x, locationY: e.y - box.y, inside: e.hits?.includes(box.id) ?? false });
  return true;
}

/** Dispatches the renderer's events: enter, leave, focus, blur and scroll
 * go to each node listed; the others bubble from the innermost node to the
 * first with a handler for them. Each event's updates are committed before
 * the next event. */
export function dispatch(events: NativeEvent[]): void {
  // One flush per event, so the next event's handlers see the props the
  // last one rendered.
  for (const e of events) {
    if (e.type === "resize") {
      // The window's size, for breakpoint classes: no node handles it.
      sync(() => setViewport(e.x, e.y));
      continue;
    }
    sync(() => {
      if (direct.has(e.type)) e.path.forEach((b) => call(e, b));
      else e.path.some((b) => call(e, b));
    });
  }
}

export type Root = { render(node: ReactNode): void; unmount(): void };

/** A root that sends each commit's ops to `send` (by default the native
 * renderer's __superbCommit), and takes the renderer's input through
 * __superbEvents. */
export function createRoot(send?: (ops: Op[]) => void): Root {
  const g = globalThis as Record<string, unknown>;
  const commit = g.__superbCommit as ((json: string) => void) | undefined;
  g.__superbEvents = (json: string) => dispatch(JSON.parse(json) as NativeEvent[]);
  const container: Container = { id: 0, send: send ?? ((ops) => commit?.(JSON.stringify(ops))) };
  const report = (e: unknown) => console.error(String((e as Error)?.stack ?? e));
  const root = reconciler.createContainer(container, 0, null, false, null, "", report, report, report, () => {}, null);
  return {
    render(node) {
      reconciler.updateContainerSync(node, root, null, null);
      reconciler.flushSyncWork();
    },
    unmount() {
      reconciler.updateContainerSync(null, root, null, null);
      reconciler.flushSyncWork();
    },
  };
}
