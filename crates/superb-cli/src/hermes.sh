#!/bin/sh
# Puts a pinned facebook/hermes revision into ~/.superb/hermes, where the ui
# feature of superb looks by default: libhermesvm and libjsi, which superb
# links; hermesc, which compiles a plugin editor to bytecode; and
# libhermes_lean, the runtime-only Hermes that runs that bytecode in a
# shipped plugin. Safe to run again: it does nothing when the pinned
# revision is already there.
#
#   superb setup                 macOS: download it ready-made; elsewhere, or
#                                when the download is not there, build it
#   superb setup --from-source   build it here
#   superb setup --force         do it again even if it is already there
#
# The download is made by scripts/hermes_package.sh and is used only when
# its SHA-256 is the one below. Building needs git, cmake and ninja.
#
# SUPERB_HERMES_DIR overrides the location (default ~/.superb/hermes), and
# SUPERB_HERMES_URL where the download comes from.
# On macOS Hermes is universal (arm64 and x86_64), so plugins built with
# `superb bundle --universal` link, and runs on macOS 11 and later, as Rust
# code does. SUPERB_HERMES_ARCHS overrides the architectures (for example
# "arm64") and builds it here.
# Layout: $DIR/src (the checkout, or its headers), $DIR/build (the CMake
# tree, or what is used of it), $DIR/REVISION.
set -eu

REV=a16ff0731543ca9ab4d9b18822d0942a445733c4
SHA256=0374a30e1b7d9112d0008e3fac1767eddb9a3c8e26fd8af7372cea411cc10eb7
NAME=hermes-$(echo "$REV" | cut -c1-7)
URL=${SUPERB_HERMES_URL:-https://github.com/fantasycorp/superb/releases/download/$NAME/$NAME-macos-universal.tar.gz}
MACOS=11.0
DIR=${SUPERB_HERMES_DIR:-$HOME/.superb/hermes}
ARCHS=${SUPERB_HERMES_ARCHS:-arm64;x86_64}
SRC=$DIR/src
BUILD=$DIR/build

# What REVISION records: the revision, and on macOS the oldest version it
# runs on and the architectures.
STAMP=$REV
if [ "$(uname)" = "Darwin" ]; then STAMP="$REV macos$MACOS $ARCHS"; fi

FORCE=no
DOWNLOAD=no
if [ "$(uname)" = "Darwin" ] && [ -z "${SUPERB_HERMES_ARCHS:-}" ]; then DOWNLOAD=yes; fi
for arg in "$@"; do
  case $arg in
    --force) FORCE=yes ;;
    --from-source)
      DOWNLOAD=no
      # A download is not a build: replace it.
      if [ ! -d "$SRC/.git" ]; then FORCE=yes; fi ;;
    *) echo "superb setup: no option $arg" >&2; exit 1 ;;
  esac
done

if [ "$FORCE" = no ] && [ -f "$DIR/REVISION" ] && [ "$(cat "$DIR/REVISION")" = "$STAMP" ] \
   && [ -f "$BUILD/lib/libhermesvm.dylib" -o -f "$BUILD/lib/libhermesvm.so" ] \
   && [ -f "$BUILD/API/hermes/libhermes_lean.dylib" -o -f "$BUILD/API/hermes/libhermes_lean.so" ] \
   && [ -x "$BUILD/bin/hermesc" ]; then
  echo "Hermes $REV is already in $DIR"
  exit 0
fi

mkdir -p "$DIR"

if [ "$DOWNLOAD" = yes ]; then
  NEW=$DIR/download
  rm -rf "$NEW"
  mkdir "$NEW"
  trap 'rm -rf "$NEW"' EXIT
  echo "Downloading Hermes from $URL"
  # No --retry: with it, the curl of macOS says a missing file worked.
  if curl -fL --progress-bar -o "$NEW/hermes.tar.gz" "$URL" && [ -f "$NEW/hermes.tar.gz" ]; then
    GOT=$(shasum -a 256 "$NEW/hermes.tar.gz" | cut -d' ' -f1)
    if [ "$GOT" != "$SHA256" ]; then
      echo "superb setup: the download is not the expected file, so it was not used" >&2
      echo "  SHA-256 expected $SHA256" >&2
      echo "  SHA-256 received $GOT" >&2
      echo "Try again, or build Hermes here with: superb setup --from-source" >&2
      exit 1
    fi
    # -m: dated now, so Cargo sees that the libraries changed.
    tar -xzmf "$NEW/hermes.tar.gz" -C "$NEW"
    rm -f "$DIR/REVISION"
    rm -rf "$SRC" "$BUILD" "$DIR/LICENSES"
    mv "$NEW/src" "$SRC"
    mv "$NEW/build" "$BUILD"
    mv "$NEW/LICENSES" "$DIR/LICENSES"
    echo "$STAMP" > "$DIR/REVISION"
    echo "Hermes $REV is in $DIR"
    exit 0
  fi
  rm -rf "$NEW"
  echo "Hermes could not be downloaded: building it here instead" >&2
fi

for tool in git cmake ninja; do
  command -v "$tool" >/dev/null 2>&1 || { echo "superb setup: building Hermes needs $tool, which is not installed" >&2; exit 1; }
done

if [ ! -d "$SRC/.git" ]; then
  # Not a checkout: nothing, or a download.
  rm -rf "$SRC" "$BUILD"
  git init -q "$SRC"
  git -C "$SRC" remote add origin https://github.com/facebook/hermes.git
fi
if [ "$(git -C "$SRC" rev-parse HEAD 2>/dev/null || true)" != "$REV" ]; then
  git -C "$SRC" fetch -q --depth 1 origin "$REV"
  git -C "$SRC" checkout -q --detach FETCH_HEAD
fi

rm -f "$DIR/REVISION"
set -- -S "$SRC" -B "$BUILD" -G Ninja -DCMAKE_BUILD_TYPE=Release \
  -DHERMES_BUILD_APPLE_FRAMEWORK=OFF
if [ "$(uname)" = "Darwin" ]; then
  set -- "$@" "-DCMAKE_OSX_ARCHITECTURES=$ARCHS" "-DCMAKE_OSX_DEPLOYMENT_TARGET=$MACOS"
fi
cmake "$@"
ninja -C "$BUILD" hermesvm hermesvmlean jsi hermesc
echo "$STAMP" > "$DIR/REVISION"
echo "Hermes $REV built in $DIR"
