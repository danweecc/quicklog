#!/bin/bash
# Build a universal (Apple silicon + Intel) QuickLog.app and wrap it in a .dmg in dist/.
# Needs: Rust with the aarch64-apple-darwin and x86_64-apple-darwin targets, Xcode command line tools.
# The app is ad-hoc signed only (not notarized): users open it the first time with right-click > Open.
set -euo pipefail
cd "$(dirname "$0")/../.."
VERSION=${VERSION:-$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)}
COMMIT=$(git rev-parse --short=8 HEAD 2>/dev/null || echo "${QUICKLOG_GIT_COMMIT:-unknown}")
TARGET_DIR=${CARGO_TARGET_DIR:-target}
# Keep local paths (home folder, user name) out of the binary's panic messages.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=."
export MACOSX_DEPLOYMENT_TARGET=11.0

for t in aarch64-apple-darwin x86_64-apple-darwin; do
  rustup target add "$t" >/dev/null 2>&1 || true
  cargo build --release -p quicklog --target "$t"
done

OUT=dist; mkdir -p "$OUT"
STAGE="$OUT/dmg"; rm -rf "$STAGE"; mkdir -p "$STAGE"
APP="$STAGE/QuickLog.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/quicklog" \
  "$TARGET_DIR/aarch64-apple-darwin/release/quicklog" \
  "$TARGET_DIR/x86_64-apple-darwin/release/quicklog"

ICONSET="$OUT/QuickLog.iconset"; rm -rf "$ICONSET"; mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s app/assets/quicklog.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) app/assets/quicklog.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/QuickLog.icns"
rm -rf "$ICONSET"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleName</key><string>QuickLog</string>
  <key>CFBundleDisplayName</key><string>QuickLog</string>
  <key>CFBundleIdentifier</key><string>local.quicklog</string>
  <key>CFBundleExecutable</key><string>quicklog</string>
  <key>CFBundleIconFile</key><string>QuickLog</string>
  <key>CFBundleSignature</key><string>????</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$COMMIT</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>QuickLog listens for WSJT-X/JTDX on the local network.</string>
</dict>
</plist>
PLIST
printf 'APPL????' > "$APP/Contents/PkgInfo"
chmod 755 "$APP/Contents/MacOS/quicklog"
codesign --force --deep --sign - "$APP"

ln -s /Applications "$STAGE/Applications"
cp README.md "$STAGE/README.md"
DMG="$OUT/QuickLog-$VERSION-macos-universal.dmg"
rm -f "$DMG"
hdiutil create -volname "QuickLog $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
rm -rf "$STAGE"
echo "Built $DMG"
