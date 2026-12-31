#!/bin/sh
set -eu

app=${1:?App bundle path required}
assets="$(dirname "$0")/../macos"
build_extension() {
    kind=$1
    name=$2
    source=$3
    framework=$4
    shift 4
    extension="$app/Contents/PlugIns/$name.appex"
    mkdir -p "$extension/Contents/MacOS"
    install -m 644 "$assets/$kind/Info.plist" "$extension/Contents/Info.plist"
    xcrun clang -fobjc-arc -fapplication-extension -Wall -Wextra -Werror \
        -framework "$framework" "$@" \
        -Wl,-e,_NSExtensionMain -Wl,-application_extension \
        -o "$extension/Contents/MacOS/$name" "$assets/$kind/$source" "$assets/quicklook/ProjectReader.m"
    codesign --force --sign - --entitlements "$assets/quicklook/Entitlements.plist" "$extension"
    codesign --verify --strict "$extension"
}

build_extension thumbnail ScribblerThumbnail ThumbnailProvider.m QuickLookThumbnailing -framework AppKit
build_extension preview ScribblerPreview PreviewProvider.m QuickLookUI -framework UniformTypeIdentifiers
