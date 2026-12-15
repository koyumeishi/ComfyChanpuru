#!/usr/bin/env bash
# Stage a release bundle directory for one target triple.
#
# Usage:
#   scripts/package-bundle.sh <tag> <target-triple> [release-dir] [license-dir]
#
# Defaults:
#   release-dir  target/<target-triple>/release
#   license-dir  dist/licenses
#
# The staged bundle is written to dist/comfy-chanpuru-<tag>-<target>/.
# Archiving is left to the caller (the release workflow uses Compress-Archive
# on Windows and tar on Linux/macOS) so this script stays portable.
set -euo pipefail

TAG="${1:?usage: package-bundle.sh <tag> <target-triple> [release-dir] [license-dir]}"
TARGET="${2:?usage: package-bundle.sh <tag> <target-triple> [release-dir] [license-dir]}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RELEASE_DIR="${3:-$ROOT/target/$TARGET/release}"
LICENSE_DIR="${4:-$ROOT/dist/licenses}"

BUNDLE_NAME="comfy-chanpuru-${TAG}-${TARGET}"
DIST="$ROOT/dist"
STAGE="$DIST/$BUNDLE_NAME"

BIN_EXT=""
case "$TARGET" in
  *windows*) BIN_EXT=".exe" ;;
esac

rm -rf "$STAGE"
mkdir -p "$STAGE/examples"

for bin in comfyc comfyc-lsp comfyc-web; do
  cp "$RELEASE_DIR/$bin$BIN_EXT" "$STAGE/$bin$BIN_EXT"
done

cp "$ROOT/LICENSE" "$STAGE/LICENSE"
cp "$ROOT/README.md" "$STAGE/README.md"
cp "$LICENSE_DIR/THIRD_PARTY_LICENSES.txt" \
   "$LICENSE_DIR/licenses.json" \
   "$LICENSE_DIR/sbom.cyclonedx.json" \
   "$STAGE/"

# Top-level sample sources only (generated *.prompt.json etc. are not shipped).
cp "$ROOT"/examples/*.chanpuru "$STAGE/examples/"

echo "staged bundle: $STAGE"
