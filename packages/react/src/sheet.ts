// Runtime: Tailwind's CSS, compiled at build time (build.ts) into a table of
// rules, applied to an element's classes. The cascade, custom properties,
// calc(), colours (oklch, color-mix) and the media queries Tailwind's
// variants make are evaluated here; what comes out is a native Style.

import type { Dim, Gradient, Shadow, Style, Transform } from "./host";

/** When a rule applies: interaction states, window width (`min` <= width <
 * `lt`, logical pixels), the theme's scheme, the window's orientation. */
export type Cond = {
  hover?: true;
  focus?: true;
  active?: true;
  disabled?: true;
  min?: number;
  lt?: number;
  dark?: boolean;
  portrait?: boolean;
};

/** One rule of one class: its place in the stylesheet, its condition, its
 * declarations, and why it can never apply here (`n`), if so. */
export type SheetRule = { i: number; c?: Cond; d: [string, string][]; n?: string };

/** The compiled classes of an app: theme variables, the initial values of
 * Tailwind's own variables, and each class's rules. */
export type Sheet = {
  version: 1;
  vars: Record<string, string>;
  initial: Record<string, string>;
  classes: Record<string, SheetRule[]>;
};

/** What an element is in: its interaction state, the theme's variables and
 * scheme, the window size. */
export type Context = {
  hovered?: boolean;
  pressed?: boolean;
  focused?: boolean;
  disabled?: boolean;
  dark: boolean;
  vars: Record<string, string>;
  width: number;
  height: number;
};

let sheet: Sheet | undefined;
let breakpoints: number[] = [];

/** Uses `s` for every className from now on. Bundles from superb-editor
 * carry their sheet; tests and other bundlers call this. */
export function installSheet(s: Sheet): void {
  sheet = s;
  const points = new Set<number>();
  for (const rules of Object.values(s.classes))
    for (const r of rules) {
      if (r.c?.min !== undefined) points.add(r.c.min);
      if (r.c?.lt !== undefined) points.add(r.c.lt);
    }
  breakpoints = [...points].sort((a, b) => a - b);
  generation++;
}

/** Bumped by [installSheet], so caches keyed on the sheet can drop. */
export let generation = 0;

/** The installed sheet, or the one a superb-editor bundle carries. */
export function currentSheet(): Sheet | undefined {
  if (!sheet) {
    const carried = (globalThis as { __superbTailwind?: Sheet }).__superbTailwind;
    if (carried) installSheet(carried);
  }
  return sheet;
}

/** Which breakpoint band `width` falls in: styles only change when it does. */
export function band(width: number): number {
  currentSheet();
  let n = 0;
  for (const p of breakpoints) if (width >= p) n++;
  return n;
}

const FONT_SIZE = 14;

/** Development builds say once what a class can't do here. */
export function development(): boolean {
  try {
    // @ts-ignore: `process` is the bundler's (superb-editor defines it), not typed in an editor's own tsconfig
    return process.env.NODE_ENV !== "production";
  } catch {
    return true;
  }
}
const warned = new Set<string>();
function warn(key: string, message: string) {
  if (!development() || warned.has(key)) return;
  warned.add(key);
  console.warn(`@fantasycorp/superb: ${message}`);
}

/** The style `className` gives an element in `ctx`. */
export function resolveClasses(className: string, ctx: Context): Style {
  const s = currentSheet();
  if (!s) {
    warn("no-sheet", `className "${className}" has no effect: no Tailwind sheet. Build with superb-editor, or call installSheet(await tailwind(...)).`);
    return {};
  }
  const rules: { r: SheetRule; cls: string }[] = [];
  for (const cls of className.split(/\s+/)) {
    if (!cls) continue;
    const found = s.classes[cls];
    if (!found) {
      warn(cls, `className "${cls}": Tailwind made no CSS for it (a typo, or a class put together at runtime, which Tailwind can't see).`);
      continue;
    }
    for (const r of found) {
      if (r.n) warn(cls, `className "${cls}": ${r.n}.`);
      else if (matches(r.c, ctx)) rules.push({ r, cls });
    }
  }
  rules.sort((a, b) => a.r.i - b.r.i);
  const vars: Record<string, string> = Object.assign(Object.create(null), s.initial, s.vars, ctx.vars);
  const props = new Map<string, { value: string; cls: string }>();
  for (const { r, cls } of rules)
    for (const [p, v] of r.d) {
      if (p.startsWith("--")) vars[p] = v;
      else props.set(p, { value: v, cls });
    }
  return toStyle(props, vars, ctx);
}

function matches(c: Cond | undefined, ctx: Context): boolean {
  if (!c) return true;
  if (c.hover && !ctx.hovered) return false;
  if (c.active && !ctx.pressed) return false;
  if (c.focus && !ctx.focused) return false;
  if (c.disabled && !ctx.disabled) return false;
  if (c.min !== undefined && !(ctx.width >= c.min)) return false;
  if (c.lt !== undefined && !(ctx.width < c.lt)) return false;
  if (c.dark !== undefined && c.dark !== ctx.dark) return false;
  if (c.portrait !== undefined && c.portrait !== ctx.height > ctx.width) return false;
  return true;
}

// ---- var() ---------------------------------------------------------------

/** `value` with every var() replaced; undefined when one has no value. */
export function substitute(value: string, vars: Record<string, string>, depth = 0): string | undefined {
  if (depth > 24) return undefined;
  let out = "";
  let i = 0;
  for (;;) {
    const at = value.indexOf("var(", i);
    if (at < 0) return out + value.slice(i);
    out += value.slice(i, at);
    let j = at + 4;
    let level = 1;
    let comma = -1;
    for (; j < value.length && level > 0; j++) {
      const ch = value[j];
      if (ch === "(") level++;
      else if (ch === ")") level--;
      else if (ch === "," && level === 1 && comma < 0) comma = j;
    }
    const inner = value.slice(at + 4, j - 1);
    const name = (comma < 0 ? inner : value.slice(at + 4, comma)).trim();
    const fallback = comma < 0 ? undefined : value.slice(comma + 1, j - 1);
    const own = vars[name];
    let resolved: string | undefined;
    if (own !== undefined && own.trim() !== "initial") resolved = substitute(own, vars, depth + 1);
    if (resolved === undefined && fallback !== undefined) resolved = substitute(fallback, vars, depth + 1);
    if (resolved === undefined) return undefined;
    out += resolved;
    i = j;
  }
}

// ---- values --------------------------------------------------------------

type Tok =
  | { k: "num"; v: number; u: string }
  | { k: "id"; v: string }
  | { k: "hash"; v: string }
  | { k: "fn"; v: string; a: Tok[] }
  | { k: "op"; v: string }
  | { k: "str"; v: string };

class Unsupported extends Error {}

/** Splits a CSS value into tokens; functions hold their arguments. */
export function tokens(src: string): Tok[] {
  let i = 0;
  const list = (close: string | null): Tok[] => {
    const out: Tok[] = [];
    let spaced = true;
    while (i < src.length) {
      const ch = src[i]!;
      if (/\s/.test(ch)) {
        spaced = true;
        i++;
        continue;
      }
      if (close && ch === close) {
        i++;
        return out;
      }
      const next = src[i + 1] ?? "";
      const signed = (ch === "-" || ch === "+") && /[\d.]/.test(next) && (spaced || out.at(-1)?.k === "op");
      if (/[\d.]/.test(ch) || signed) {
        const m = /^[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?/i.exec(src.slice(i))!;
        i += m[0].length;
        const u = /^(%|[a-zA-Z]+)/.exec(src.slice(i))?.[0] ?? "";
        i += u.length;
        out.push({ k: "num", v: Number(m[0]), u: u.toLowerCase() });
      } else if (/[a-zA-Z_]/.test(ch) || (ch === "-" && /[a-zA-Z_-]/.test(next))) {
        const m = /^-*[a-zA-Z_][\w-]*/.exec(src.slice(i))!;
        i += m[0].length;
        if (src[i] === "(") {
          i++;
          out.push({ k: "fn", v: m[0].toLowerCase(), a: list(")") });
        } else out.push({ k: "id", v: m[0].toLowerCase() });
      } else if (ch === "#") {
        const m = /^#[0-9a-fA-F]+/.exec(src.slice(i));
        i += m ? m[0].length : 1;
        if (m) out.push({ k: "hash", v: m[0].slice(1) });
      } else if (ch === '"' || ch === "'") {
        const end = src.indexOf(ch, i + 1);
        out.push({ k: "str", v: src.slice(i + 1, end < 0 ? undefined : end) });
        i = end < 0 ? src.length : end + 1;
      } else if (ch === "(") {
        i++;
        out.push({ k: "fn", v: "", a: list(")") });
      } else {
        out.push({ k: "op", v: ch });
        i++;
      }
      spaced = false;
    }
    return out;
  };
  return list(null);
}

/** Splits tokens at commas. */
function commas(ts: Tok[]): Tok[][] {
  const out: Tok[][] = [[]];
  for (const t of ts) {
    if (t.k === "op" && t.v === ",") out.push([]);
    else out[out.length - 1]!.push(t);
  }
  return out;
}

/** A number with a unit, lengths in px, angles in deg, times in s. */
type Qty = { v: number; u: "" | "px" | "%" | "deg" | "em" | "s" };

function unit(t: Extract<Tok, { k: "num" }>, ctx: Context): Qty {
  const { v, u } = t;
  switch (u) {
    case "":
      return { v, u: "" };
    case "px":
      return { v, u: "px" };
    case "rem":
      return { v: v * 16, u: "px" };
    case "em":
      return { v, u: "em" };
    case "%":
      return { v, u: "%" };
    case "vw":
      return { v: (v * ctx.width) / 100, u: "px" };
    case "vh":
      return { v: (v * ctx.height) / 100, u: "px" };
    case "pt":
      return { v: (v * 4) / 3, u: "px" };
    case "deg":
      return { v, u: "deg" };
    case "turn":
      return { v: v * 360, u: "deg" };
    case "rad":
      return { v: (v * 180) / Math.PI, u: "deg" };
    case "grad":
      return { v: v * 0.9, u: "deg" };
    case "s":
      return { v, u: "s" };
    case "ms":
      return { v: v / 1000, u: "s" };
    default:
      throw new Unsupported(`the unit "${u}"`);
  }
}

/** A quantity, from a number or calc()/min()/max()/clamp(). */
function qty(t: Tok | undefined, ctx: Context): Qty | undefined {
  if (!t) return undefined;
  if (t.k === "num") return unit(t, ctx);
  if (t.k === "id" && t.v === "infinity") return { v: Infinity, u: "" };
  if (t.k === "fn" && (t.v === "calc" || t.v === "")) return calc(t.a, ctx);
  if (t.k === "fn" && (t.v === "min" || t.v === "max")) {
    const parts = commas(t.a).map((p) => calc(p, ctx));
    const u = parts.find((p) => p.v !== 0)?.u ?? parts[0]!.u;
    if (parts.some((p) => p.u !== u && p.v !== 0)) throw new Unsupported(`${t.v}() of mixed units`);
    const vs = parts.map((p) => p.v);
    return { v: t.v === "min" ? Math.min(...vs) : Math.max(...vs), u };
  }
  if (t.k === "fn" && t.v === "clamp") {
    const [lo, mid, hi] = commas(t.a).map((p) => calc(p, ctx));
    if (!lo || !mid || !hi) return undefined;
    return { v: Math.min(Math.max(mid.v, lo.v), hi.v), u: mid.u || lo.u || hi.u };
  }
  return undefined;
}

/** calc(): + - * / with units that agree. */
function calc(ts: Tok[], ctx: Context): Qty {
  let i = 0;
  const atom = (): Qty => {
    const t = ts[i++];
    const q = qty(t, ctx);
    if (!q) throw new Unsupported("a calc() it can't evaluate");
    return q;
  };
  const term = (): Qty => {
    let a = atom();
    while (ts[i]?.k === "op" && (ts[i] as { v: string }).v.match(/[*/]/)) {
      const op = (ts[i++] as { v: string }).v;
      const b = atom();
      if (op === "*") {
        if (a.u && b.u) throw new Unsupported("calc() multiplying two units");
        a = { v: a.v * b.v, u: a.u || b.u };
      } else {
        if (b.u) throw new Unsupported("calc() dividing by a unit");
        a = { v: a.v / b.v, u: a.u };
      }
    }
    return a;
  };
  let a = term();
  while (ts[i]?.k === "op" && (ts[i] as { v: string }).v.match(/[+-]/)) {
    const op = (ts[i++] as { v: string }).v;
    const b = term();
    let u = a.u;
    if (a.u !== b.u) {
      if (a.v === 0) u = b.u;
      else if (b.v !== 0) throw new Unsupported(`calc() adding ${a.u || "a number"} and ${b.u || "a number"}`);
    }
    a = { v: op === "+" ? a.v + b.v : a.v - b.v, u };
  }
  return a;
}

// ---- colours -------------------------------------------------------------

type Rgba = [number, number, number, number];

const NAMED: Record<string, Rgba> = {
  transparent: [0, 0, 0, 0],
  black: [0, 0, 0, 1],
  white: [1, 1, 1, 1],
  red: [1, 0, 0, 1],
  green: [0, 128 / 255, 0, 1],
  blue: [0, 0, 1, 1],
  gray: [128 / 255, 128 / 255, 128 / 255, 1],
  grey: [128 / 255, 128 / 255, 128 / 255, 1],
};

/** Channel values from a function's arguments: commas or spaces, then an
 * optional `/ alpha`. */
function channels(ts: Tok[]): { c: Tok[]; alpha: Tok | undefined } {
  const flat = ts.filter((t) => !(t.k === "op" && t.v === ","));
  const slash = flat.findIndex((t) => t.k === "op" && t.v === "/");
  if (slash >= 0) return { c: flat.slice(0, slash), alpha: flat[slash + 1] };
  return { c: flat.slice(0, 3), alpha: flat[3] };
}

function num(t: Tok | undefined, ctx: Context, percentOf = 1): number {
  if (!t || (t.k === "id" && t.v === "none")) return 0;
  const q = qty(t, ctx);
  if (!q) throw new Unsupported("a colour channel");
  return q.u === "%" ? (q.v / 100) * percentOf : q.v;
}

function alphaOf(t: Tok | undefined, ctx: Context): number {
  return t ? Math.max(0, Math.min(1, num(t, ctx, 1))) : 1;
}

/** sRGB from Oklab (Björn Ottosson's published matrices). */
function fromOklab(L: number, a: number, b: number): [number, number, number] {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const lin = [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
  return lin.map((c) => {
    const v = Math.max(0, Math.min(1, c));
    return v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055;
  }) as [number, number, number];
}

function toOklab([r, g, b]: [number, number, number]): [number, number, number] {
  const [lr, lg, lb] = [r, g, b].map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)) as [number, number, number];
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

function hsl(h: number, s: number, l: number): [number, number, number] {
  const f = (n: number) => {
    const k = (n + h / 30) % 12;
    return l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
  };
  return [f(0), f(8), f(4)];
}

function color(ts: Tok[], ctx: Context, current?: Rgba): Rgba | undefined {
  const t = ts.find((x) => !(x.k === "op"));
  if (!t) return undefined;
  if (t.k === "hash") {
    const h = t.v;
    const hex = (s: string) => parseInt(s.length === 1 ? s + s : s, 16) / 255;
    if (h.length === 3 || h.length === 4) return [hex(h[0]!), hex(h[1]!), hex(h[2]!), h.length === 4 ? hex(h[3]!) : 1];
    if (h.length === 6 || h.length === 8) return [hex(h.slice(0, 2)), hex(h.slice(2, 4)), hex(h.slice(4, 6)), h.length === 8 ? hex(h.slice(6, 8)) : 1];
    return undefined;
  }
  if (t.k === "id") return t.v === "currentcolor" ? current : NAMED[t.v];
  if (t.k !== "fn") return undefined;
  if (t.a[0]?.k === "id" && t.a[0].v === "from") {
    // Relative colour: Tailwind keeps the channels and sets the alpha.
    const base = color([t.a[1]!], ctx, current);
    const slash = t.a.findIndex((x) => x.k === "op" && x.v === "/");
    if (!base) return undefined;
    if (t.a.slice(2, slash < 0 ? undefined : slash).some((x) => x.k !== "id")) throw new Unsupported("a relative colour that changes channels");
    return slash < 0 ? base : [base[0], base[1], base[2], alphaOf(t.a[slash + 1], ctx)];
  }
  const { c, alpha } = channels(t.a);
  switch (t.v) {
    case "rgb":
    case "rgba":
      return [num(c[0], ctx, 255) / 255, num(c[1], ctx, 255) / 255, num(c[2], ctx, 255) / 255, alphaOf(alpha, ctx)];
    case "hsl":
    case "hsla":
      return [...hsl(num(c[0], ctx), num(c[1], ctx, 1) > 1 ? num(c[1], ctx) / 100 : num(c[1], ctx, 1), num(c[2], ctx, 1) > 1 ? num(c[2], ctx) / 100 : num(c[2], ctx, 1)), alphaOf(alpha, ctx)];
    case "oklab":
      return [...fromOklab(num(c[0], ctx, 1), num(c[1], ctx, 0.4), num(c[2], ctx, 0.4)), alphaOf(alpha, ctx)];
    case "oklch": {
      const L = num(c[0], ctx, 1);
      const C = num(c[1], ctx, 0.4);
      const H = (num(c[2], ctx) * Math.PI) / 180;
      return [...fromOklab(L, C * Math.cos(H), C * Math.sin(H)), alphaOf(alpha, ctx)];
    }
    case "color-mix":
      return mix(t.a, ctx, current);
    default:
      throw new Unsupported(`the colour function ${t.v}()`);
  }
}

/** color-mix(in <space>, a p%, b q%), with premultiplied alpha as CSS does. */
function mix(args: Tok[], ctx: Context, current?: Rgba): Rgba | undefined {
  const [space, first, second] = commas(args);
  if (!space || !first || !second) return undefined;
  const name = space.find((t) => t.k === "id" && t.v !== "in") as { v: string } | undefined;
  const part = (ts: Tok[]) => {
    const p = ts.find((t) => t.k === "num" && t.u === "%") as { v: number } | undefined;
    return { c: color(ts.filter((t) => !(t.k === "num" && t.u === "%")), ctx, current), p: p?.v };
  };
  const a = part(first);
  const b = part(second);
  if (!a.c || !b.c) return undefined;
  let pa = a.p ?? (b.p !== undefined ? 100 - b.p : 50);
  let pb = b.p ?? 100 - pa;
  const sum = pa + pb;
  if (sum <= 0) return undefined;
  const scale = Math.min(1, sum / 100);
  pa /= sum;
  pb /= sum;
  const linear = name?.v === "srgb" || name?.v === "srgb-linear";
  const into = (c: Rgba) => (linear ? [c[0], c[1], c[2]] : toOklab([c[0], c[1], c[2]]));
  const ca = into(a.c);
  const cb = into(b.c);
  const alpha = a.c[3] * pa + b.c[3] * pb;
  if (alpha <= 0) return [0, 0, 0, 0];
  const m = [0, 1, 2].map((k) => (ca[k]! * a.c![3] * pa + cb[k]! * b.c![3] * pb) / alpha) as [number, number, number];
  const rgb = linear ? m : fromOklab(m[0], m[1], m[2]);
  return [rgb[0], rgb[1], rgb[2], alpha * scale];
}

/** `#rrggbb` or `#rrggbbaa`, what the renderer reads. */
function hex(c: Rgba): string {
  const b = (v: number) =>
    Math.round(Math.max(0, Math.min(1, v)) * 255)
      .toString(16)
      .padStart(2, "0");
  return "#" + b(c[0]) + b(c[1]) + b(c[2]) + (c[3] >= 1 ? "" : b(c[3]));
}

// ---- properties ----------------------------------------------------------

/** Properties with no meaning for a drawn box; set without a word. */
const QUIET = new Set([
  "transition-property",
  "transition-timing-function",
  "transition-duration",
  "transition-delay",
  "transition",
  "animation",
  "cursor",
  "user-select",
  "-webkit-user-select",
  "outline-style",
  "outline-offset",
  "outline-width",
  "outline-color",
  "outline",
  "will-change",
  "-webkit-font-smoothing",
  "-moz-osx-font-smoothing",
  "text-rendering",
  "border-style",
  "border-top-style",
  "border-right-style",
  "border-bottom-style",
  "border-left-style",
  "border-inline-style",
  "border-block-style",
  "font-variant-numeric",
  "box-sizing",
  "appearance",
  "touch-action",
  "content",
  "--tw-content",
]);

const SIDES = {
  top: ["Top"],
  right: ["Right"],
  bottom: ["Bottom"],
  left: ["Left"],
  inline: ["Left", "Right"],
  block: ["Top", "Bottom"],
  "inline-start": ["Left"],
  "inline-end": ["Right"],
  "block-start": ["Top"],
  "block-end": ["Bottom"],
} as const;

function toStyle(props: Map<string, { value: string; cls: string }>, vars: Record<string, string>, ctx: Context): Style {
  const out: Style = {};
  const o = out as Record<string, unknown>;
  const value = (prop: string): Tok[] | undefined => {
    const p = props.get(prop);
    if (!p) return undefined;
    const v = substitute(p.value, vars);
    return v === undefined ? undefined : tokens(v);
  };
  // Font size first: em and unitless line heights are relative to it.
  let fontSize = FONT_SIZE;
  // currentcolor: the element's own colour, else the theme's text colour.
  const foreground = vars["--foreground"];
  let currentColor: Rgba | undefined = foreground ? color(tokens(foreground), ctx) : undefined;

  const run = (prop: string, cls: string, apply: () => void) => {
    try {
      apply();
    } catch (e) {
      if (!(e instanceof Unsupported)) throw e;
      warn(cls + "|" + prop, `className "${cls}": ${prop} uses ${e.message}, which Superb can't draw yet.`);
    }
  };

  const ordered = [...props.keys()].sort((a, b) => rank(a) - rank(b));
  for (const prop of ordered) {
    const cls = props.get(prop)!.cls;
    const ts = value(prop);
    if (!ts || !ts.length) continue;
    run(prop, cls, () => {
      const len = (t: Tok | undefined): number | undefined => {
        const q = qty(t, ctx);
        if (!q) return t?.k === "num" && t.v === 0 ? 0 : undefined;
        if (q.u === "px" || (q.u === "" && q.v === 0)) return q.v;
        if (q.u === "em") return q.v * fontSize;
        throw new Unsupported(`${q.u ? "the unit " + q.u : "a bare number"} for a length`);
      };
      const dim = (t: Tok | undefined): Dim | undefined => {
        if (t?.k === "id") {
          if (t.v === "auto" || t.v === "fit-content" || t.v === "max-content" || t.v === "min-content") return "auto";
          if (t.v === "none") return undefined;
        }
        const q = qty(t, ctx);
        if (q?.u === "%") return `${q.v}%`;
        return len(t);
      };
      const id = ts[0]!.k === "id" ? (ts[0] as { v: string }).v : "";
      const paint = (): string | undefined => {
        const c = color(ts, ctx, currentColor);
        return c && hex(c);
      };

      const side = /^(margin|padding)(?:-(top|right|bottom|left|inline|block|inline-start|inline-end|block-start|block-end))?$/.exec(prop);
      if (side) {
        const [, box, where] = side;
        if (!where) {
          const parts = ts.filter((t) => t.k !== "op").map(dim);
          const [t, r = t, b = t, l = r] = parts;
          if (t === r && r === b && b === l) o[box] = t;
          else Object.assign(out, { [box + "Top"]: t, [box + "Right"]: r, [box + "Bottom"]: b, [box + "Left"]: l });
        } else if (where === "inline") o[box + "Horizontal"] = dim(ts[0]);
        else if (where === "block") o[box + "Vertical"] = dim(ts[0]);
        else for (const s of SIDES[where as keyof typeof SIDES]) o[box + s] = dim(ts[0]);
        return;
      }
      const edge = /^(?:inset(?:-(inline|block))?|top|right|bottom|left)$/.exec(prop);
      if (edge) {
        const d = dim(ts[0]);
        if (prop === "inset") Object.assign(out, { top: d, right: d, bottom: d, left: d });
        else if (edge[1] === "inline") Object.assign(out, { left: d, right: d });
        else if (edge[1] === "block") Object.assign(out, { top: d, bottom: d });
        else o[prop] = d;
        return;
      }
      const border = /^border(?:-(top|right|bottom|left|inline|block))?-(width|color)$/.exec(prop);
      if (border) {
        const [, where, what] = border;
        const v = what === "width" ? len(ts[0]) : paint();
        const keys = where ? SIDES[where as keyof typeof SIDES].map((s) => `border${s}${what === "width" ? "Width" : "Color"}`) : [what === "width" ? "borderWidth" : "borderColor"];
        for (const k of keys) o[k] = v;
        return;
      }
      if (/^border-(top|bottom)-(left|right)-radius$|^border-(start|end)-(start|end)-radius$/.test(prop)) {
        throw new Unsupported("a radius on single corners");
      }

      switch (prop) {
        case "display":
          if (id === "none") out.display = "none";
          else if (id === "flex" || id === "inline-flex") out.display = "flex";
          else if (id === "block" || id === "inline-block" || id === "inline" || id === "contents") out.display = "flex";
          else throw new Unsupported(`display: ${id}`);
          return;
        case "flex-direction":
          out.flexDirection = id as Style["flexDirection"];
          return;
        case "flex-wrap":
          out.flexWrap = id as Style["flexWrap"];
          return;
        case "flex": {
          if (id === "none") Object.assign(out, { flexGrow: 0, flexShrink: 0, flexBasis: "auto" });
          else if (id === "auto") Object.assign(out, { flexGrow: 1, flexShrink: 1, flexBasis: "auto" });
          else {
            const nums = ts.filter((t) => t.k !== "op");
            const grow = qty(nums[0], ctx)?.v ?? 0;
            if (nums.length === 1) out.flex = grow;
            else Object.assign(out, { flexGrow: grow, flexShrink: qty(nums[1], ctx)?.v ?? 1, flexBasis: dim(nums[2]) ?? 0 });
          }
          return;
        }
        case "flex-grow":
          out.flexGrow = qty(ts[0], ctx)?.v;
          return;
        case "flex-shrink":
          out.flexShrink = qty(ts[0], ctx)?.v;
          return;
        case "flex-basis":
          out.flexBasis = dim(ts[0]);
          return;
        case "align-items":
        case "align-self":
        case "align-content":
        case "justify-content": {
          const map: Record<string, string> = { start: "flex-start", end: "flex-end", "flex-start": "flex-start", "flex-end": "flex-end", center: "center", stretch: "stretch", baseline: "baseline", "space-between": "space-between", "space-around": "space-around", "space-evenly": "space-evenly", auto: "auto", normal: "flex-start" };
          const v = map[ts.at(-1)?.k === "id" ? (ts.at(-1) as { v: string }).v : ""];
          if (!v) throw new Unsupported(`${prop}: ${id}`);
          o[prop.replace(/-(\w)/g, (_, c: string) => c.toUpperCase())] = v;
          return;
        }
        case "width":
        case "height":
        case "min-width":
        case "min-height":
        case "max-width":
        case "max-height":
          o[prop.replace(/-(\w)/g, (_, c: string) => c.toUpperCase())] = dim(ts[0]);
          return;
        case "aspect-ratio": {
          const parts = ts.filter((t) => t.k !== "op");
          const a = qty(parts[0], ctx)?.v;
          const b = parts[1] ? qty(parts[1], ctx)?.v : 1;
          if (a && b) out.aspectRatio = a / b;
          return;
        }
        case "gap": {
          const parts = ts.filter((t) => t.k !== "op");
          const row = len(parts[0]);
          const col = parts[1] ? len(parts[1]) : row;
          if (row === col) out.gap = row;
          else Object.assign(out, { rowGap: row, columnGap: col });
          return;
        }
        case "row-gap":
          out.rowGap = len(ts[0]);
          return;
        case "column-gap":
          out.columnGap = len(ts[0]);
          return;
        case "position":
          if (id === "relative" || id === "absolute") out.position = id;
          else if (id === "static") out.position = "relative";
          else throw new Unsupported(`position: ${id}`);
          return;
        case "overflow":
        case "overflow-x":
        case "overflow-y":
          out.overflow = id === "visible" ? "visible" : id === "scroll" || id === "auto" ? "scroll" : "hidden";
          return;
        case "border-width": {
          const parts = ts.filter((t) => t.k !== "op").map(len);
          const [t, r = t, b = t, l = r] = parts;
          if (t === r && r === b && b === l) out.borderWidth = t;
          else Object.assign(out, { borderTopWidth: t, borderRightWidth: r, borderBottomWidth: b, borderLeftWidth: l });
          return;
        }
        case "border-color":
          out.borderColor = paint();
          return;
        case "border-radius": {
          const r = len(ts[0]);
          out.borderRadius = r === undefined ? undefined : Math.min(r, 9999);
          return;
        }
        case "background-color":
          out.backgroundColor = paint();
          return;
        case "background-image":
          out.backgroundGradient = gradient(ts, ctx, currentColor);
          return;
        case "opacity": {
          const q = qty(ts[0], ctx);
          if (q) out.opacity = q.u === "%" ? q.v / 100 : q.v;
          return;
        }
        case "color": {
          const c = color(ts, ctx, currentColor);
          if (c) {
            currentColor = c;
            out.color = hex(c);
          }
          return;
        }
        case "font-size": {
          const px = len(ts[0]);
          if (px !== undefined) {
            fontSize = px;
            out.fontSize = px;
          }
          return;
        }
        case "font-weight": {
          const q = qty(ts[0], ctx);
          if (q) out.fontWeight = q.v;
          else if (id === "bold") out.fontWeight = "bold";
          else if (id === "normal") out.fontWeight = "normal";
          return;
        }
        case "font-family":
          out.fontFamily = props.get(prop) && substitute(props.get(prop)!.value, vars)?.trim();
          return;
        case "font-style":
          out.fontStyle = id === "italic" ? "italic" : "normal";
          return;
        case "line-height": {
          const q = qty(ts[0], ctx);
          if (!q) return;
          out.lineHeight = q.u === "" ? q.v * fontSize : q.u === "%" ? (q.v / 100) * fontSize : q.u === "em" ? q.v * fontSize : q.v;
          return;
        }
        case "letter-spacing":
          out.letterSpacing = len(ts[0]);
          return;
        case "text-align":
          out.textAlign = id === "start" ? "left" : id === "end" ? "right" : (id as Style["textAlign"]);
          return;
        case "box-shadow":
          out.boxShadow = shadow(ts, ctx, currentColor);
          return;
        case "translate": {
          const parts = ts.filter((t) => t.k !== "op");
          const x = len(parts[0]);
          const y = parts[1] ? len(parts[1]) : 0;
          if (x || y) out.transform = { ...out.transform, translateX: x, translateY: y } as Transform;
          return;
        }
        case "scale": {
          const parts = ts.filter((t) => t.k !== "op").map((t) => {
            const q = qty(t, ctx);
            return q ? (q.u === "%" ? q.v / 100 : q.v) : 1;
          });
          const [x = 1, y = x] = parts;
          if (x !== 1 || y !== 1) out.transform = { ...out.transform, scaleX: x, scaleY: y } as Transform;
          return;
        }
        case "rotate": {
          const q = qty(ts.find((t) => t.k === "num" || t.k === "fn"), ctx);
          if (q && q.v) out.transform = { ...out.transform, rotate: q.v } as Transform;
          return;
        }
        case "transform":
          if (ts.length) throw new Unsupported("transform functions (skew, 3D rotation)");
          return;
        case "text-transform":
          if (id === "uppercase" || id === "lowercase" || id === "capitalize" || id === "none") out.textTransform = id;
          return;
        case "visibility":
          if (id === "hidden") out.opacity = 0;
          return;
        case "pointer-events":
        case "z-index":
        case "white-space":
        case "text-overflow":
        case "text-wrap":
        case "overflow-wrap":
        case "word-break":
          return; // Laid out by the renderer its own way.
        default:
          if (QUIET.has(prop)) return;
          throw new Unsupported(`the property ${prop}`);
      }
    });
  }
  return out;
}

/** Properties others depend on go first. */
function rank(prop: string): number {
  if (prop === "font-size") return 0;
  if (prop === "color") return 1;
  return 2;
}

function shadow(ts: Tok[], ctx: Context, current?: Rgba): Shadow | undefined {
  for (const layer of commas(ts)) {
    if (layer.some((t) => t.k === "id" && t.v === "inset")) continue;
    const lens: number[] = [];
    const rest: Tok[] = [];
    for (const t of layer) {
      const q = t.k === "num" || (t.k === "fn" && (t.v === "calc" || t.v === "min" || t.v === "max")) ? qty(t, ctx) : undefined;
      if (q && (q.u === "px" || q.u === "")) lens.push(q.v);
      else rest.push(t);
    }
    const c = color(rest, ctx, current);
    if (!c || c[3] <= 0 || lens.length < 2) continue;
    const [x = 0, y = 0, blur = 0, spread = 0] = lens;
    if (!x && !y && !blur && !spread) continue;
    return { x, y, blur, spread, color: hex(c) };
  }
  return undefined;
}

const SIDE_ANGLES: Record<string, number> = { top: 0, "top right": 45, right: 90, "bottom right": 135, bottom: 180, "bottom left": 225, left: 270, "top left": 315 };

function gradient(ts: Tok[], ctx: Context, current?: Rgba): Gradient | undefined {
  const fn = ts.find((t) => t.k === "fn") as Extract<Tok, { k: "fn" }> | undefined;
  if (!fn) return undefined;
  if (fn.v !== "linear-gradient") throw new Unsupported(`background-image: ${fn.v}()`);
  let angle = 180;
  const stops: string[] = [];
  for (const part of commas(fn.a)) {
    if (!part.length) continue;
    const first = part[0]!;
    if (first.k === "id" && first.v === "to") {
      const words = part.filter((t) => t.k === "id" && t.v !== "to" && t.v !== "in").map((t) => (t as { v: string }).v).filter((w) => ["top", "right", "bottom", "left"].includes(w));
      const key = words.sort((a, b) => (a === "top" || a === "bottom" ? -1 : 1) - (b === "top" || b === "bottom" ? -1 : 1)).join(" ");
      angle = SIDE_ANGLES[key] ?? 180;
      continue;
    }
    if (first.k === "id" && first.v === "in") continue;
    const q = first.k === "num" ? qty(first, ctx) : undefined;
    if (q?.u === "deg" && part.length <= 3) {
      angle = q.v;
      continue;
    }
    const c = color(part.filter((t) => !(t.k === "num" && t.u === "%")), ctx, current);
    if (c) stops.push(hex(c));
  }
  return stops.length ? { angle, stops } : undefined;
}
