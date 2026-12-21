#!/bin/sh
# Fetches a pinned facebook/hermes revision and builds (Release) into
# ~/.superb/hermes, where the ui feature of superb looks by default:
# libhermesvm and libjsi, which superb links; hermesc, which compiles a
# plugin editor to bytecode; and libhermes_lean, the runtime-only Hermes
# that runs that bytecode in a shipped plugin. Safe to run again: it does
# nothing when the pinned revision is already built.
#
#   superb setup           fetch and build (runs this script)
#   superb setup --force   rebuild even if already built
#
# SUPERB_HERMES_DIR overrides the location (default ~/.superb/hermes).
# On macOS the build is universal (arm64 and x86_64), so plugins built with
# `superb bundle --universal` link; SUPERB_HERMES_ARCHS overrides the
# architectures (for example "arm64").
# Layout: $DIR/src (checkout), $DIR/build (CMake tree), $DIR/REVISION.
# Needs git, cmake and ninja.
set -eu

REV=a16ff0731543ca9ab4d9b18822d0942a445733c4
DIR=${SUPERB_HERMES_DIR:-$HOME/.superb/hermes}
ARCHS=${SUPERB_HERMES_ARCHS:-arm64;x86_64}
# What REVISION records: the revision, and on macOS the architectures.
STAMP=$REV
if [ "$(uname)" = "Darwin" ]; then STAMP="$REV $ARCHS"; fi
SRC=$DIR/src
BUILD=$DIR/build

for tool in git cmake ninja; do
  command -v "$tool" >/dev/null 2>&1 || { echo "superb setup: $tool is not installed" >&2; exit 1; }
done

if [ "${1:-}" != "--force" ] && [ -f "$DIR/REVISION" ] && [ "$(cat "$DIR/REVISION")" = "$STAMP" ] \
   && [ -f "$BUILD/lib/libhermesvm.dylib" -o -f "$BUILD/lib/libhermesvm.so" ] \
   && [ -f "$BUILD/API/hermes/libhermes_lean.dylib" -o -f "$BUILD/API/hermes/libhermes_lean.so" ] \
   && [ -x "$BUILD/bin/hermesc" ]; then
  echo "Hermes $REV is already built in $DIR"
  exit 0
fi

mkdir -p "$DIR"
if [ ! -d "$SRC/.git" ]; then
  rm -rf "$SRC"
  git init -q "$SRC"
  git -C "$SRC" remote add origin https://github.com/facebook/hermes.git
fi
if [ "$(git -C "$SRC" rev-parse HEAD 2>/dev/null || true)" != "$REV" ]; then
  git -C "$SRC" fetch -q --depth 1 origin "$REV"
  git -C "$SRC" checkout -q --detach FETCH_HEAD
fi

rm -f "$DIR/REVISION"
if [ "$(uname)" = "Darwin" ]; then
  cmake -S "$SRC" -B "$BUILD" -G Ninja -DCMAKE_BUILD_TYPE=Release -DHERMES_BUILD_APPLE_FRAMEWORK=OFF \
    "-DCMAKE_OSX_ARCHITECTURES=$ARCHS"
else
  cmake -S "$SRC" -B "$BUILD" -G Ninja -DCMAKE_BUILD_TYPE=Release -DHERMES_BUILD_APPLE_FRAMEWORK=OFF
fi
ninja -C "$BUILD" hermesvm hermesvmlean jsi hermesc
echo "$STAMP" > "$DIR/REVISION"
echo "Hermes $REV built in $DIR"
echo "HERMES_SRC=$SRC HERMES_BUILD=$BUILD (the defaults; no need to set them)"
