#!/bin/bash
# Release the version that scripts/ipa.sh and scripts/mac.sh built.
#   scripts/release.sh prepare NOTES-FILE   checks the IPA, adds it to sidestore.json
#   (commit, push it to the `windows` branch and wait for its run)
#   scripts/release.sh publish NOTES-FILE RUN   all three apps, once that run has passed
set -euo pipefail
cd "$(dirname "$0")/.."

step=${1:?prepare or publish}
notes=$(cat "${2:?A file that says what is new}")
repo=promptsmithy/AnymePlayr
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ipa="$PWD/target/release-ipa/AnymePlayr.ipa"
dmg="$PWD/target/release-mac/AnymePlayr_${version}_mac.dmg"

publish() {
  local run=$1 files=target/release-files
  [ -z "$(git status --porcelain)" ] || { echo "Commit everything first." >&2; exit 1; }
  [ "$(gh run view "$run" --repo "$repo" --json conclusion,headSha --jq '.conclusion + " " + .headSha')" = "success $(git rev-parse HEAD)" ] ||
    { echo "Run $run did not pass for this commit" >&2; exit 1; }
  grep -q "$(shasum -a 256 "$ipa" | cut -d' ' -f1)" sidestore.json || { echo "sidestore.json is for another IPA" >&2; exit 1; }
  [ -f "$dmg" ] || { echo "Run scripts/mac.sh first." >&2; exit 1; }
  rm -rf "$files" && mkdir -p "$files"
  gh run download "$run" --repo "$repo" --name installer --dir "$files/run"
  mv "$files/run/single/AnymePlayr_${version}_x64.exe" "$files/"
  rm -rf "$files/run"
  if LC_ALL=C grep -qaiE "$HOME|$(id -un)" "$files"/*.exe; then echo "The exe names you" >&2; exit 1; fi
  cp "$ipa" "$dmg" "$files/"
  (cd "$files" && shasum -a 256 -- *.exe *.dmg *.ipa > SHA256SUMS.txt)
  git push -q origin HEAD:main
  gh release create "v$version" "$files"/* --repo "$repo" --draft --title "AnymePlayr $version" --notes "$notes"
  # GitHub's bot publishes these files, see .github/workflows/publish.yml.
  gh workflow run publish.yml --repo "$repo" -f "tag=v$version"
  for _ in $(seq 60); do
    sleep 3
    [ "$(gh release view "v$version" --repo "$repo" --json isDraft --jq .isDraft 2>/dev/null)" = false ] && { echo "Released."; return; }
  done
  echo "Not published yet, see the Publish workflow." >&2
  exit 1
}
if [ "$step" = publish ]; then
  publish "${3:?The number of the Windows run}"
  exit
fi

built=src-tauri/gen/apple/build/arm64/AnymePlayr.ipa
[ -f "$built" ] || { echo "Run scripts/ipa.sh first." >&2; exit 1; }

# Without the developer's profile (it lists their team and devices) and
# signature: SideStore signs the app for whoever installs it.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
unzip -q "$built" -d "$tmp"
app="$tmp/Payload/AnymePlayr.app"
got=$(/usr/libexec/PlistBuddy -c "Print CFBundleShortVersionString" "$app/Info.plist")
[ "$got" = "$version" ] || { echo "The IPA is $got, not $version" >&2; exit 1; }
id=$(/usr/libexec/PlistBuddy -c "Print CFBundleIdentifier" "$app/Info.plist")
privacy=$(python3 -c 'import json, plistlib, sys; print(json.dumps({k: v for k, v in plistlib.load(open(sys.argv[1], "rb")).items() if isinstance(v, str)}))' "$app/Info.plist")
rm -f "$app/embedded.mobileprovision"
codesign --force --sign - "$app" 2>/dev/null
codesign --verify --deep --strict "$app"
if codesign -dvv "$app" 2>&1 | grep -qE "^Authority|^TeamIdentifier=[A-Z0-9]{10}$"; then
  echo "The IPA still names its developer team" >&2
  exit 1
fi
if LC_ALL=C grep -raqiE "$HOME|$(id -un)" "$app"; then
  echo "The IPA names you or your home folder" >&2
  exit 1
fi
mkdir -p target/release-ipa
rm -f "$ipa"
(cd "$tmp" && zip -qry -X "$ipa" Payload)

add_to_source() {
  PRIVACY=$privacy ID=$id VERSION=$version NOTES=$notes REPO=$repo IPA=$ipa SOURCE=sidestore.json python3 - <<'PY'
import datetime, hashlib, json, os, re
e = os.environ
# SideStore shows plain text: only what's new, without Markdown and install help.
notes = re.sub(r"\*+", "", e["NOTES"].split("\n\n**iPhone")[0]).strip()
data = open(e["IPA"], "rb").read()
source = json.load(open(e["SOURCE"]))
app = source["apps"][0]
# Versions under another app ID can't be installed as this app.
if app["bundleIdentifier"] != e["ID"]:
    app["bundleIdentifier"] = e["ID"]
    app["versions"] = []
# SideStore compares these with what the app asks for.
app["appPermissions"]["privacy"] = {k: v for k, v in json.loads(e["PRIVACY"]).items() if k.endswith("UsageDescription")}
new = {
    "version": e["VERSION"],
    "buildVersion": e["VERSION"],
    "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "localizedDescription": notes,
    "downloadURL": f"https://github.com/{e['REPO']}/releases/download/v{e['VERSION']}/AnymePlayr.ipa",
    "size": len(data),
    "sha256": hashlib.sha256(data).hexdigest(),
    "minOSVersion": "16.0",
}
# Newest first: SideStore takes the first one as the latest.
app["versions"] = [new] + [v for v in app["versions"] if v["version"] != e["VERSION"]]
with open(e["SOURCE"], "w") as f:
    json.dump(source, f, indent=2, ensure_ascii=False)
    f.write("\n")
PY
}

echo "AnymePlayr $version: $(stat -f %z "$ipa") bytes, no developer details"
add_to_source
