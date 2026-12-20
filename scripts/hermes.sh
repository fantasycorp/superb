#!/bin/sh
# Kept for old instructions: `superb setup` runs the same script.
exec sh "$(dirname "$0")/../crates/superb-cli/src/hermes.sh" "$@"
