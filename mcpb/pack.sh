#!/usr/bin/env bash
# Pack one .mcpb bundle for one platform from a built windesheim-mcp binary.
#
#   mcpb/pack.sh <version> <platform: darwin|win32|linux> <binary> <out.mcpb>
#
# Copies mcpb/manifest.json with the version, entry point and platform filled in, the binary
# (as server/windesheim-mcp, or server/windesheim-mcp.exe on win32) and LICENSE into a staging
# directory and packs it with the official CLI (`npx @anthropic-ai/mcpb pack`). Used by
# .github/workflows/mcpb.yml; runs locally too (needs jq and npx).
set -euo pipefail

MCPB_CLI="${MCPB_CLI:-npx -y @anthropic-ai/mcpb@2.1.2}"

version="$1"
platform="$2"
binary="$3"
out="$4"

here="$(cd "$(dirname "$0")" && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/server"

case "$platform" in
  win32) entry="server/windesheim-mcp.exe" ;;
  darwin|linux) entry="server/windesheim-mcp" ;;
  *) echo "unknown platform: $platform" >&2; exit 2 ;;
esac

cp "$binary" "$stage/$entry"
chmod 755 "$stage/$entry"
cp "$here/../LICENSE" "$stage/LICENSE"
jq --arg v "$version" --arg e "$entry" --arg p "$platform" \
  '.version = $v | .server.entry_point = $e | .compatibility.platforms = [$p]' \
  "$here/manifest.json" > "$stage/manifest.json"

$MCPB_CLI validate "$stage/manifest.json"
mkdir -p "$(dirname "$out")"
$MCPB_CLI pack "$stage" "$out"
