// Hermes has no event loop of its own. This gives React's scheduler the
// timers it expects; the host calls __superbTick() to run the due ones.

type Timer = { id: number; at: number; fn: () => void };
const g = globalThis as Record<string, unknown>;
const queue: Timer[] = [];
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
