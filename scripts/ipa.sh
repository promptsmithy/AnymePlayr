#!/bin/bash
# Build AnymePlayr.ipa with a new version, so SideStore installs it as an update.
#   scripts/ipa.sh          0.2.0 -> 0.2.1
#   scripts/ipa.sh 0.3.0    this version (the current one: build it again)
#   OUT=<folder>            also copy the IPA there
set -euo pipefail
cd "$(dirname "$0")/.."

now=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
IFS=. read -r major minor patch <<<"$now"
new=${1:-$major.$minor.$((patch + 1))}
[[ $new =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Not a version: $new" >&2; exit 1; }
if [ "$(printf '%s\n%s\n' "$now" "$new" | sort -V | tail -1)" != "$new" ]; then
  echo "$new is older than $now" >&2
  exit 1
fi
if grep -rn "TEMP" ui/src; then
  echo "Remove the temporary test code first." >&2
  exit 1
fi

# The Apple team ID stays out of Git: it comes from .apple-team (ignored), and
# the filter drops it from the Xcode project, where Tauri writes it.
if [ -z "${APPLE_DEVELOPMENT_TEAM:-}" ]; then
  [ -f .apple-team ] || { echo "Put your Apple team ID in .apple-team" >&2; exit 1; }
  APPLE_DEVELOPMENT_TEAM=$(tr -d '[:space:]' < .apple-team)
fi
export APPLE_DEVELOPMENT_TEAM
git config filter.noteam.clean "sed -E 's/(DevelopmentTeam|DEVELOPMENT_TEAM[^=]*) = .*;/\\1 = \"\";/'"

echo "AnymePlayr $now -> $new"
sed -i '' "s/^version = \"$now\"/version = \"$new\"/" Cargo.toml
sed -i '' "s/\"version\": \"$now\"/\"version\": \"$new\"/" src-tauri/tauri.conf.json
sed -i '' "s/\(CFBundle[A-Za-z]*Version[A-Za-z]*: \"\{0,1\}\)$now/\1$new/" src-tauri/gen/apple/project.yml

# Error messages in the app name the source files: without the home folder.
[ ! -e .cargo/config.toml ] || { echo ".cargo/config.toml is in the way" >&2; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"; rm -f .cargo/config.toml; rmdir .cargo 2>/dev/null || true' EXIT
mkdir -p .cargo
cat > .cargo/config.toml <<TOML
[target.aarch64-apple-ios]
rustflags = ["--remap-path-prefix=$HOME=/build"]
[env]
CFLAGS_aarch64_apple_ios = "-ffile-prefix-map=$HOME=/build"
TOML

ipa=src-tauri/gen/apple/build/arm64/AnymePlayr.ipa
rm -f "$ipa"
# Without Apple's signature and profile: SideStore signs the app for whoever
# installs it, and AnymePlayr has no entitlements that would get lost.
archives=src-tauri/gen/apple/build
rm -rf "$archives"/*.xcarchive
LANG=en_US.UTF-8 cargo tauri ios build --no-sign --archive-only
built=$(find "$archives" -path '*.xcarchive/Products/Applications/AnymePlayr.app' -maxdepth 5 | head -1)
[ -d "$built" ] || { echo "No app was built" >&2; exit 1; }
mkdir -p "$tmp/new/Payload" "$(dirname "$ipa")"
cp -R "$built" "$tmp/new/Payload/"
rm -f "$tmp/new/Payload/AnymePlayr.app/embedded.mobileprovision"
codesign --force --sign - "$tmp/new/Payload/AnymePlayr.app" 2>/dev/null
(cd "$tmp/new" && zip -qry -X "$OLDPWD/$ipa" Payload)

# Check what was really built.
unzip -q "$ipa" -d "$tmp"
app="$tmp/Payload/AnymePlayr.app"
get() { /usr/libexec/PlistBuddy -c "Print $1" "$app/Info.plist"; }
[ "$(get CFBundleShortVersionString)" = "$new" ] && [ "$(get CFBundleVersion)" = "$new" ] ||
  { echo "The IPA doesn't say $new" >&2; exit 1; }
[ "$(get CFBundleIdentifier)" = com.promptsmithy.anymeplayr ] ||
  { echo "The bundle ID changed: it would install as another app" >&2; exit 1; }
codesign --verify --deep --strict "$app"
echo "AnymePlayr $new: signature ok, $(stat -f %z "$ipa") bytes"

if [ -n "${OUT:-}" ]; then
  cp "$ipa" "$OUT/AnymePlayr.ipa"
  cmp "$ipa" "$OUT/AnymePlayr.ipa"
  echo "Copied to $OUT/AnymePlayr.ipa"
fi
