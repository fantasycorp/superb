// The reconciler: React's host config for Superb's native renderer. Every
// commit becomes a JSON array of ops (create, text, style, append, insert,
// remove) sent to the renderer through __superbCommit, which
// crates/superb-native-ui applies to its tree.

import Reconciler from "react-reconciler";
import type { ReactNode } from "react";

export type Style = {
  width?: number;
  height?: number;
  direction?: "row" | "column";
  padding?: number;
  gap?: number;
  grow?: number;
  radius?: number;
  background?: string;
  color?: string;
  fontSize?: number;
  align?: "start" | "center" | "end" | "stretch";
  justify?: "start" | "center" | "end" | "spaceBetween";
};

export type Op =
  | { op: "create"; id: number; kind: "view" | "text"; style: Style; text?: string }
  | { op: "text"; id: number; text: string }
  | { op: "style"; id: number; style: Style }
  | { op: "append"; parent: number; child: number }
  | { op: "insert"; parent: number; child: number; before: number }
  | { op: "remove"; parent: number; child: number };

type Props = { style?: Style; children?: unknown; onPress?: () => void };
type Instance = { id: number; kind: "view" | "text"; props: Props };
type Container = { id: 0; send: (ops: Op[]) => void };

let nextId = 1;
let pending: Op[] = [];
const handlers = new Map<number, () => void>();

const textOf = (children: unknown): string | undefined =>
  typeof children === "string" || typeof children === "number" ? String(children) : undefined;

function make(kind: "view" | "text", props: Props, text?: string): Instance {
  const id = nextId++;
  if (props.onPress) handlers.set(id, props.onPress);
  pending.push({ op: "create", id, kind, style: props.style ?? {}, ...(text === undefined ? {} : { text }) });
  return { id, kind, props };
}

let priority = 32; // DefaultEventPriority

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
  shouldSetTextContent: (type: string, props: Props) => type === "text" && textOf(props.children) !== undefined,
  createInstance: (type: string, props: Props) =>
    make(type === "text" ? "text" : "view", props, type === "text" ? (textOf(props.children) ?? "") : undefined),
  createTextInstance: (text: string) => make("text", {}, text),
  appendInitialChild: (p: Instance, c: Instance) => pending.push({ op: "append", parent: p.id, child: c.id }),
  finalizeInitialChildren: () => false,
  appendChild: (p: Instance, c: Instance) => pending.push({ op: "append", parent: p.id, child: c.id }),
  appendChildToContainer: (_: Container, c: Instance) => pending.push({ op: "append", parent: 0, child: c.id }),
  insertBefore: (p: Instance, c: Instance, b: Instance) =>
    pending.push({ op: "insert", parent: p.id, child: c.id, before: b.id }),
  insertInContainerBefore: (_: Container, c: Instance, b: Instance) =>
    pending.push({ op: "insert", parent: 0, child: c.id, before: b.id }),
  removeChild: (p: Instance, c: Instance) => {
    handlers.delete(c.id);
    pending.push({ op: "remove", parent: p.id, child: c.id });
  },
  removeChildFromContainer: (_: Container, c: Instance) => {
    handlers.delete(c.id);
    pending.push({ op: "remove", parent: 0, child: c.id });
  },
  commitTextUpdate: (t: Instance, _old: string, text: string) => pending.push({ op: "text", id: t.id, text }),
  commitUpdate: (i: Instance, _type: string, old: Props, next: Props) => {
    i.props = next;
    if (next.onPress) handlers.set(i.id, next.onPress);
    else handlers.delete(i.id);
    if (JSON.stringify(old.style ?? {}) !== JSON.stringify(next.style ?? {}))
      pending.push({ op: "style", id: i.id, style: next.style ?? {} });
    const text = i.kind === "text" ? textOf(next.children) : undefined;
    if (text !== undefined && text !== textOf(old.children)) pending.push({ op: "text", id: i.id, text });
  },
  resetTextContent: () => {},
  clearContainer: () => {},
  hideInstance: () => {},
  unhideInstance: () => {},
  hideTextInstance: () => {},
  unhideTextInstance: () => {},
  detachDeletedInstance: () => {},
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

export type Root = { render(node: ReactNode): void };

/** A root that sends each commit's ops to `send` (by default the native
 * renderer's __superbCommit). */
export function createRoot(send?: (ops: Op[]) => void): Root {
  const g = globalThis as Record<string, unknown>;
  const commit = g.__superbCommit as ((json: string) => void) | undefined;
  const container: Container = { id: 0, send: send ?? ((ops) => commit?.(JSON.stringify(ops))) };
  const report = (e: unknown) => console.error(String((e as Error)?.stack ?? e));
  const root = reconciler.createContainer(container, 0, null, false, null, "", report, report, report, () => {}, null);
  return {
    render(node) {
      reconciler.updateContainerSync(node, root, null, null);
      reconciler.flushSyncWork();
    },
  };
}

/** Runs fn and flushes the React updates it schedules before returning,
 * so a snapshot or event from the host is committed synchronously. */
export function sync(fn: () => void): void {
  reconciler.flushSyncFromReconciler(fn);
}

/** Runs a node's onPress (the renderer's hit test found `id`). */
export function press(id: number): boolean {
  const fn = handlers.get(id);
  if (!fn) return false;
  reconciler.flushSyncFromReconciler(fn);
  return true;
}
