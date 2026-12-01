#!/bin/sh
# Downloads the Upscayl CLI and the digital-art model into src-tauri/resources/upscayl (bundled into the app).
# Both are open source (AGPL-3.0 / Real-ESRGAN); the files are not committed, run this once after cloning.
# Files already installed with the right checksums are not downloaded again.
set -eu

# When changing a version, update src-tauri/resources/upscayl/NOTICE (and LICENSE) to match.
# CLI_TAG, CLI_SHA and CLI_BIN_SHA change together: an installed machine skips the download on CLI_BIN_SHA alone.
CLI_TAG="20251207-174704"
MODEL_TAG="v2.15.0"
CLI_URL="https://github.com/upscayl/upscayl-ncnn/releases/download/$CLI_TAG/upscayl-bin-$CLI_TAG-macos.zip"
MODEL_URL="https://raw.githubusercontent.com/upscayl/upscayl/$MODEL_TAG/resources/models"
CLI_SHA="277419791281a56eae0c739c70120b974d7267cf7c2de8e86dc09798d4b314db"
# upscayl-bin as unpacked from the zip above.
CLI_BIN_SHA="b7f54f362fc10d5f334e587fb90917e95a5557ec1cfefbddce78657dd3fee055"
BIN_SHA="fe01c269cfd10cdef8e018ab66ebe750cf79c7af4d1f9c16c737e1295229bacc"
PARAM_SHA="2b8fb6e0ae4d2d85704ca08c119a2f5ea40add4f2ecd512eb7f4cd44b6127ed4"

root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/src-tauri/resources/upscayl"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

matches() { [ -f "$1" ] && echo "$2  $1" | shasum -a 256 -c - >/dev/null 2>&1; }
check() { matches "$1" "$2" || { echo "checksum mismatch: $1" >&2; exit 1; }; }
# --retry-all-errors: a plain --retry gives up on odd statuses such as GitHub's one-off 618.
# A stalled transfer (under 1 KiB/s for 60 s) fails, so that it is retried too.
download() {
  curl -fsSL --retry 5 --retry-delay 5 --retry-all-errors \
    --connect-timeout 30 --speed-limit 1024 --speed-time 60 -o "$1" "$2"
}

# Downloads go to $work and reach $dest only after their checksum passed.
fetch_model() {
  matches "$dest/models/$1" "$2" && return 0
  download "$work/$1" "$MODEL_URL/$1"
  check "$work/$1" "$2"
  mv "$work/$1" "$dest/models/$1"
}

mkdir -p "$dest/models"
if ! matches "$dest/upscayl-bin" "$CLI_BIN_SHA"; then
  download "$work/cli.zip" "$CLI_URL"
  check "$work/cli.zip" "$CLI_SHA"
  unzip -q -o "$work/cli.zip" -d "$work/cli"
  bin="$work/cli/upscayl-bin-$CLI_TAG-macos/upscayl-bin"
  check "$bin" "$CLI_BIN_SHA"
  mv "$bin" "$dest/upscayl-bin"
fi
chmod +x "$dest/upscayl-bin"

fetch_model digital-art-4x.bin "$BIN_SHA"
fetch_model digital-art-4x.param "$PARAM_SHA"
echo "Upscayl installed in $dest"
