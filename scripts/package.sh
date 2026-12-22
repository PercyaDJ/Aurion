#!/usr/bin/env bash
# ─────────────────────────────────────────────────────────────
# Build the Raspberry Pi release archive (from a Linux PC or CI):
#   dist/aurion-<version>-rpi-arm64.tar.gz
#
# The binary is statically linked (musl): it runs on every 64-bit
# Raspberry Pi OS (Bullseye, Bookworm, Trixie) without any dependency.
#
# Requirements (Debian/Ubuntu): sudo apt install gcc-aarch64-linux-gnu
# (rustup target is added automatically).
# ─────────────────────────────────────────────────────────────
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET=aarch64-unknown-linux-musl
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
NAME="aurion-${VERSION}-rpi-arm64"
OUT=dist/$NAME

command -v aarch64-linux-gnu-gcc >/dev/null || { echo "Installez gcc-aarch64-linux-gnu"; exit 1; }
rustup target list --installed | grep -qx "$TARGET" || rustup target add "$TARGET"

echo "▶ Compilation $TARGET (release)"
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=aarch64-linux-gnu-gcc \
  cargo build --release --locked --features rpi --target "$TARGET"

# ZWO USB cameras: a small glibc program next to the static binary (the ZWO
# library only exists for glibc), see native/asi/README.md
echo "▶ Programme des caméras USB ZWO"
ASI=target/asi-arm64
mkdir -p "$ASI"
( cd native/asi && sha256sum --check --quiet SHA256SUMS )
aarch64-linux-gnu-gcc -std=c11 -O2 -Wall -Wextra -Werror -D_FORTIFY_SOURCE=2 -fstack-protector-strong \
  -fPIE -pie -Wl,-z,relro,-z,now -s -o "$ASI/aurion-asi" native/asi/aurion-asi.c -ldl
# Raspberry Pi OS Bookworm has glibc 2.36: nothing newer may be required
if aarch64-linux-gnu-objdump -T "$ASI/aurion-asi" | grep -E 'GLIBC_2\.(3[7-9]|[4-9][0-9])'; then
  echo "aurion-asi demande une glibc trop récente"; exit 1
fi

echo "▶ Assemblage de $NAME"
rm -rf "$OUT" && mkdir -p "$OUT/deploy" "$OUT/config" "$OUT/keys" "$OUT/asi"
install -m 0755 "target/$TARGET/release/aurion" "$OUT/aurion"
install -m 0755 scripts/install.sh "$OUT/install.sh"
install -m 0755 scripts/aurion-helper "$OUT/aurion-helper"
install -m 0644 deploy/aurion.service deploy/99-aurion-usb.rules "$OUT/deploy/"
install -m 0644 config/default.json "$OUT/config/"
install -m 0644 keys/*.pub "$OUT/keys/"
install -m 0755 "$ASI/aurion-asi" "$OUT/asi/aurion-asi"
install -m 0644 native/asi/libASICamera2-arm64.so "$OUT/asi/libASICamera2.so"
install -m 0644 native/asi/LICENCE-ZWO.txt "$OUT/asi/"
cat >"$OUT/LISEZMOI.txt" <<TXT
# Aurion $VERSION pour Raspberry Pi (64 bits)

Installation sur un Raspberry Pi OS existant, sans compilation :

    tar xzf $NAME.tar.gz && sudo ./$NAME/install.sh

(ou le paquet : sudo apt install ./aurion_${VERSION}_arm64.deb)

Le plus simple pour une carte SD neuve : l'image aurion-raspios-arm64.img.xz
à copier avec Raspberry Pi Imager (voir docs/GUIDE_DEMARRAGE.md).

À la fin, le nom et le mot de passe du Wi-Fi s'affichent : notez-les.
Mise à jour possible aussi depuis le téléphone : Diagnostics, Mise à jour du
logiciel, fichier "aurion".
TXT
tar -C dist -czf "dist/$NAME.tar.gz" "$NAME"
( cd dist && sha256sum "$NAME.tar.gz" >"$NAME.tar.gz.sha256" )
echo "✅ dist/$NAME.tar.gz"
# Update package installed from the phone (aurion-helper app-update): same
# content, files at the root, fixed name for every version and channel.
tar -C "$OUT" --owner=0 --group=0 -czf dist/aurion-update.tar.gz --exclude=LISEZMOI.txt .
echo "✅ dist/aurion-update.tar.gz"

# ─── Debian package: sudo apt install ./aurion_<version>_arm64.deb ───
if command -v dpkg-deb >/dev/null; then
  DEB="aurion_${VERSION}_arm64"
  PKG="dist/$DEB"
  rm -rf "$PKG" && mkdir -p "$PKG/DEBIAN" "$PKG/usr/lib/aurion"
  cp -a "$OUT/." "$PKG/usr/lib/aurion/"
  rm -f "$PKG/usr/lib/aurion/LISEZMOI.txt"
  cat >"$PKG/DEBIAN/control" <<CTRL
Package: aurion
Version: $VERSION
Architecture: arm64
Maintainer: PercyaDJ <noreply@users.noreply.github.com>
Section: graphics
Priority: optional
Depends: bash, sudo, iw, nftables, rfkill, dosfstools, exfatprogs, curl, util-linux-extra, libusb-1.0-0, libstdc++6
Recommends: rpicam-apps | rpicam-apps-lite, network-manager | hostapd, dnsmasq-base | dnsmasq
Description: Caméra autonome d'aurores boréales pour Raspberry Pi
 Hotspot Wi-Fi, interface web pour smartphone, capture RAW/JPEG de nuit
 avec détection d'aurores, timelapse et récupération des photos.
CTRL
  cat >"$PKG/DEBIAN/postinst" <<'POST'
#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
  # Dependencies are handled by apt: no apt call from the installer
  bash /usr/lib/aurion/install.sh --binary /usr/lib/aurion/aurion --no-packages
fi
POST
  cat >"$PKG/DEBIAN/prerm" <<'PRERM'
#!/bin/sh
set -e
if [ "$1" = "remove" ] || [ "$1" = "purge" ]; then
  bash /usr/lib/aurion/install.sh --uninstall || true
fi
PRERM
  chmod 0755 "$PKG/DEBIAN/postinst" "$PKG/DEBIAN/prerm"
  dpkg-deb --root-owner-group --build "$PKG" "dist/$DEB.deb" >/dev/null
  rm -rf "$PKG"
  ( cd dist && sha256sum "$DEB.deb" >"$DEB.deb.sha256" )
  echo "✅ dist/$DEB.deb"
fi
