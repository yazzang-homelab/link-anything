#!/usr/bin/env sh
# Builds a Debian/Ubuntu package from a compiled binary.
# Usage: build-deb.sh <binary> <version> <output.deb>
set -eu

[ "$#" -eq 3 ] || { echo "usage: $0 <binary> <version> <output.deb>" >&2; exit 1; }
BINARY=$1 VERSION=$2 OUTPUT=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ARCH=$(dpkg --print-architecture)

PKG=$(mktemp -d)
trap 'rm -rf "$PKG"' EXIT
chmod 0755 "$PKG"

install -D -m 0755 "$BINARY" "$PKG/usr/bin/link-anything"
install -D -m 0644 "$HERE/link-anything.desktop" "$PKG/usr/share/applications/link-anything.desktop"
install -D -m 0644 "$HERE/link-anything.svg" \
  "$PKG/usr/share/icons/hicolor/scalable/apps/link-anything.svg"
install -D -m 0644 "$HERE/60-link-anything.rules" "$PKG/usr/lib/udev/rules.d/60-link-anything.rules"
install -D -m 0644 "$HERE/../systemd/link-anything.service" \
  "$PKG/usr/lib/systemd/user/link-anything.service"

# The newest glibc symbol the binary uses is the oldest glibc it runs with.
GLIBC=$(objdump -T "$BINARY" | grep -oE 'GLIBC_[0-9.]+' | sort -uV | tail -n 1)

mkdir -m 0755 "$PKG/DEBIAN"
cat > "$PKG/DEBIAN/control" <<EOF
Package: link-anything
Version: $VERSION
Section: net
Priority: optional
Architecture: $ARCH
Maintainer: link-anything contributors <noreply@github.com>
Homepage: https://github.com/yazzang-homelab/link-anything
Depends: libc6 (>= ${GLIBC#GLIBC_}), libgcc-s1, libstdc++6
Recommends: ffmpeg, libpipewire-0.3-0t64 | libpipewire-0.3-0, pipewire-bin | pulseaudio-utils, xdg-desktop-portal, wl-clipboard
Description: remote desktop, file explorer and media streaming
 Use this computer from a phone, tablet or another computer, and the other way round.
 The host serves its own web app, so the other side needs nothing but a browser.
EOF

# Gives access to /dev/uinput right away instead of after the next start.
cat > "$PKG/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = configure ] && [ -d /run/udev ]; then
  modprobe uinput 2>/dev/null || true
  udevadm control --reload-rules || true
  udevadm trigger --name-match=uinput || true
fi
EOF
chmod 0755 "$PKG/DEBIAN/postinst"

dpkg-deb --build --root-owner-group "$PKG" "$OUTPUT"
