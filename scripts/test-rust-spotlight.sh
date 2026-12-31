#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
test_dir=$(mktemp -d)
trap 'rm -rf "$test_dir"' EXIT

app=${1:-"$test_dir/Spotlight Test.app"}
if [ "$#" -eq 0 ]; then
    sh scripts/build-rust-spotlight.sh "$app"
else
    codesign --verify --deep --strict "$app"
fi
importer="$app/Contents/Library/Spotlight/ScribblerSpotlight.mdimporter"
plist="$importer/Contents/Info.plist"
plutil -lint "$plist"
codesign --verify --strict "$importer"
test ! -e "$app/Contents/PlugIns/ScribblerSpotlight.appex"
test "$(plutil -extract CFBundleDocumentTypes.0.CFBundleTypeRole raw -o - "$plist")" = MDImporter
type=$(plutil -extract CFBundleDocumentTypes.0.LSItemContentTypes.0 raw -o - "$plist")
test "$type" = local.scribbler.rust.project
if [ "$#" -gt 0 ]; then
    test "$(plutil -extract UTExportedTypeDeclarations.0.UTTypeIdentifier raw -o - "$app/Contents/Info.plist")" = "$type"
    test "$(plutil -extract UTExportedTypeDeclarations.0.UTTypeTagSpecification.public\\.filename-extension.0 raw -o - "$app/Contents/Info.plist")" = scbr
fi

xcrun clang -fobjc-arc -Wall -Wextra -Werror -mmacosx-version-min=12.0 \
    -framework CoreServices -framework Foundation \
    macos/spotlight/ProjectImporterTests.m -o "$test_dir/test-spotlight"
"$test_dir/test-spotlight" "$importer" "$test_dir"
