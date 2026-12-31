#!/bin/sh
# Makes an app with `superb daw new`, packs it with `superb bundle`, opens
# it, quits it as the Dock does, and checks that it saved its session; then
# opens it once more on what it saved. Needs macOS, Bun, `superb setup` and
# `superb` on the PATH (or in $SUPERB).
#
#   scripts/pack_app_check.sh
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SUPERB=${SUPERB:-superb}
DIR=$(mktemp -d)
trap 'rm -rf "$DIR"' EXIT
cd "$DIR"

"$SUPERB" daw new "Pack Check" --superb-path "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target/pack-check}"
"$SUPERB" bundle pack-check --debug --out "$DIR/out"
# A debug build would run ui/dist/app.js from disk: only the copy inside is left.
rm -rf pack-check/ui

app="$DIR/out/Pack Check.app"
memory="$DIR/superb/Pack Check/memory.json"

# Opens the app with a home folder of its own, so its session is made here.
run_and_quit() {
  open --env HOME="$DIR" "$app"
  sleep 5
  pgrep -f "$app/Contents/MacOS/pack-check" > /dev/null || { echo "the app did not stay open" >&2; exit 1; }
  osascript -l JavaScript -e '
ObjC.import("AppKit");
$.NSRunningApplication.runningApplicationsWithBundleIdentifier("com.example.pack-check").firstObject.terminate' > /dev/null
  i=0
  while pgrep -f "$app/Contents/MacOS/pack-check" > /dev/null; do
    i=$((i + 1))
    [ $i -lt 20 ] || { echo "the app did not quit" >&2; exit 1; }
    sleep 0.5
  done
}

run_and_quit
# `session::create` writes an empty session: the track is there once saved.
tracks=$(grep -c '"Bass"' "$memory") || { echo "quitting did not save the session" >&2; exit 1; }
run_and_quit
[ "$(grep -c '"Bass"' "$memory")" = "$tracks" ] || { echo "opening again changed the session" >&2; exit 1; }
echo "made, packed, opened, saved on quitting, opened again"
