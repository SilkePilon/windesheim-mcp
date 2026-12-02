#!/usr/bin/env bash
# Write the server.json to publish for one release: version and download URLs for <tag>, and
# each bundle's sha256 from <dir> (the .mcpb files built by mcpb/pack.sh).
#
#   mcpb/server-json.sh <tag> <dir> > server.json
set -euo pipefail

tag="$1"
dir="$2"
here="$(cd "$(dirname "$0")" && pwd)"
version="${tag#v}"
base="https://github.com/SilkePilon/windesheim-mcp/releases/download/$tag"

sums="{}"
for f in "$dir"/*.mcpb; do
  name="$(basename "$f")"
  if command -v sha256sum >/dev/null; then
    sum="$(sha256sum "$f" | cut -d' ' -f1)"
  else
    sum="$(shasum -a 256 "$f" | cut -d' ' -f1)"
  fi
  sums="$(jq --arg n "$name" --arg s "$sum" '. + {($n): $s}' <<<"$sums")"
done

jq --arg v "$version" --arg base "$base" --argjson sums "$sums" '
  .version = $v
  | .packages |= map(
      (.identifier | split("/") | last) as $name
      | if $sums[$name] == null then error("no bundle built for \($name)") else . end
      | .identifier = "\($base)/\($name)"
      | .fileSha256 = $sums[$name]
    )' "$here/../server.json"
