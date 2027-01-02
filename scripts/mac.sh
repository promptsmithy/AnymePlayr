#!/bin/bash
# Build the Mac app for Apple silicon and Intel, as target/release-mac/AnymePlayr_<version>_mac.dmg.
# It has no Apple developer behind it ("ad-hoc" signed), so a Mac asks before it opens it.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
if grep -rn "TEMP" ui/src; then
  echo "Remove the temporary test code first." >&2
  exit 1
fi

# Error messages in the app name the source files: without the home folder.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
export CFLAGS="-ffile-prefix-map=$HOME=/build"
# CI: no Finder window while the disk image is made.
CI=true CARGO_TARGET_DIR="$PWD/target/mac-build" cargo tauri build --target universal-apple-darwin --bundles app,dmg

bundle=target/mac-build/universal-apple-darwin/release/bundle
app="$bundle/macos/AnymePlayr.app"
dmg=$(find "$bundle/dmg" -name "AnymePlayr_${version}_*.dmg" | head -1)
get() { /usr/libexec/PlistBuddy -c "Print $1" "$app/Contents/Info.plist"; }
[ "$(get CFBundleShortVersionString)" = "$version" ] || { echo "The app doesn't say $version" >&2; exit 1; }
[ "$(get CFBundleIdentifier)" = com.promptsmithy.anymeplayr ] || { echo "The bundle ID changed" >&2; exit 1; }
get NSLocalNetworkUsageDescription >/dev/null
codesign --verify --deep --strict "$app"
[ "$(lipo -archs "$app/Contents/MacOS/"*)" = "x86_64 arm64" ] || { echo "Not for both kinds of Mac" >&2; exit 1; }
if codesign -dvv "$app" 2>&1 | grep -qE "^Authority|^TeamIdentifier=[A-Z0-9]{10}$"; then
  echo "The app names its developer" >&2
  exit 1
fi
if LC_ALL=C grep -raqiE "$HOME|$(id -un)" "$app"; then
  echo "The app names you or your home folder" >&2
  exit 1
fi
mkdir -p target/release-mac
rm -f target/release-mac/*
cp "$dmg" "target/release-mac/AnymePlayr_${version}_mac.dmg"
echo "AnymePlayr $version for Mac: $(stat -f %z target/release-mac/*.dmg) bytes, no developer details"
