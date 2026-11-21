#!/bin/sh
# Build a release zip whose contents sit at the root (no top folder), so it can be
# extracted straight over an existing install. Never includes user settings or recordings.
set -e
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
OUT="${1:-..}/irisrs.zip"   # no version in the name: always extract to the same \irisrs\ folder
rm -f "$OUT"
zip -qr "$OUT" . -x 'target/*' 'data/*' 'irisrs.json' 'irisrs.json.*' '*.tmp' '.git/*'
echo "$OUT"
