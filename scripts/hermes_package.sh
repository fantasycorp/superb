#!/bin/sh
# Makes the ready-made Hermes that `superb setup` downloads on macOS: builds
# the pinned revision from source in a folder of its own, packs the four
# programs and libraries, the headers superb compiles against and the
# licences, and prints the SHA-256 to put in crates/superb-cli/src/hermes.sh.
#
#   scripts/hermes_package.sh [OUT]   (default OUT: target/hermes)
#
# It uploads nothing: DEPLOY.md says how. Needs git, cmake and ninja.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-$ROOT/target/hermes}
SETUP=$ROOT/crates/superb-cli/src/hermes.sh
REV=$(sed -n 's/^REV=//p' "$SETUP")
NAME=hermes-$(echo "$REV" | cut -c1-7)
[ "$(uname)" = "Darwin" ] || { echo "hermes_package: runs on macOS" >&2; exit 1; }

mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
FROM=$OUT/work
SUPERB_HERMES_DIR=$FROM sh "$SETUP" --from-source

PACK=$OUT/$NAME
rm -rf "$PACK"
mkdir -p "$PACK/LICENSES"

# The libraries and hermesc, where a CMake build has them.
for file in lib/libhermesvm.dylib jsi/libjsi.dylib API/hermes/libhermes_lean.dylib bin/hermesc; do
  mkdir -p "$PACK/build/$(dirname "$file")"
  cp "$FROM/build/$file" "$PACK/build/$file"
done
# They find libjsi relative to themselves, not in this Mac's build folder.
relative() {
  install_name_tool -delete_rpath "$FROM/build/jsi" -add_rpath "$2" "$PACK/build/$1"
}
relative lib/libhermesvm.dylib @loader_path/../jsi
relative API/hermes/libhermes_lean.dylib @loader_path/../../jsi
for file in lib/libhermesvm.dylib jsi/libjsi.dylib API/hermes/libhermes_lean.dylib bin/hermesc; do
  codesign --force --sign - "$PACK/build/$file"
  for path in "$FROM" "$HOME"; do
    if LC_ALL=C grep -a -q -F "$path" "$PACK/build/$file"; then
      echo "hermes_package: $file names a folder of this Mac: $path" >&2
      exit 1
    fi
  done
done

# The headers src/ui/hermes/shim.cpp includes, and what those include.
(cd "$FROM/src" && find API/hermes API/jsi public -name '*.h') | while read -r file; do
  mkdir -p "$PACK/src/$(dirname "$file")"
  cp "$FROM/src/$file" "$PACK/src/$file"
done
(cd "$FROM/build" && find public -name '*.h') | while read -r file; do
  mkdir -p "$PACK/build/$(dirname "$file")"
  cp "$FROM/build/$file" "$PACK/build/$file"
done

cp "$FROM/src/LICENSE" "$PACK/LICENSES/hermes.txt"
cp "$FROM/src/external/llvh/LICENSE.txt" "$PACK/LICENSES/llvh.txt"
cp "$FROM/src/include/hermes/Regex/LICENSE.TXT" "$PACK/LICENSES/hermes-regex.txt"
cp "$FROM/src/external/zip/UNLICENSE" "$PACK/LICENSES/zip.txt"
sed -n '1,/\*\*\*\//p' "$FROM/src/external/dtoa/dtoa.c" > "$PACK/LICENSES/dtoa.txt"

TAR=$OUT/$NAME-macos-universal.tar.gz
# No owner names, no extended attributes, no dates: the same files make the
# same archive.
find "$PACK" -exec touch -h -t 202001010000 {} +
(cd "$PACK" && find LICENSES build src -type f | LC_ALL=C sort) > "$OUT/files.txt"
COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata --uid 0 --gid 0 --uname '' --gname '' \
  -cf - -C "$PACK" -T "$OUT/files.txt" | gzip -n -9 > "$TAR"
rm -f "$OUT/files.txt"
echo "$TAR"
echo "SHA256=$(shasum -a 256 "$TAR" | cut -d' ' -f1)"
