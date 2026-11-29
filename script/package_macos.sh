#!/usr/bin/env bash
# Build VibeMic (desktop-gpui) as a signed macOS app and DMG per architecture, with the
# Parakeet engine, the native helper and the board firmware inside, then verify it.
set -euo pipefail

usage() { echo 'Usage: script/package_macos.sh [--signed|--distribution] [arm64|x64|both]'; }
fail() { echo "$*" >&2; exit 1; }

distribution=false
signed=false
case "${1:-}" in
  --help|-h) usage; exit ;;
  --signed) signed=true; shift ;;
  --distribution) signed=true; distribution=true; shift ;;
esac
[[ $# -le 1 ]] || { usage >&2; exit 2; }
case "${1:-both}" in
  both) architectures=(arm64 x64) ;;
  arm64|x64) architectures=("$1") ;;
  *) usage >&2; exit 2 ;;
esac
[[ $(uname -s) == Darwin ]] || fail 'Packaging DMGs requires macOS.'

identity=-
if "$distribution"; then
  if [[ -n "${VIBEMIC_MAC_NOTARY_KEY:-}" ]]; then
    [[ -n "${VIBEMIC_MAC_NOTARY_KEY_ID:-}" && -n "${VIBEMIC_MAC_NOTARY_ISSUER:-}" ]] \
      || fail 'Set VIBEMIC_MAC_NOTARY_KEY_ID and VIBEMIC_MAC_NOTARY_ISSUER alongside VIBEMIC_MAC_NOTARY_KEY.'
    [[ -f "$VIBEMIC_MAC_NOTARY_KEY" ]] || fail 'VIBEMIC_MAC_NOTARY_KEY must point to a notarytool .p8 key.'
    notary_args=(--key "$VIBEMIC_MAC_NOTARY_KEY" --key-id "$VIBEMIC_MAC_NOTARY_KEY_ID" --issuer "$VIBEMIC_MAC_NOTARY_ISSUER")
  else
    profile=${VIBEMIC_MAC_NOTARY_PROFILE:-}
    [[ -n "$profile" ]] || fail 'Set VIBEMIC_MAC_NOTARY_PROFILE or the VIBEMIC_MAC_NOTARY_KEY triple.'
    notary_args=(--keychain-profile "$profile")
    if [[ -n "${VIBEMIC_MAC_NOTARY_KEYCHAIN:-}" ]]; then
      notary_args+=(--keychain "$VIBEMIC_MAC_NOTARY_KEYCHAIN")
    fi
  fi
fi
if "$signed"; then
  requested=$(printf '%s' "${VIBEMIC_MAC_SIGNING_SHA1:-}" | tr '[:lower:]' '[:upper:]')
  identity=$(/usr/bin/security find-identity -v -p codesigning | awk -v requested="$requested" '
    /"Developer ID Application:/ && (!length(requested) || $2 == requested) {print $2}
  ')
  [[ -n "$identity" ]] || fail 'No matching Developer ID Application identity in the keychain.'
  [[ "$identity" =~ ^[[:xdigit:]]{40}$ ]] || fail 'Select one valid Developer ID Application identity with VIBEMIC_MAC_SIGNING_SHA1.'
fi

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
export PATH="$HOME/.cargo/bin:$PATH"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
export SDKROOT="${SDKROOT:-$(xcrun --sdk macosx --show-sdk-path)}"
export MACOSX_DEPLOYMENT_TARGET=13.3
command -v cargo >/dev/null || fail 'Install a stable Rust toolchain with rustup.'
command -v node >/dev/null || fail 'Install Node.js 22+ for script/prepare_desktop.mjs.'

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' desktop-gpui/Cargo.toml | head -n 1)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Unexpected version in desktop-gpui/Cargo.toml: $version"
destination="$root/build/source-release/macos"
if "$distribution"; then destination+="-distribution"
elif "$signed"; then destination+="-signed"; fi
mkdir -p "$destination"
stage=$(mktemp -d "$root/build/macos-package.XXXXXX")
mount=$(mktemp -d /private/tmp/vibemic-dmg.XXXXXX)
mounted=false
cleanup() {
  if "$mounted"; then
    hdiutil detach "$mount" -quiet || { echo "Detach $mount before removing $stage." >&2; return; }
  fi
  rmdir "$mount"
  rm -rf -- "$stage"
}
trap cleanup EXIT

verify_signer() {
  if ! "$signed"; then return; fi
  local prefix="$stage/signing-certificate-"
  # Never compare against a certificate left over from the previous binary.
  rm -f -- "$prefix"*
  /usr/bin/codesign -d --extract-certificates="$prefix" "$1"
  [[ -s "${prefix}0" ]] || fail "No Developer ID certificate in $1."
  local actual
  actual=$(shasum -a 1 "${prefix}0" | awk '{print toupper($1)}')
  [[ "$actual" == "$identity" ]] || fail "Unexpected signing identity in $1."
}

notarize() {
  local dmg=$1 arch=$2
  local receipt="$stage/notary-$arch-${dmg##*/}.json"
  local submit_status=0 status submission_id
  xcrun notarytool submit "$dmg" "${notary_args[@]}" --wait --timeout 30m --output-format json > "$receipt" || submit_status=$?
  status=$(/usr/bin/plutil -extract status raw -o - "$receipt" 2>/dev/null || true)
  if [[ "$submit_status" != 0 || "$status" != Accepted ]]; then
    cat "$receipt" >&2
    if [[ "$status" == Invalid || "$status" == Rejected ]]; then
      if submission_id=$(/usr/bin/plutil -extract id raw -o - "$receipt" 2>/dev/null); then
        xcrun notarytool log "$submission_id" "${notary_args[@]}" >&2 || true
      fi
    fi
    fail 'The notarization request failed.'
  fi
  cat "$receipt"
  xcrun stapler staple "$dmg"
  xcrun stapler validate "$dmg"
  /usr/bin/codesign --verify --strict "$dmg"
  spctl --assess --verbose=2 --type open --context context:primary-signature "$dmg"
}

# The app bundle: the binary, the staged engine and firmware, Info.plist, signatures.
build_app() {
  local target=$1 work=$2
  local binary="desktop-gpui/target/$target/release/vibemic-gpui"
  local app="$work/dmg/VibeMic.app"
  local contents="$app/Contents"
  mkdir -p "$contents/MacOS" "$contents/Resources/vibemic"
  cp "$binary" "$contents/MacOS/VibeMic"
  cp desktop-gpui/assets/icon.icns "$contents/Resources/icon.icns"
  ditto build/desktop-resources/engine "$contents/Resources/vibemic/engine"
  ditto build/desktop-resources/firmware "$contents/Resources/vibemic/firmware"
  # Same identifier as the former Tauri app, so macOS keeps the microphone,
  # Accessibility and Input Monitoring permissions people already granted.
  cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleLocalizations</key><array><string>en</string><string>ru</string></array>
    <key>CFBundleDisplayName</key><string>VibeMic</string>
    <key>CFBundleExecutable</key><string>VibeMic</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundleIdentifier</key><string>dev.vibemic.desktop</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>VibeMic</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
    <key>LSMinimumSystemVersion</key><string>13.3</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>VibeMic uses the selected microphone to transcribe your push-to-talk recordings.</string>
</dict>
</plist>
EOF
  plutil -lint "$contents/Info.plist" >/dev/null
  # Sign from the inside out. Ad-hoc builds (identity "-") skip the hardened runtime and
  # the timestamp, which need a Developer ID.
  local sign=(/usr/bin/codesign --force --sign "$identity")
  if [[ "$identity" != - ]]; then sign+=(--options runtime --timestamp); fi
  while IFS= read -r -d '' file; do
    if file -b "$file" | grep -q 'Mach-O'; then "${sign[@]}" "$file"; fi
  done < <(find "$contents/Resources/vibemic/engine" -type f -print0)
  "${sign[@]}" --entitlements desktop-gpui/assets/entitlements.mac.plist "$app"
  /usr/bin/codesign --verify --deep --strict "$app"
  ln -s /Applications "$work/dmg/Applications"
}

for arch in "${architectures[@]}"; do
  case "$arch" in
    arm64) target=aarch64-apple-darwin; expected=arm64 ;;
    x64) target=x86_64-apple-darwin; expected=x86_64 ;;
  esac
  rustup target add "$target" >/dev/null
  env -u VIBEMIC_NEMO_RUNTIME -u VIBEMIC_DRAFT_HELPER -u VIBEMIC_RESOURCES \
    VIBEMIC_MAC_ARCH="$arch" node script/prepare_desktop.mjs
  cargo build --release --locked --manifest-path desktop-gpui/Cargo.toml --target "$target"

  work="$stage/app-$arch"
  build_app "$target" "$work"
  dmg="$stage/VibeMic-$version-$arch.dmg"
  hdiutil create -quiet -volname VibeMic -srcfolder "$work/dmg" -fs HFS+ -format UDZO "$dmg"
  if "$signed"; then /usr/bin/codesign --force --sign "$identity" --timestamp "$dmg"; fi
  hdiutil verify "$dmg"

  hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mount" "$dmg"
  mounted=true
  app="$mount/VibeMic.app"
  contents="$app/Contents"
  packed="$contents/Resources/vibemic"
  /usr/bin/codesign --verify --deep --strict "$app"
  verify_signer "$app"
  [[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$contents/Info.plist") == "$version" ]] \
    || fail "Unexpected version in $app."
  for binary in "$contents/MacOS/VibeMic" "$packed/engine/nemo/bin/nemo-speech" \
      "$packed/engine/vibemic-desktop-draft"; do
    [[ $(lipo -archs "$binary") == "$expected" ]] || fail "Unexpected architecture in $binary."
    /usr/bin/codesign --verify --strict "$binary"
    verify_signer "$binary"
  done
  for binary in "$packed/engine/nemo/lib/"*.dylib; do
    [[ -L "$binary" ]] && continue
    [[ $(lipo -archs "$binary") == "$expected" ]] || fail "Unexpected architecture in $binary."
    /usr/bin/codesign --verify --strict "$binary"
    verify_signer "$binary"
  done
  for uf2 in "$root/build/desktop-resources/firmware/"*.uf2; do cmp "$uf2" "$packed/firmware/${uf2##*/}"; done
  hdiutil detach "$mount" -quiet
  mounted=false

  if "$signed"; then
    /usr/bin/codesign --verify --strict "$dmg"
    verify_signer "$dmg"
  fi
  if "$distribution"; then notarize "$dmg" "$arch"; fi
  mv -f -- "$dmg" "$destination/"
  printf 'Verified %s/%s\n' "$destination" "${dmg##*/}"
done
