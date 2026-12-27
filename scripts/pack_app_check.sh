#!/bin/sh
# Packs a small app with `superb bundle`, opens it, quits it as the Dock
# does, and checks that the program went on after `App::run`. Needs macOS,
# Bun, `superb setup` and `superb` on the PATH (or in $SUPERB).
#
#   scripts/pack_app_check.sh
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SUPERB=${SUPERB:-superb}
DIR=$(mktemp -d)
trap 'rm -rf "$DIR"' EXIT
mkdir -p "$DIR/pack-check/src" "$DIR/pack-check/ui"
cd "$DIR/pack-check"

cat > Cargo.toml <<TOML
[package]
name = "pack-check"
version = "0.1.0"
edition = "2021"

[dependencies]
superb = { path = "$ROOT", features = ["ui", "bridge"] }

[package.metadata.superb]
name = "Pack Check"
id = "com.example.pack-check"

[workspace]
TOML
cat > src/main.rs <<RUST
use superb::prelude::*;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let session = superb::ui::app(superb::app_js!()).title("Pack Check").run(session::new()?)?;
    std::fs::remove_dir_all(&session.folder)?;
    std::fs::write("$DIR/returned", "yes")?;
    Ok(())
}
RUST
cat > ui/package.json <<JSON
{ "dependencies": { "@fantasycorp/superb": "file:$ROOT/packages/react", "react": "^19.3.0" } }
JSON
cat > ui/app.tsx <<'TSX'
import { createRoot, Text, View } from "@fantasycorp/superb";

createRoot().render(<View className="flex-1 bg-background"><Text>Packed</Text></View>);
TSX

CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$ROOT/target/pack-check} "$SUPERB" bundle --debug --out "$DIR/out"
# A debug build would run ui/dist/app.js from disk: only the copy inside is left.
rm -rf ui

app="$DIR/out/Pack Check.app"
open "$app"
sleep 5
pgrep -f "$app/Contents/MacOS/pack-check" > /dev/null || { echo "the app did not stay open" >&2; exit 1; }
osascript -l JavaScript -e '
ObjC.import("AppKit");
$.NSRunningApplication.runningApplicationsWithBundleIdentifier("com.example.pack-check").firstObject.terminate' > /dev/null
i=0
while [ ! -f "$DIR/returned" ]; do
  i=$((i + 1))
  [ $i -lt 20 ] || { echo "quitting did not return from App::run" >&2; exit 1; }
  sleep 0.5
done
echo "packed, opened, quit: the program went on after App::run"
