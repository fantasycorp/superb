// Builds Superb's renderer for the browser (the superb crate's `ui-wasm`
// feature, through wasm-bindgen) into pkg/, which ships in the package:
//   pkg/superb.js, pkg/superb.d.ts   the bindings (BrowserScreen)
//   pkg/wasm.js                      the WebAssembly, inlined as base64
// Inlined, the renderer loads the same way under every bundler (Bun, Vite,
// webpack) and every scheme (http, file, tauri), with no asset to copy.
//
// Needs the wasm32-unknown-unknown target and wasm-bindgen-cli at the
// version in the workspace's Cargo.lock.

import { $ } from "bun";
import { readFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";

const here = resolve(import.meta.dir, "..");
const root = resolve(here, "../..");
const pkg = resolve(here, "pkg");

await $`cargo rustc --manifest-path ${root}/Cargo.toml -p superb --lib --crate-type cdylib --target wasm32-unknown-unknown --no-default-features --features ui-wasm --release`;
rmSync(pkg, { recursive: true, force: true });
await $`wasm-bindgen --target web --out-dir ${pkg} ${root}/target/wasm32-unknown-unknown/release/superb.wasm`;

const wasm = readFileSync(resolve(pkg, "superb_bg.wasm"));
await Bun.write(
  resolve(pkg, "wasm.js"),
  `// Superb's renderer as WebAssembly (scripts/build-wasm.ts).\nexport default "${wasm.toString("base64")}";\n`,
);
await Bun.write(resolve(pkg, "wasm.d.ts"), "/** The renderer's WebAssembly, base64. */\ndeclare const wasm: string;\nexport default wasm;\n");

// The bindings' fallback fetches superb_bg.wasm beside them, which is not
// shipped: bundlers would warn about (or fail on) the missing file.
const glue = resolve(pkg, "superb.js");
const fallback = "new URL('superb_bg.wasm', import.meta.url)";
const js = readFileSync(glue, "utf8");
if (!js.includes(fallback)) throw new Error(`wasm-bindgen output changed: no ${fallback} in pkg/superb.js`);
await Bun.write(glue, js.replace(fallback, "undefined"));
for (const f of ["superb_bg.wasm", "superb_bg.wasm.d.ts", "package.json", ".gitignore"]) {
  rmSync(resolve(pkg, f), { force: true });
}
console.log(`pkg/: renderer ${(wasm.length / 1e6).toFixed(1)} MB`);
