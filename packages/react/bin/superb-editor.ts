#!/usr/bin/env bun
// superb-editor: builds a plugin editor (or any @fantasycorp/superb screen) into
// the one JavaScript file Superb's native renderer runs.
//
//   superb-editor build editor.tsx [--out dist/editor.js]   minified, for shipping
//   superb-editor dev editor.tsx [--out dist/editor.js]     rebuilt on every save
//
// Options: --css FILE (your Tailwind CSS: @theme, @utility; default
// tailwind.css beside the entry when there is one), --format iife|esm
// (default iife, what Hermes runs), --external NAME (repeatable).
//
// Every import of react and react-reconciler resolves to the copy
// @fantasycorp/superb itself uses, so an editor never ends up with two Reacts
// (which breaks hooks) whether @fantasycorp/superb comes from npm, a workspace or
// a local path. Tailwind then compiles every class the bundle names, and
// the result rides in front of the bundle for the renderer (src/build.ts).

import { existsSync, readFileSync, watch } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { prepend, tailwind } from "../src/build";

const args = Bun.argv.slice(2);
const command = args[0];
const valued = new Set(["--out", "--css", "--format", "--external"]);
const option = (name: string) => {
  const at = args.indexOf(name);
  return at >= 0 ? args[at + 1] : undefined;
};
const entry = resolve(args.find((a, i) => i > 0 && !a.startsWith("--") && !valued.has(args[i - 1] ?? "")) ?? "editor.tsx");
const out = resolve(option("--out") ?? "dist/editor.js");
const format = option("--format") === "esm" ? "esm" : "iife";
const external = args.flatMap((a, i) => (a === "--external" && args[i + 1] ? [args[i + 1]!] : []));
const besideEntry = resolve(dirname(entry), "tailwind.css");
const cssFile = option("--css") ? resolve(option("--css")!) : existsSync(besideEntry) ? besideEntry : undefined;

if (command !== "build" && command !== "dev") {
  console.error("usage: superb-editor build|dev ENTRY [--out FILE] [--css FILE] [--format iife|esm] [--external NAME]");
  process.exit(2);
}

const production = command === "build";
const packageDir = resolve(import.meta.dir, "..");

const oneReact: Bun.BunPlugin = {
  name: "one-react",
  setup(build) {
    build.onResolve({ filter: /^(react|react-reconciler)(\/.*)?$/ }, (args) => {
      try {
        return { path: Bun.resolveSync(args.path, packageDir) };
      } catch {
        return undefined; // not installed beside @fantasycorp/superb: the usual lookup
      }
    });
  },
};

async function build(): Promise<boolean> {
  const started = performance.now();
  const result = await Bun.build({
    entrypoints: [entry],
    target: "browser",
    format,
    external,
    plugins: [oneReact],
    // Names stay readable in Hermes stack traces.
    minify: production ? { whitespace: true, syntax: true, identifiers: false } : false,
    define: { "process.env.NODE_ENV": JSON.stringify(production ? "production" : "development") },
  });
  if (!result.success || !result.outputs[0]) {
    for (const log of result.logs) console.error(log);
    return false;
  }
  const js = await result.outputs[0].text();
  let sheet;
  try {
    const css = cssFile ? readFileSync(cssFile, "utf8") : "";
    sheet = await tailwind({ text: js, css, base: dirname(cssFile ?? entry) });
  } catch (e) {
    console.error(`superb-editor: Tailwind: ${(e as Error).message}`);
    return false;
  }
  await Bun.write(out, prepend(js, sheet));
  const ms = Math.round(performance.now() - started);
  const classes = Object.keys(sheet.classes).length;
  console.log(`superb-editor: ${relative(process.cwd(), out)} (${classes} Tailwind classes, ${ms} ms)`);
  return true;
}

const ok = await build();
if (!production) {
  // Rebuild on every save under the entry's folder (not the output, not
  // node_modules); a burst of saves is one rebuild.
  const root = dirname(entry);
  let timer: ReturnType<typeof setTimeout> | null = null;
  watch(root, { recursive: true }, (_event, file) => {
    if (!file) return;
    const path = resolve(root, file.toString());
    if (path === out || path.includes("node_modules") || path.startsWith(dirname(out))) return;
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => void build(), 40);
  });
  console.log(`superb-editor: watching ${relative(process.cwd(), root) || "."}`);
} else if (!ok) {
  process.exit(1);
}
