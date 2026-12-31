#!/bin/sh
set -eu

app=${1:?App bundle path required}
assets="$(dirname "$0")/../macos/spotlight"
importer="$app/Contents/Library/Spotlight/ScribblerSpotlight.mdimporter"

mkdir -p "$importer/Contents/MacOS"
install -m 644 "$assets/Info.plist" "$importer/Contents/Info.plist"
plutil -lint "$importer/Contents/Info.plist"
xcrun clang -fobjc-arc -fvisibility=hidden -Wall -Wextra -Werror -bundle \
    -mmacosx-version-min=12.0 -framework CoreServices -framework Foundation \
    -o "$importer/Contents/MacOS/ScribblerSpotlight" "$assets/ProjectImporter.m"
codesign --force --sign - "$importer"
codesign --verify --strict "$importer"
rm -rf "$app/Contents/PlugIns/ScribblerSpotlight.appex"
