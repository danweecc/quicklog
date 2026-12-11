#!/bin/bash
# Build QuickLog for macOS and wrap it in ~/Applications/QuickLog.app, so it runs as a
# normal Mac app (own Dock icon, Cmd-Tab, normal window stacking) instead of a bare binary.
# The build goes to ~/Library/Caches/quicklog-target, outside Dropbox, so it doesn't clash
# with the Windows build.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="$HOME/Library/Caches/quicklog-target"
cargo build --release -p quicklog

APP="$HOME/Applications/QuickLog.app"
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
COMMIT=$(git rev-parse --short=8 HEAD 2>/dev/null || echo unknown)
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$CARGO_TARGET_DIR/release/quicklog" "$APP/Contents/MacOS/quicklog"
# App icon for Finder and the Dock, made from the shared 1024px PNG.
ICONSET="$CARGO_TARGET_DIR/QuickLog.iconset"
rm -rf "$ICONSET"; mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s app/assets/quicklog.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) app/assets/quicklog.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/QuickLog.icns"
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
# Ad-hoc sign so macOS treats the bundle as one app (keeps its permissions across rebuilds of the same path).
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
# Re-register with LaunchServices so Finder and other apps' file pickers see the rebuilt
# bundle as an application, not a plain folder.
touch "$APP"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP" || true
# Launcher script for tools whose picker only takes .sh files (ExpertSDR3 companion apps).
# It runs as long as QuickLog does; when it is stopped (ExpertSDR3 closing its companions),
# QuickLog is asked to quit normally, so settings and the log are saved.
cat > "$HOME/Applications/QuickLog.sh" <<'SH'
#!/bin/bash
APP="$HOME/Applications/QuickLog.app"
quit_app() {
  osascript -e 'if application id "local.quicklog" is running then tell application id "local.quicklog" to quit' >/dev/null 2>&1
}
me=$$
# Watchdog in its own session, so it outlives a SIGKILL of this script (or its process group)
# and still quits QuickLog once this script is gone.
perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV' /bin/bash -c '
  trap "" HUP INT TERM
  while kill -0 '"$me"' 2>/dev/null; do sleep 1; done
  osascript -e "if application id \"local.quicklog\" is running then tell application id \"local.quicklog\" to quit" >/dev/null 2>&1
' </dev/null >/dev/null 2>&1 &
trap 'quit_app; exit 0' HUP INT TERM
# QUICKLOG_DATA (a test data folder) is passed on when set.
open -W ${QUICKLOG_DATA:+--env QUICKLOG_DATA="$QUICKLOG_DATA"} -a "$APP" &
wait $!
SH
chmod 755 "$HOME/Applications/QuickLog.sh"
echo "Built $APP"
