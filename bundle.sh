#!/bin/sh
# Builds rbb-keystroke.app (a real app bundle, so macOS's Accessibility
# permission is granted to the app itself rather than to your terminal).
set -e
cd "$(dirname "$0")"
cargo build --release
APP=rbb-keystroke.app
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
mkdir -p "$APP/Contents/Resources"
cp target/release/rbb-keystroke "$APP/Contents/MacOS/rbb-keystroke"
cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>rbb-keystroke</string>
  <key>CFBundleDisplayName</key><string>rbb-keystroke</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleIdentifier</key><string>xyz.robboborben.rbb-keystroke</string>
  <key>CFBundleExecutable</key><string>rbb-keystroke</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict></plist>
PLIST
# Sign with your Apple Development certificate when there is one: macOS then keeps the
# Accessibility and Keychain permissions across rebuilds. Otherwise sign ad hoc (permissions
# have to be granted again after each build). SIGN=- forces ad hoc (used for release builds).
IDENTITY=${SIGN:-$(security find-identity -v -p codesigning 2>/dev/null | awk '/Apple Development/ {print $2; exit}')}
codesign --force --sign "${IDENTITY:--}" --identifier xyz.robboborben.rbb-keystroke "$APP"
echo "Built $(pwd)/$APP"
