#!/usr/bin/env bash
# Build, sign, notarize and (optionally) upload the macOS app + DMG locally.
#
# Usage:
#   cp scripts/mac-release.env.example scripts/mac-release.env.local
#   # fill in scripts/mac-release.env.local (git-ignored)
#   scripts/build-mac.sh                 # Apple Silicon (default)
#   scripts/build-mac.sh x86_64          # Intel
#   scripts/build-mac.sh aarch64 --upload  # also upload to the draft GitHub release
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="${MAC_RELEASE_ENV:-$ROOT/scripts/mac-release.env.local}"
ARCH="${1:-aarch64}"
UPLOAD="${2:-}"

case "$ARCH" in
  aarch64 | x86_64) TARGET="$ARCH-apple-darwin" ;;
  *) echo "Unknown arch '$ARCH' (use aarch64 or x86_64)" >&2; exit 1 ;;
esac

if [[ ! -f "$ENV_FILE" ]]; then
  echo "Missing $ENV_FILE — copy scripts/mac-release.env.example and fill it in." >&2
  exit 1
fi
# shellcheck disable=SC1090
set -a; source "$ENV_FILE"; set +a

require() {
  local name
  for name in "$@"; do
    if [[ -z "${!name:-}" ]]; then
      echo "$name is not set in $ENV_FILE" >&2
      exit 1
    fi
  done
}
require APPLE_SIGNING_IDENTITY APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID

# Updater signing key (must match plugins.updater.pubkey in tauri.conf.json).
TAURI_KEY_FILE="${TAURI_SIGNING_PRIVATE_KEY_FILE:-$HOME/.tauri/sagar-updater.key}"
TAURI_PASS_FILE="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD_FILE:-$HOME/.tauri/sagar-updater.password}"
if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
  [[ -f "$TAURI_KEY_FILE" ]] || { echo "Updater key not found: $TAURI_KEY_FILE" >&2; exit 1; }
  TAURI_SIGNING_PRIVATE_KEY="$(cat "$TAURI_KEY_FILE")"
fi
if [[ -z "${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}" && -f "$TAURI_PASS_FILE" ]]; then
  TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(cat "$TAURI_PASS_FILE")"
fi
export TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
export APPLE_SIGNING_IDENTITY APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID

[[ -f "$ROOT/src-tauri/sagarnet.json" ]] || {
  echo "src-tauri/sagarnet.json is missing (copy sagarnet.example.json and fill it in)." >&2
  exit 1
}

# Embed the provisioning profile only for this local build, without touching
# tauri.conf.json (CI keeps its own config).
CONFIG_ARGS=()
if [[ -n "${APPLE_PROVISIONING_PROFILE:-}" ]]; then
  [[ -f "$APPLE_PROVISIONING_PROFILE" ]] || {
    echo "Provisioning profile not found: $APPLE_PROVISIONING_PROFILE" >&2
    exit 1
  }
  PROFILE_JSON="$(bun -e 'console.log(JSON.stringify({bundle:{macOS:{files:{"embedded.provisionprofile":process.argv[1]}}}}))' "$APPLE_PROVISIONING_PROFILE")"
  CONFIG_ARGS=(--config "$PROFILE_JSON")
fi

cd "$ROOT"
git submodule update --init --recursive
bun install --frozen-lockfile

echo "==> Building $TARGET (signing as: $APPLE_SIGNING_IDENTITY)"
bun tauri build --target "$TARGET" "${CONFIG_ARGS[@]}" -- --locked

BUNDLE="$ROOT/src-tauri/target/$TARGET/release/bundle"
APP="$(find "$BUNDLE/macos" -maxdepth 1 -name '*.app' | head -1)"
DMG="$(find "$BUNDLE/dmg" -maxdepth 1 -name '*.dmg' | head -1)"

echo "==> Verifying signature and notarization"
codesign --verify --deep --strict --verbose=2 "$APP"
spctl --assess --type execute --verbose "$APP"

# Tauri notarizes the .app; the DMG wrapper needs its own notarization + staple.
echo "==> Notarizing DMG"
xcrun notarytool submit "$DMG" \
  --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" --wait
xcrun stapler staple "$DMG"
spctl --assess --type open --context context:primary-signature --verbose "$DMG"

echo
echo "Built files:"
ls -1 "$DMG" "$BUNDLE"/macos/*.app.tar.gz "$BUNDLE"/macos/*.app.tar.gz.sig

if [[ "$UPLOAD" == "--upload" ]]; then
  TAG="v$(bun -e 'console.log((await Bun.file("src-tauri/tauri.conf.json").json()).version)')"
  # Match tauri-action's asset names so the publish-release job finds them.
  APP_TGZ="$(ls "$BUNDLE"/macos/*.app.tar.gz)"
  ARCH_LABEL="$([[ "$ARCH" == aarch64 ]] && echo aarch64 || echo x64)"
  PRODUCT="$(basename "$APP" .app)"
  STAGE="$(mktemp -d)"
  cp "$APP_TGZ" "$STAGE/${PRODUCT}_${ARCH_LABEL}.app.tar.gz"
  cp "$APP_TGZ.sig" "$STAGE/${PRODUCT}_${ARCH_LABEL}.app.tar.gz.sig"
  echo "==> Uploading to draft release $TAG"
  gh release upload "$TAG" "$DMG" "$STAGE"/* --clobber
  rm -rf "$STAGE"
fi
