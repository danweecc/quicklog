#!/bin/bash
# Build QuickLog for Linux (x86_64) and package it as a .deb and a .tar.gz in dist/.
# Needs: Rust, pkg-config, libgtk-3-dev, libxkbcommon-dev, libwayland-dev, libssl-dev, dpkg-deb.
set -euo pipefail
cd "$(dirname "$0")/../.."
VERSION=${VERSION:-$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)}
TARGET_DIR=${CARGO_TARGET_DIR:-target}
# Keep local paths (home folder, user name) out of the binary's panic messages.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=."
cargo build --release -p quicklog
BIN="$TARGET_DIR/release/quicklog"
mkdir -p dist

# .tar.gz: the program, icon, desktop file and docs.
T="dist/QuickLog-$VERSION-linux-x64"
rm -rf "$T"; mkdir -p "$T"
install -m755 "$BIN" "$T/quicklog"
install -m644 app/assets/quicklog-256.png "$T/quicklog.png"
install -m644 packaging/linux/quicklog.desktop README.md LICENSE "$T/"
install -m644 docs/manual.md "$T/manual.md"
tar --owner=0 --group=0 --numeric-owner -C dist -czf "$T.tar.gz" "$(basename "$T")"
rm -rf "$T"

# .deb
D="dist/deb"
rm -rf "$D"
mkdir -p "$D/DEBIAN" "$D/usr/bin" "$D/usr/share/applications" "$D/usr/share/icons/hicolor/256x256/apps" "$D/usr/share/doc/quicklog"
install -m755 "$BIN" "$D/usr/bin/quicklog"
install -m644 packaging/linux/quicklog.desktop "$D/usr/share/applications/quicklog.desktop"
install -m644 app/assets/quicklog-256.png "$D/usr/share/icons/hicolor/256x256/apps/quicklog.png"
install -m644 README.md docs/manual.md "$D/usr/share/doc/quicklog/"
install -m644 LICENSE "$D/usr/share/doc/quicklog/copyright"
SIZE=$(du -sk "$D/usr" | cut -f1)
cat > "$D/DEBIAN/control" <<CONTROL
Package: quicklog
Version: $VERSION
Section: hamradio
Priority: optional
Architecture: amd64
Depends: libc6, libgtk-3-0 | libgtk-3-0t64, libxkbcommon0, libxkbcommon-x11-0, libgl1, fonts-dejavu-core | fonts-liberation
Installed-Size: $SIZE
Maintainer: QuickLog <noreply@github.com>
Homepage: https://github.com/danweecc/quicklog
Description: Fast single-window amateur radio logbook
 QuickLog is a logbook for amateur radio built around TCI control of
 ExpertSDR radios: logging, CW keyer, CW decoder, SSTV and WeFax receive,
 SSTV send, WSJT-X/JTDX logging, lookups, contests and LoTW/QRZ.com uploads.
CONTROL
dpkg-deb --root-owner-group --build "$D" "dist/quicklog_${VERSION}_amd64.deb"
rm -rf "$D"
ls -la dist
