// Hermes has no event loop of its own. This gives React's scheduler the
// timers it expects and the app requestAnimationFrame: the host calls
// __superbTick(ms) about every 100 ms to run the due timers, and, after JS
// called __superbFrame() to ask for one, __superbAnimationFrame(ms) right
// before drawing a frame.

type Timer = { id: number; at: number; fn: () => void };
const g = globalThis as Record<string, unknown>;
const queue: Timer[] = [];
let frames = new Map<number, (t: number) => void>();
let next = 1;
let now = 0;

export function installTimers(): void {
  if (typeof g.setTimeout === "function") return;
  g.setTimeout = (fn: () => void, ms = 0) => {
    const id = next++;
    queue.push({ id, at: now + ms, fn });
    return id;
  };
  g.clearTimeout = (id: number) => {
    const i = queue.findIndex((t) => t.id === id);
    if (i >= 0) queue.splice(i, 1);
  };
  g.queueMicrotask ??= (fn: () => void) => void Promise.resolve().then(fn);
  g.requestAnimationFrame = (fn: (t: number) => void) => {
    const id = next++;
    frames.set(id, fn);
    (g.__superbFrame as (() => void) | undefined)?.();
    return id;
  };
  g.cancelAnimationFrame = (id: number) => void frames.delete(id);
  g.__superbAnimationFrame = (elapsedMs = 0) => {
    now += Number(elapsedMs) || 0;
    const due = frames;
    frames = new Map();
    for (const fn of due.values()) fn(now);
  };
  g.__superbTick = (elapsedMs = 0) => {
    now += Number(elapsedMs) || 0;
    for (let round = 0; round < 100; round++) {
      const due = queue.filter((t) => t.at <= now);
      if (due.length === 0) return;
      for (const t of due) {
        queue.splice(queue.indexOf(t), 1);
        t.fn();
      }
    }
  };
  const log = g.__superbLog as ((s: string) => void) | undefined;
  if (log && !g.console) {
    const line = (...a: unknown[]) => log(a.map(String).join(" "));
    g.console = { log: line, warn: line, error: line, info: line, debug: line };
  }
}
