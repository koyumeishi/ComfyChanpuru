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
# The bundle README (packaging/README-bundle.md) replaces the repo README,
# whose build-from-source instructions are dead ends for archive users.
cp "$ROOT/packaging/README-bundle.md" "$STAGE/README.md"
cp "$LICENSE_DIR/THIRD_PARTY_LICENSES.txt" \
   "$LICENSE_DIR/licenses.json" \
   "$LICENSE_DIR/sbom.cyclonedx.json" \
   "$STAGE/"

# Sample sources only (generated *.prompt.json etc. are not shipped):
# top-level examples plus the multi-file / shared-library trees.
cp "$ROOT"/examples/*.chanpuru "$STAGE/examples/"
cp -R "$ROOT/examples/multi_file" "$ROOT/examples/shared_lib" "$STAGE/examples/"
# Generated compile outputs that happen to be committed under the
# subdirectories are not shipped (consistent with the top-level glob).
find "$STAGE/examples" -name '*.prompt.json' -delete

# Bundled recipe tree: comfyc-web's default recipe search root is
# ./recipes relative to the working directory, and the widget plugins
# referenced by shipped examples live under recipes/widgets/.
cp -R "$ROOT/recipes" "$STAGE/recipes"

echo "staged bundle: $STAGE"
