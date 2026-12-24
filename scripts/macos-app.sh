#!/bin/sh
# Builds EtchRay.app for macOS: an app you can double-click, keep in Applications and the Dock,
# which opens without a Terminal window.
#
#   sh scripts/macos-app.sh
#   BINARY=target/release/etchray-universal sh scripts/macos-app.sh
#
# The app ends up in target/release/EtchRay.app. Drag it to Applications. When BINARY is set,
# that prebuilt executable is used instead of building the host architecture.
set -e
cd "$(dirname "$0")/.."

if [ -z "${BINARY:-}" ]; then
    cargo build --release -p etchray
    BINARY=target/release/etchray
fi

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
APP=target/release/EtchRay.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BINARY" "$APP/Contents/MacOS/etchray"
cp docs/manual/EtchRay-User-Manual.pdf "$APP/Contents/Resources/EtchRay-User-Manual.pdf"
cp CHANGELOG.md "$APP/Contents/Resources/CHANGELOG.md"

# The icon, at every size macOS asks for.
ICONSET=target/release/EtchRay.iconset
rm -rf "$ICONSET"
mkdir "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" assets/icon.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" assets/icon.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/EtchRay.icns"
rm -rf "$ICONSET"

# NSCameraUsageDescription is required: without it macOS closes the app when it opens a camera.
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>EtchRay</string>
    <key>CFBundleDisplayName</key>
    <string>EtchRay</string>
    <key>CFBundleIdentifier</key>
    <string>org.etchray.EtchRay</string>
    <key>CFBundleExecutable</key>
    <string>etchray</string>
    <key>CFBundleIconFile</key>
    <string>EtchRay</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>LSArchitecturePriority</key>
    <array>
        <string>arm64</string>
        <string>x86_64</string>
    </array>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSCameraUsageDescription</key>
    <string>EtchRay shows the camera picture of the laser bed under your design.</string>
</dict>
</plist>
PLIST

# A local ("ad-hoc") signature, so macOS runs the app and remembers its camera permission.
codesign --force --deep --sign - "$APP"

echo "Built $APP"
echo "The app bundle includes EtchRay-User-Manual.pdf and CHANGELOG.md in Contents/Resources."
echo "Drag it to Applications, or run: open \"$APP\""
