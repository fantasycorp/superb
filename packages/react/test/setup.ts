// Every test runs with the sheet superb-editor would make: Tailwind over
// the package's own source and the tests (which name the classes they use).

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { tailwind } from "../src/build";
import { installSheet } from "../src/sheet";

const text: string[] = [];
for (const dir of ["src", "test"]) {
  for (const file of readdirSync(join(import.meta.dir, "..", dir), { recursive: true }) as string[]) {
    if (/\.(ts|tsx)$/.test(file)) text.push(readFileSync(join(import.meta.dir, "..", dir, file), "utf8"));
  }
}
installSheet(await tailwind({ text: text.join("\n") }));
