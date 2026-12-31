#!/bin/sh
# Refresh the EasyList copy that ships with AnymePlayr, so ads are blocked on the
# very first start and without a connection. Run it before a release.
set -eu
cd "$(dirname "$0")/../src-tauri/lists"
curl -fsS --max-time 60 -o easylist.part https://easylist.to/easylist/easylist.txt
head -1 easylist.part | grep -q '^\[Adblock Plus' || { echo "not a filter list" >&2; exit 1; }
gzip -9nc easylist.part > easylist.txt.gz
rm easylist.part
date +%s > easylist.date
wc -c easylist.txt.gz
