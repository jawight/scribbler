#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
# Set SCRIBBLER_RELEASE_SOURCE at build time to a Scribbler HTTPS JSON release feed.
# Example response: {"history_url":"https://example.com/history","releases":[{"version":"0.1.0"}]}
# Releases may include a notes string and a compatible boolean (defaults to true).
profile=debug
for argument do
    case "$argument" in
        --release|-r) profile=release ;;
    esac
done
cargo build --locked --bin scribbler "$@"
app="${SCRIBBLER_APP_PATH:-$PWD/.build/Scribbler Rust.app}"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$CARGO_TARGET_DIR/$profile/scribbler" "$app/Contents/MacOS/Scribbler"
install -m 644 macos/automation/Scribbler.sdef "$app/Contents/Resources/Scribbler.sdef"
install -m 644 resources/help/Tutorial.txt "$app/Contents/Resources/Tutorial.txt"
install -m 644 resources/fonts/NotoEmoji-OFL.txt "$app/Contents/Resources/NotoEmoji-OFL.txt"
install -m 644 resources/icons/lucide/LICENSE.txt "$app/Contents/Resources/Lucide-LICENSE.txt"
install -m 644 resources/icons/Scribbler.icns "$app/Contents/Resources/Scribbler.icns"
resources="$app/Contents/Resources"
install -m 644 LICENSE-MIT LICENSE-APACHE NOTICE "$resources/"
mkdir -p "$resources/licenses/egui-default-fonts"
install -m 644 licenses/egui-default-fonts/*.txt "$resources/licenses/egui-default-fonts/"
for crate in eframe egui epaint unicode-bidi; do
    destination="$resources/licenses/vendor/$crate"
    mkdir -p "$destination"
    install -m 644 "vendor/$crate/LICENSE-MIT" "vendor/$crate/LICENSE-APACHE" "$destination/"
done
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>Scribbler</string>
    <key>CFBundleIconFile</key>
    <string>Scribbler.icns</string>
    <key>CFBundleIdentifier</key>
    <string>local.scribbler.rust</string>
    <key>CFBundleName</key>
    <string>Scribbler Rust</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSAppTransportSecurity</key>
    <dict>
        <key>NSAllowsArbitraryLoadsInWebContent</key>
        <true/>
    </dict>
    <key>NSAppleScriptEnabled</key>
    <true/>
    <key>OSAScriptingDefinition</key>
    <string>Scribbler.sdef</string>
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key>
            <string>local.scribbler.rust.proof</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>CFBundleURLSchemes</key>
            <array><string>scribbler-rust</string></array>
        </dict>
    </array>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Scribbler Rust Project</string>
            <key>CFBundleTypeRole</key>
            <string>Editor</string>
            <key>LSHandlerRank</key>
            <string>Owner</string>
            <key>LSItemContentTypes</key>
            <array><string>local.scribbler.rust.project</string></array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Scrivener Project</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>CFBundleTypeExtensions</key>
            <array><string>scriv</string></array>
            <key>LSTypeIsPackage</key>
            <true/>
        </dict>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Scrivener Project Manifest</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>CFBundleTypeExtensions</key>
            <array><string>scrivx</string></array>
        </dict>
    </array>
    <key>UTExportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key>
            <string>local.scribbler.rust.project</string>
            <key>UTTypeDescription</key>
            <string>Scribbler Rust Project</string>
            <key>UTTypeConformsTo</key>
            <array><string>public.data</string></array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key>
                <array><string>scbr</string></array>
            </dict>
        </dict>
    </array>
    <key>NSServices</key>
    <array>
        <dict>
            <key>NSMenuItem</key>
            <dict><key>default</key><string>Scribbler: Create Clipping</string></dict>
            <key>NSMessage</key><string>captureSelection</string>
            <key>NSPortName</key><string>Scribbler Rust</string>
            <key>NSUserData</key><string>create:formatted</string>
            <key>NSSendTypes</key><array><string>public.rtf</string><string>public.utf8-plain-text</string></array>
            <key>NSRequiredContext</key><dict/>
        </dict>
        <dict>
            <key>NSMenuItem</key>
            <dict><key>default</key><string>Scribbler: Create Clipping (Plain Text)</string></dict>
            <key>NSMessage</key><string>captureSelection</string>
            <key>NSPortName</key><string>Scribbler Rust</string>
            <key>NSUserData</key><string>create:plain</string>
            <key>NSSendTypes</key><array><string>public.utf8-plain-text</string></array>
            <key>NSRequiredContext</key><dict/>
        </dict>
        <dict>
            <key>NSMenuItem</key>
            <dict><key>default</key><string>Scribbler: Append to Document</string></dict>
            <key>NSMessage</key><string>captureSelection</string>
            <key>NSPortName</key><string>Scribbler Rust</string>
            <key>NSUserData</key><string>append:formatted</string>
            <key>NSSendTypes</key><array><string>public.rtf</string><string>public.utf8-plain-text</string></array>
            <key>NSRequiredContext</key><dict/>
        </dict>
        <dict>
            <key>NSMenuItem</key>
            <dict><key>default</key><string>Scribbler: Append to Document (Plain Text)</string></dict>
            <key>NSMessage</key><string>captureSelection</string>
            <key>NSPortName</key><string>Scribbler Rust</string>
            <key>NSUserData</key><string>append:plain</string>
            <key>NSSendTypes</key><array><string>public.utf8-plain-text</string></array>
            <key>NSRequiredContext</key><dict/>
        </dict>
        <dict>
            <key>NSMenuItem</key>
            <dict><key>default</key><string>Scribbler: Append to Document Notes</string></dict>
            <key>NSMessage</key><string>captureSelection</string>
            <key>NSPortName</key><string>Scribbler Rust</string>
            <key>NSUserData</key><string>notes:formatted</string>
            <key>NSSendTypes</key><array><string>public.utf8-plain-text</string></array>
            <key>NSRequiredContext</key><dict/>
        </dict>
        <dict>
            <key>NSMenuItem</key>
            <dict><key>default</key><string>Scribbler: Append to Document Notes (Plain Text)</string></dict>
            <key>NSMessage</key><string>captureSelection</string>
            <key>NSPortName</key><string>Scribbler Rust</string>
            <key>NSUserData</key><string>notes:plain</string>
            <key>NSSendTypes</key><array><string>public.utf8-plain-text</string></array>
            <key>NSRequiredContext</key><dict/>
        </dict>
    </array>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundleVersion</key>
    <string>1</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
sh scripts/build-rust-quicklook.sh "$app"
sh scripts/build-rust-spotlight.sh "$app"
codesign --force --sign - "$app"
codesign --verify "$app"
printf '%s\n' "$app"
