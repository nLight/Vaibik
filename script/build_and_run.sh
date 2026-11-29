#!/usr/bin/env bash
# Build and run VibeMic (desktop-gpui) from source.
#   run (default)  stage the engine if needed, then run a debug build
#   --build-only   release build without packaging
#   --package      ad-hoc signed DMG for this Mac's architecture (script/package_macos.sh)
#   --bridge       the legacy XIAO bridge (script/build_legacy_bridge.sh)
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
mode="${1:-run}"
if [[ "$mode" == --bridge ]]; then
  shift
  exec "$root/script/build_legacy_bridge.sh" "$@"
fi
cd "$root"
export PATH="$HOME/.cargo/bin:$PATH"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
manifest=desktop-gpui/Cargo.toml
case "$mode" in
  --build-only) exec cargo build --release --manifest-path "$manifest" ;;
  --package)
    case "$(uname -m)" in arm64) arch=arm64 ;; *) arch=x64 ;; esac
    exec ./script/package_macos.sh "$arch"
    ;;
  --verify|run)
    [[ -x build/desktop-resources/engine/nemo/bin/nemo-speech ]] || node script/prepare_desktop.mjs
    exec cargo run --manifest-path "$manifest"
    ;;
  *) echo "Usage: $0 [--build-only|--package|--bridge]" >&2; exit 2 ;;
esac
