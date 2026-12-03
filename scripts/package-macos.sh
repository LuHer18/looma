#!/usr/bin/env bash
# Build looma.app (universal: Apple Silicon + Intel) and a .dmg to share it.
#
#   scripts/package-macos.sh            → build/looma.app, build/looma-<version>.dmg
#
# By default the app is ad-hoc signed, which is enough to run it and to share
# it (the other Mac shows a one-time "unidentified developer" prompt). But an
# ad-hoc signature is pinned to the binary's hash, so macOS treats every new
# build as a different app and asks for Screen Recording again.
#
# To keep the permission across updates, sign with a stable identity:
#   LOOMA_SIGN_IDENTITY="looma Self-Signed"   a self-signed code signing cert
#                                             created in Keychain Access
#   LOOMA_SIGN_IDENTITY="Developer ID Application: …"   (then notarize the .dmg)
set -euo pipefail

cd "$(dirname "$0")/.."
BUNDLE_ID="io.github.luher18.looma" # keep in sync with src/login.rs
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT="build"
APP="$OUT/looma.app"

echo "==> looma $VERSION"
rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin

rm -rf "$APP" "$OUT/looma.iconset"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

echo "==> universal binary"
lipo -create \
    target/aarch64-apple-darwin/release/looma \
    target/x86_64-apple-darwin/release/looma \
    -output "$APP/Contents/MacOS/looma"

echo "==> icon"
swift assets/make_icons.swift --iconset "$OUT/looma.iconset" >/dev/null
iconutil -c icns "$OUT/looma.iconset" -o "$APP/Contents/Resources/looma.icns"
rm -rf "$OUT/looma.iconset"

cat >"$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>looma</string>
    <key>CFBundleDisplayName</key>
    <string>looma</string>
    <key>CFBundleIdentifier</key>
    <string>$BUNDLE_ID</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleExecutable</key>
    <string>looma</string>
    <key>CFBundleIconFile</key>
    <string>looma</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <!-- Menu bar app: no Dock icon, no app menu. -->
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSScreenCaptureUsageDescription</key>
    <string>looma captures your screen when you take a screenshot.</string>
</dict>
</plist>
EOF

echo "==> sign"
IDENTITY="${LOOMA_SIGN_IDENTITY:--}"
case "$IDENTITY" in
"Developer ID"*)
    codesign --force --options runtime --timestamp --sign "$IDENTITY" --identifier "$BUNDLE_ID" "$APP"
    ;;
*)
    # Ad-hoc ("-") or a local self-signed certificate.
    codesign --force --sign "$IDENTITY" --identifier "$BUNDLE_ID" "$APP"
    ;;
esac
codesign -d -r- "$APP" 2>&1 | sed -n 's/^designated => /    designated requirement: /p'
codesign --verify --strict "$APP"

echo "==> dmg"
DMG="$OUT/looma-$VERSION.dmg"
STAGE="$(mktemp -d)"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -quiet -volname "looma $VERSION" -srcfolder "$STAGE" -format UDZO "$DMG"
rm -rf "$STAGE"

echo "==> done"
echo "    $APP ($(lipo -archs "$APP/Contents/MacOS/looma"))"
echo "    $DMG ($(du -h "$DMG" | cut -f1))"
