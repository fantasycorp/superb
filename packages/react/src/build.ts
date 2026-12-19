// Build time: Tailwind itself turns the classes an editor uses into CSS, and
// this file turns that CSS into the table the runtime (sheet.ts) reads.
// Runs in Bun or Node, never in the renderer.
//
//   const sheet = await tailwind({ text: bundleSource });   // a Sheet
//   const js = await withTailwind(bundleSource);            // the bundle with its sheet
//
// The candidates are every word in the text, as Tailwind's own scanner
// treats source files: a class has to be written out whole somewhere,
// never put together at runtime ("bg-" + colour).

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { compile } from "tailwindcss";
import type { Cond, Sheet, SheetRule } from "./sheet";

/** What [tailwind] compiles. */
export type TailwindOptions = {
  /** Source text to find classes in (a bundle, or files joined). */
  text?: string;
  /** Classes to compile as well as those in `text`. */
  classes?: readonly string[];
  /** Your own CSS after Superb's: `@theme { ... }`, `@utility`, plain
   * class rules. Tailwind's `@import`s resolve from your project. */
  css?: string;
  /** Where `@import`s in `css` resolve from (default: the working folder). */
  base?: string;
};

const requireHere = createRequire(import.meta.url);
const tailwindDir = dirname(requireHere.resolve("tailwindcss/package.json"));

/** The theme tokens Superb's themes fill in at runtime (theme.ts), named as
 * shadcn/ui names them, so `bg-primary`, `text-muted-foreground`,
 * `border-border/50` and `rounded-md` follow the active theme. */
export const PRESET = `@import "tailwindcss/theme.css" layer(theme);
@import "tailwindcss/utilities.css" layer(utilities);
@theme inline {
  --color-background: var(--background);
  --color-foreground: var(--foreground);
  --color-card: var(--card);
  --color-card-foreground: var(--card-foreground);
  --color-popover: var(--popover);
  --color-popover-foreground: var(--popover-foreground);
  --color-primary: var(--primary);
  --color-primary-foreground: var(--primary-foreground);
  --color-secondary: var(--secondary);
  --color-secondary-foreground: var(--secondary-foreground);
  --color-muted: var(--muted);
  --color-muted-foreground: var(--muted-foreground);
  --color-accent: var(--accent);
  --color-accent-foreground: var(--accent-foreground);
  --color-destructive: var(--destructive);
  --color-destructive-foreground: var(--destructive-foreground);
  --color-border: var(--border);
  --color-input: var(--input);
  --color-ring: var(--ring);
  --color-playhead: var(--playhead);
  --color-meter-low: var(--meter-low);
  --color-meter-mid: var(--meter-mid);
  --color-meter-high: var(--meter-high);
  --color-meter-bg: var(--meter-background);
  --color-track-1: var(--track-1);
  --color-track-2: var(--track-2);
  --color-track-3: var(--track-3);
  --color-track-4: var(--track-4);
  --color-track-5: var(--track-5);
  --color-track-6: var(--track-6);
  --color-track-7: var(--track-7);
  --color-track-8: var(--track-8);
  --radius: var(--theme-radius);
  --radius-xs: max(0px, calc(var(--theme-radius) - 3px));
  --radius-sm: max(0px, calc(var(--theme-radius) - 2px));
  --radius-md: calc(var(--theme-radius) + 2px);
  --radius-lg: calc(var(--theme-radius) + 4px);
  --radius-xl: calc(var(--theme-radius) + 8px);
  --radius-2xl: calc(var(--theme-radius) + 12px);
  --radius-3xl: calc(var(--theme-radius) + 20px);
  --font-sans: var(--theme-font-sans);
  --font-mono: var(--theme-font-mono);
}
`;

/** Compiles the classes in `text` (and `classes`) with Tailwind and returns
 * the table the renderer styles by. */
export async function tailwind(options: TailwindOptions = {}): Promise<Sheet> {
  const compiler = await compiler_(options.css ?? "", options.base ?? process.cwd());
  return parse(compiler.build(candidates(options.text ?? "", options.classes)));
}

/** A compiler kept across rebuilds (superb-editor dev): `build` takes the
 * text of each new bundle. */
export async function tailwindCompiler(css = "", base = process.cwd()): Promise<(text: string) => Sheet> {
  const compiler = await compiler_(css, base);
  return (text) => parse(compiler.build(candidates(text)));
}

/** `js` with its sheet in front, as `globalThis.__superbTailwind`, where
 * the runtime looks for it. */
export async function withTailwind(js: string, options: Omit<TailwindOptions, "text"> = {}): Promise<string> {
  return prepend(js, await tailwind({ ...options, text: js }));
}

/** `js` with `sheet` in front. */
export function prepend(js: string, sheet: Sheet): string {
  return `globalThis.__superbTailwind=${JSON.stringify(sheet)};\n${js}`;
}

async function compiler_(css: string, base: string) {
  return compile(PRESET + css, {
    base,
    async loadStylesheet(id: string, from: string) {
      const path = id.startsWith("tailwindcss/")
        ? join(tailwindDir, id.slice("tailwindcss/".length))
        : id === "tailwindcss"
          ? join(tailwindDir, "index.css")
          : createRequire(join(from, "x.js")).resolve(id);
      return { path, base: dirname(path), content: readFileSync(path, "utf8") };
    },
  });
}

/** Every word in `text` that could be a class. Tailwind drops the rest. */
export function candidates(text: string, extra: readonly string[] = []): string[] {
  const out = new Set<string>(extra);
  for (const raw of text.split(/[\s"'`;{}<>\\]+/)) {
    if (raw.length < 2 || raw.length > 160 || !/[a-z]/.test(raw)) continue;
    out.add(raw);
    // `className:"flex`, `(p-2)`, `x,` and the like: the word inside too.
    const trimmed = raw.replace(/^[(),=:!?]+|[(),=:?]+$/g, "");
    if (trimmed && trimmed !== raw) out.add(trimmed);
    if (raw.includes(",") && !raw.includes("[")) for (const part of raw.split(",")) if (part.length > 1) out.add(part);
  }
  return [...out];
}

// ---- CSS -> Sheet --------------------------------------------------------

type Node =
  | { t: "decl"; prop: string; value: string }
  | { t: "rule"; selector: string; body: Node[] }
  | { t: "at"; name: string; prelude: string; body: Node[] | null };

/** Parses Tailwind's output into a Sheet. */
export function parse(css: string): Sheet {
  const sheet: Sheet = { version: 1, vars: {}, initial: {}, classes: {} };
  let order = 0;
  const add = (cls: string, rule: Omit<SheetRule, "i">) => {
    (sheet.classes[cls] ??= []).push({ i: order++, ...rule });
  };

  const walk = (nodes: Node[], cond: Cond | null, selector: string | null) => {
    const decls: [string, string][] = [];
    const flush = () => {
      if (!decls.length || selector === null) return;
      emit(selector, cond, decls.splice(0));
    };
    for (const n of nodes) {
      if (n.t === "decl") {
        decls.push([n.prop, n.value]);
        continue;
      }
      flush();
      if (n.t === "rule") {
        const sel = selector && n.selector.includes("&") ? n.selector.replace(/&/g, selector) : n.selector;
        walk(n.body, cond, sel);
      } else if (n.body) {
        if (n.name === "property") {
          const initial = n.body.find((d): d is Extract<Node, { t: "decl" }> => d.t === "decl" && d.prop === "initial-value");
          if (initial) sheet.initial[n.prelude.trim()] = initial.value;
        } else if (n.name === "media") {
          const c = media(n.prelude);
          if (c !== false) walk(n.body, merge(cond, c), selector);
        } else if (n.name === "layer" || n.name === "supports") {
          walk(n.body, cond, selector);
        } else if (n.name === "container") {
          walkNote(n.body, "container queries (@sm:, @container) are not supported");
        }
        // @keyframes, @font-face: nothing to draw.
      }
    }
    flush();
  };

  const walkNote = (nodes: Node[], note: string) => {
    for (const n of nodes) {
      if (n.t === "rule") for (const s of splitTop(n.selector, ",")) for (const cls of classesIn(s)) add(cls, { d: [], n: note });
      else if (n.t === "at" && n.body) walkNote(n.body, note);
    }
  };

  const emit = (selector: string, cond: Cond | null, decls: [string, string][]) => {
    for (const sel of splitTop(selector, ",")) {
      const s = sel.trim();
      if (s === ":root" || s === ":host") {
        for (const [p, v] of decls) if (p.startsWith("--")) sheet.vars[p] = v;
        continue;
      }
      if (s.startsWith("*") || s.startsWith("::")) {
        for (const [p, v] of decls) if (p.startsWith("--") && !(p in sheet.initial)) sheet.initial[p] = v;
        continue;
      }
      const parsed = classSelector(s);
      if (!parsed) {
        const named = classesIn(s);
        const variants = named.filter((c) => c.includes(":"));
        for (const cls of variants.length ? variants : named.slice(0, 1)) add(cls, { d: [], n: `its selector (${s}) is not one Superb can match: group-*, peer-*, child and attribute variants are not supported` });
        continue;
      }
      const c = parsed.state ? merge(cond, parsed.state) : cond;
      add(parsed.cls, c ? { c, d: decls } : { d: decls });
    }
  };

  walk(nodes(css), null, null);
  return sheet;
}

/** `.name:hover` -> the class and its state; null for anything else. */
function classSelector(s: string): { cls: string; state: Cond | null } | null {
  if (!s.startsWith(".")) return null;
  let i = 1;
  let cls = "";
  while (i < s.length) {
    const ch = s[i]!;
    if (ch === "\\") {
      const hex = /^[0-9a-fA-F]{1,6} ?/.exec(s.slice(i + 1));
      if (hex) {
        cls += String.fromCodePoint(parseInt(hex[0].trim(), 16));
        i += 1 + hex[0].length;
      } else {
        cls += s[i + 1] ?? "";
        i += 2;
      }
      continue;
    }
    if (/[\s:.[#>+~,(]/.test(ch)) break;
    cls += ch;
    i++;
  }
  const state: Cond = {};
  for (const pseudo of s.slice(i).split(/(?=:)/)) {
    if (!pseudo) continue;
    if (pseudo === ":hover") state.hover = true;
    else if (pseudo === ":focus" || pseudo === ":focus-visible" || pseudo === ":focus-within") state.focus = true;
    else if (pseudo === ":active") state.active = true;
    else if (pseudo === ":disabled") state.disabled = true;
    else return null;
  }
  return { cls, state: Object.keys(state).length ? state : null };
}

/** The classes a selector names, unescaped. */
function classesIn(s: string): string[] {
  const out: string[] = [];
  for (const m of s.matchAll(/\.((?:\\.|[^\s:.[#>+~,()\\])+)/g)) out.push(m[1]!.replace(/\\([0-9a-fA-F]{1,6} ?|.)/g, (_, e: string) => (/^[0-9a-fA-F]/.test(e) && e.length > 1 ? String.fromCodePoint(parseInt(e, 16)) : e)));
  return out;
}

/** A media query as a condition; false when it never holds here. */
function media(prelude: string): Cond | false {
  const c: Cond = {};
  for (const part of prelude.split(/\s+and\s+/)) {
    const p = part.trim().replace(/^\(|\)$/g, "").trim();
    let m: RegExpExecArray | null;
    if (p === "hover: hover" || p === "prefers-reduced-motion: no-preference" || p === "screen" || p === "all") continue;
    if (p === "print" || p === "prefers-reduced-motion: reduce" || p === "hover: none" || p === "pointer: coarse") return false;
    if (p === "prefers-color-scheme: dark") c.dark = true;
    else if (p === "prefers-color-scheme: light") c.dark = false;
    else if (p === "orientation: portrait") c.portrait = true;
    else if (p === "orientation: landscape") c.portrait = false;
    else if ((m = /^width\s*(>=|>|<=|<)\s*([\d.]+)(rem|px|em)$/.exec(p))) {
      const px = Number(m[2]) * (m[3] === "px" ? 1 : 16);
      if (m[1] === ">=" || m[1] === ">") c.min = Math.max(c.min ?? 0, m[1] === ">" ? px + 0.01 : px);
      else c.lt = Math.min(c.lt ?? Infinity, m[1] === "<=" ? px + 0.01 : px);
    } else if ((m = /^(min|max)-width:\s*([\d.]+)(rem|px|em)$/.exec(p))) {
      const px = Number(m[2]) * (m[3] === "px" ? 1 : 16);
      if (m[1] === "min") c.min = Math.max(c.min ?? 0, px);
      else c.lt = Math.min(c.lt ?? Infinity, px + 0.01);
    } else return false;
  }
  return c;
}

function merge(a: Cond | null, b: Cond): Cond {
  const c: Cond = { ...(a ?? {}), ...b };
  if (a?.min !== undefined && b.min !== undefined) c.min = Math.max(a.min, b.min);
  if (a?.lt !== undefined && b.lt !== undefined) c.lt = Math.min(a.lt, b.lt);
  return c;
}

/** Splits at `sep` outside brackets, parentheses and quotes. */
function splitTop(s: string, sep: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let quote = "";
  let start = 0;
  for (let i = 0; i < s.length; i++) {
    const ch = s[i]!;
    if (quote) {
      if (ch === "\\") i++;
      else if (ch === quote) quote = "";
    } else if (ch === '"' || ch === "'") quote = ch;
    else if (ch === "(" || ch === "[") depth++;
    else if (ch === ")" || ch === "]") depth--;
    else if (ch === "\\") i++;
    else if (ch === sep && depth === 0) {
      out.push(s.slice(start, i));
      start = i + 1;
    }
  }
  out.push(s.slice(start));
  return out;
}

/** A CSS stylesheet as nested nodes. */
function nodes(css: string): Node[] {
  const src = css.replace(/\/\*[\s\S]*?\*\//g, "");
  let i = 0;
  const block = (): Node[] => {
    const out: Node[] = [];
    for (;;) {
      while (i < src.length && /\s/.test(src[i]!)) i++;
      if (i >= src.length) return out;
      if (src[i] === "}") {
        i++;
        return out;
      }
      const start = i;
      let depth = 0;
      let quote = "";
      while (i < src.length) {
        const ch = src[i]!;
        if (quote) {
          if (ch === "\\") i++;
          else if (ch === quote) quote = "";
        } else if (ch === '"' || ch === "'") quote = ch;
        else if (ch === "\\") i++;
        else if (ch === "(" || ch === "[") depth++;
        else if (ch === ")" || ch === "]") depth--;
        else if (depth === 0 && (ch === ";" || ch === "{" || ch === "}")) break;
        i++;
      }
      const chunk = src.slice(start, i).trim();
      const end = src[i];
      if (end === "{") {
        i++;
        const body = block();
        if (chunk.startsWith("@")) {
          const m = /^@([\w-]+)\s*([\s\S]*)$/.exec(chunk)!;
          out.push({ t: "at", name: m[1]!, prelude: m[2]!.trim(), body });
        } else out.push({ t: "rule", selector: chunk, body });
        continue;
      }
      if (end === ";") i++;
      if (!chunk) continue;
      if (chunk.startsWith("@")) {
        const m = /^@([\w-]+)\s*([\s\S]*)$/.exec(chunk)!;
        out.push({ t: "at", name: m[1]!, prelude: m[2]!.trim(), body: null });
      } else {
        const colon = chunk.indexOf(":");
        if (colon > 0) out.push({ t: "decl", prop: chunk.slice(0, colon).trim(), value: chunk.slice(colon + 1).replace(/\s*!important\s*$/, "").trim() });
      }
    }
  };
  return block();
}
