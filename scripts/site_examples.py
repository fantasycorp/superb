#!/usr/bin/env python3
"""Checks that the programs on the home page (www/components/programs.ts)
are the example files they claim to be, so the site never shows code that
does not build. A program whose file does not exist yet is reported, not
failed: it is a target (docs/design/showcase.md)."""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SITE = ROOT / "www" / "components" / "programs.ts"
FILES = {
    "DAW": ROOT / "examples" / "daw" / "main.rs",
    "PLUGIN": ROOT / "examples" / "plugins" / "subtractive" / "src" / "lib.rs",
    "UI": ROOT / "examples" / "daw" / "ui.tsx",
}


def main() -> int:
    text = SITE.read_text()
    failed = False
    for name, path in FILES.items():
        match = re.search(r"const %s = `(.*?)`;" % name, text, re.S)
        if not match:
            print(f"{name}: not found in {SITE.relative_to(ROOT)}")
            failed = True
            continue
        if not path.exists():
            print(f"{name}: target only ({path.relative_to(ROOT)} does not exist yet)")
            continue
        if match.group(1) != path.read_text():
            print(f"{name}: differs from {path.relative_to(ROOT)}")
            failed = True
        else:
            print(f"{name}: matches {path.relative_to(ROOT)}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
