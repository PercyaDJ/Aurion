#!/usr/bin/env bash
# ─────────────────────────────────────────────────────────────
# Fabrique l'image carte SD « prête à brancher » :
#   Raspberry Pi OS Lite 64 bits + Aurion installé au premier démarrage.
#
#   sudo scripts/build-image.sh <dossier_archive> <sortie.img.xz> [--base <raspios.img[.xz]>] [--no-apt]
#
# <dossier_archive> : dist/aurion-<version>-rpi-arm64 (scripts/package.sh)
# --base   : image Raspberry Pi OS déjà téléchargée (sinon : dernière version Lite arm64)
# --no-apt : ne pas installer de paquets dans l'image (tests sans émulation ARM)
#
# Utilisé par la CI (release.yml). Nécessite : root, losetup, parted,
# e2fsck/resize2fs, partx, mtools, xz, et pour l'étape apt :
# qemu-user-static + binfmt. La partition FAT de démarrage est écrite avec
# mtools, sans être montée.
# ─────────────────────────────────────────────────────────────
set -euo pipefail

PKG="${1:-}"; OUT="${2:-}"; shift 2 || true
BASE=""; APT=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    --base) BASE="$2"; shift 2 ;;
    --no-apt) APT=0; shift ;;
    *) echo "Option inconnue : $1"; exit 1 ;;
  esac
done
[[ $EUID -eq 0 ]] || { echo "À lancer en root"; exit 1; }
[[ -x "$PKG/aurion" && -f "$PKG/install.sh" ]] || { echo "Dossier d'archive invalide : $PKG"; exit 1; }
[[ -n "$OUT" ]] || { echo "Usage : $0 <dossier_archive> <sortie.img.xz>"; exit 1; }
HERE="$(cd "$(dirname "$0")/.." && pwd)"

WORK=$(mktemp -d)
ROOT="$WORK/root"
LOOPS=()
cleanup() {
  set +e
  for m in "$ROOT/boot/firmware" "$ROOT/boot" "$ROOT/dev/pts" "$ROOT/dev" "$ROOT/proc" "$ROOT/sys" "$ROOT"; do
    mountpoint -q "$m" && umount -l "$m"
  done
  for l in "${LOOPS[@]}"; do losetup -d "$l" 2>/dev/null; done
  rm -rf "$WORK"
}
trap cleanup EXIT

# Attach partition N of an image to a loop device by its offset (works
# without udev, e.g. in containers and CI runners).
attach_part() {
  local img="$1" n="$2" start sectors dev
  read -r start sectors < <(partx -g -o START,SECTORS -n "$n" "$img")
  dev=$(losetup -f --show --offset $((start * 512)) --sizelimit $((sectors * 512)) "$img")
  LOOPS+=("$dev")
  echo "$dev"
}

detach_all() {
  local l
  for l in "${LOOPS[@]}"; do losetup -d "$l" 2>/dev/null || true; done
  LOOPS=()
}

# ─── 1. Base image ───────────────────────────────────────────
# Pinned and checked: every build of a version starts from the same system,
# and a corrupted or substituted download stops the build. Security updates
# are still applied below (full-upgrade). Moving to a newer Raspberry Pi OS:
# take the address raspios_lite_arm64_latest redirects to and the SHA-256 of
# its .sha256 file, update both lines, then build and test the image.
BASE_URL=https://downloads.raspberrypi.com/raspios_lite_arm64/images/raspios_lite_arm64-2026-09-15/2026-09-15-raspios-trixie-arm64-lite.img.xz
BASE_SHA256=cdf4f3bfac35ae947b46e4e767f935453810549779ac3290e05a6754aee627e5
if [[ -z "$BASE" ]]; then
  echo "▶ Téléchargement de Raspberry Pi OS Lite (64 bits), version du ${BASE_URL##*/}"
  curl -fL --retry 3 -o "$WORK/base.img.xz" "$BASE_URL"
  echo "$BASE_SHA256  $WORK/base.img.xz" | sha256sum -c --quiet \
    || { echo "Empreinte de l'image de base différente de celle attendue : fabrication arrêtée"; exit 1; }
  BASE="$WORK/base.img.xz"
fi
IMG="$WORK/aurion.img"
case "$BASE" in
  *.xz) xz -dc "$BASE" >"$IMG" ;;
  *) cp "$BASE" "$IMG" ;;
esac

# ─── 2. Room for the packages ────────────────────────────────
echo "▶ Agrandissement de la partition système"
truncate -s +1536M "$IMG"
parted -s "$IMG" resizepart 2 100%
P1=$(attach_part "$IMG" 1)
P2=$(attach_part "$IMG" 2)
e2fsck -fy "$P2" >/dev/null || true
resize2fs "$P2" >/dev/null

mkdir -p "$ROOT"
mount "$P2" "$ROOT"

# Write a file into the FAT boot partition (no mount needed)
boot_write() {
  mcopy -o -i "$P1" "$1" "::/$2"
}

# ─── 3. Packages (inside the image, ARM emulation) ───────────
if [[ $APT -eq 1 ]]; then
  echo "▶ Installation des paquets dans l'image"
  mount -t proc proc "$ROOT/proc"
  mount -t sysfs sys "$ROOT/sys"
  mount --bind /dev "$ROOT/dev"
  mount --bind /dev/pts "$ROOT/dev/pts"
  # The boot partition, where it is on the Pi: a kernel or firmware update then
  # reaches the files the Pi really boots (before 1.13.6 they stayed on the root
  # filesystem, hidden under this mount point, and the Pi kept the base kernel).
  install -d "$ROOT/boot/firmware"
  mount -t vfat "$P1" "$ROOT/boot/firmware"
  cp /etc/resolv.conf "$ROOT/etc/resolv.conf.aurion"
  mv "$ROOT/etc/resolv.conf" "$ROOT/etc/resolv.conf.orig" 2>/dev/null || true
  cp "$ROOT/etc/resolv.conf.aurion" "$ROOT/etc/resolv.conf"
  chroot "$ROOT" /bin/bash -c '
    set -e
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends iw nftables rfkill dosfstools exfatprogs dnsmasq-base curl util-linux-extra libusb-1.0-0 \
      xz-utils
    command -v rpicam-still >/dev/null || apt-get install -y --no-install-recommends rpicam-apps-lite || apt-get install -y --no-install-recommends rpicam-apps
    # Security fixes published since the Raspberry Pi OS image
    apt-get -y -o Dpkg::Options::=--force-confold full-upgrade
    # Smaller attack surface: nothing an offline camera uses. Remote access
    # (rpi-connect), cloud-init (Imager seed, unused: userconf.txt is read by
    # userconfig.service), compilers, debugger, Bluetooth (disabled), SMB, archivers.
    # Also: kernel headers and their compiler (no module is ever built here),
    # firmware of Wi-Fi chips a Pi does not have (the Pi uses brcm80211), PPP,
    # rpi-update (untested firmware), pastebinit (uploads text), rich/pygments.
    # Also (1.11.3): Python package tools, debugging and diagnostic tools
    # (strace, htop, v4l-utils, wireless-tools), NetworkManager translations,
    # man-db (manuals are removed below) and ntfs-3g (NTFS keys go through the
    # kernel ntfs3 driver). avahi stays: aurion.local is used for maintenance.
    # Also (1.13.2): libsasl2-modules, SASL plugins (DIGEST-MD5 and others), only
    # recommended by libsasl2-2 (kept for libldap2): unfixed heap overflow in the
    # DIGEST-MD5 client (CVE-2026-107161), never used on a camera.
    # Also (1.13.3): udisks2 and the libblockdev libraries it alone pulls in (unfixed
    # CVE-2026-111581): desktop disk management; Aurion mounts its USB key with its own
    # udev rule and systemd-mount.
    # Also (1.20.2): libcryptsetup12 (unfixed CVE-2026-154191 to 154198, crafted LUKS
    # headers): no package of the image depends on it, Aurion never opens an encrypted
    # volume. less (unfixed CVE-2026-145754, escape sequences): pager for a person at a
    # terminal, no package of the image depends on it.
    unused=$(dpkg-query -W -f="\${Package} \${db:Status-Status}\n" rpi-connect-lite cloud-init mkvtoolnix gdb \
      cifs-utils bluez p7zip-full 7zip build-essential g++ g++-14 gcc gcc-14 dpkg-dev ssh-import-id \
      linux-headers-rpi-2712 linux-headers-rpi-v8 firmware-atheros firmware-mediatek firmware-realtek \
      firmware-libertas ppp rpi-update pastebinit python3-rich wget xdg-user-dirs bash-completion \
      python3-venv python3-pip-whl python3-setuptools-whl strace htop v4l-utils wireless-tools \
      network-manager-l10n man-db ntfs-3g libsasl2-modules udisks2 libcryptsetup12 less 2>/dev/null \
      | awk "\$2 == \"installed\" {print \$1}")
    # Versioned kernel headers are protected from autoremove (APT::NeverAutoRemove):
    # name them, and the compiler they pull, explicitly.
    unused="$unused $(dpkg-query -W -f="\${Package} \${db:Status-Status}\n" "linux-headers-*" "linux-kbuild-*" \
      gcc-14-for-host cpp-14-for-host gcc-14-aarch64-linux-gnu cpp-14-aarch64-linux-gnu 2>/dev/null \
      | awk "\$2 == \"installed\" {print \$1}")"
    # shellcheck disable=SC2086
    [ -z "${unused// /}" ] || apt-get purge -y --auto-remove $unused
    if dpkg-query -W -f="\${Package} \${db:Status-Status}\n" "linux-headers-*" gcc-14-for-host 2>/dev/null | grep -q " installed$"; then
      echo "En-têtes du noyau ou compilateur encore présents"; exit 1
    fi
    if compgen -G "/usr/lib/*/sasl2/libdigestmd5*" >/dev/null; then
      echo "Module SASL DIGEST-MD5 encore présent (CVE-2026-107161)"; exit 1
    fi
    if dpkg-query -W -f="\${db:Status-Status}\n" udisks2 libblockdev3 2>/dev/null | grep -qx installed; then
      echo "udisks2 ou libblockdev encore présents (CVE-2026-111581)"; exit 1
    fi
    if dpkg-query -W -f="\${db:Status-Status}\n" libcryptsetup12 less 2>/dev/null | grep -qx installed; then
      echo "libcryptsetup12 ou less encore présents (CVE-2026-154191 à 154198, CVE-2026-145754)"; exit 1
    fi
    # Kernels replaced by a newer one: never booted (the boot partition holds the
    # newest), only scanned. Then the boot partition must hold exactly the kernel
    # installed, with its modules: otherwise the Pi would boot without Wi-Fi.
    for f in v8 2712; do
      cur=$(dpkg-query -W -f="\${Depends}" "linux-image-rpi-$f" | grep -o "linux-image-[0-9][^ ,]*-rpi-$f" | head -n1)
      cur=${cur#linux-image-}
      [ -n "$cur" ] || { echo "Noyau rpi-$f introuvable"; exit 1; }
      old=$(dpkg-query -W -f="\${Package} \${db:Status-Status}\n" "linux-*-rpi-$f" 2>/dev/null | grep " installed$" \
        | cut -d" " -f1 | grep -E "^linux-[a-z]+-[0-9]" | grep -v -- "-$cur\$" || true)
      # shellcheck disable=SC2086
      [ -z "$old" ] || apt-get purge -y $old
      k=/boot/firmware/kernel8.img; [ "$f" = 2712 ] && k=/boot/firmware/kernel_2712.img
      { grep -aqF "$cur" "$k" || zcat "$k" 2>/dev/null | grep -aqF "$cur"; } \
        || { echo "$k ne contient pas le noyau installé $cur"; exit 1; }
      [ -d "/lib/modules/$cur" ] || { echo "Modules du noyau $cur absents"; exit 1; }
    done
    if ls /lib/modules | grep -qv -e "-rpi-v8$" -e "-rpi-2712$" || [ "$(ls /lib/modules | wc -l)" -ne 2 ]; then
      echo "Modules de noyau en trop : $(ls /lib/modules | tr "\n" " ")"; exit 1
    fi
    # What boots the Pi and its Wi-Fi must still be there
    for p in raspi-firmware firmware-brcm80211 linux-image-rpi-2712 linux-image-rpi-v8 network-manager rpi-eeprom \
             netplan.io xz-utils; do
      dpkg-query -W -f="\${db:Status-Status}" "$p" 2>/dev/null | grep -qx installed \
        || { echo "Paquet indispensable retiré : $p"; exit 1; }
    done
    # Lowest version carrying the security fixes (Lysbor plans): an older one means
    # the Debian security archive was not reached during the upgrade.
    # openssl: binary packages of the source package Lysbor reports (DSA-6682-1, 13 CVE fixed in
    # 3.5.10-1~deb13u1, trixie-security). It outranks the Raspberry Pi archive build 3.5.9-1~deb13u1+rpt1,
    # so the full-upgrade above installs it; a newer +rpt rebuild of 3.5.10 or later also passes.
    # shadow: login.defs and passwd (DSA-6714-1, CVE-2026-150246 fixed in 1:4.17.5-0+deb13u1).
    # sudo: DSA-6727-1, CVE-2026-149763, CVE-2026-150135, CVE-2026-155025 and CVE-2026-155918
    # fixed in 1.9.16p2-3+deb13u8 (trixie-security).
    # dbus: binary packages of the source package Lysbor reports (DSA-6692-1, 6 CVE fixed in
    # 1.16.6-0+deb13u1, trixie-security); only those installed are checked.
    for pv in "rsync 3.5.0+ds1-0+deb13u2" "libssl3t64 3.5.10-1~deb13u1" "openssl 3.5.10-1~deb13u1" \
              "openssl-provider-legacy 3.5.10-1~deb13u1" "libpng16-16t64 1.6.48-1+deb13u6" \
              "curl 8.14.1-2+deb13u7" "libcurl4t64 8.14.1-2+deb13u7" "libcurl3t64-gnutls 8.14.1-2+deb13u7" \
              "libbrotli1 1.1.0-2+deb13u1" "libexpat1 2.9.0-1~deb13u1" \
              "vim-tiny 2:9.1.1230-2+deb13u1" "vim-common 2:9.1.1230-2+deb13u1" \
              "apt 3.0.4" "apt-utils 3.0.4" "libapt-pkg7.0 3.0.4" "zlib1g 1:1.3.dfsg+really1.3.1-1+deb13u1" \
              "libkrb5-3 1.21.3-5+deb13u2" "libgssapi-krb5-2 1.21.3-5+deb13u2" "libk5crypto3 1.21.3-5+deb13u2" "libkrb5support0 1.21.3-5+deb13u2" \
              "sudo 1.9.16p2-3+deb13u8" "parted 3.6-5+deb13u1" "libparted2t64 3.6-5+deb13u1" "libnghttp2-14 1.64.0-1.1+deb13u2" \
              "dbus 1.16.6-0+deb13u1" "dbus-bin 1.16.6-0+deb13u1" "dbus-daemon 1.16.6-0+deb13u1" \
              "dbus-session-bus-common 1.16.6-0+deb13u1" "dbus-system-bus-common 1.16.6-0+deb13u1" \
              "dbus-user-session 1.16.6-0+deb13u1" "libdbus-1-3 1.16.6-0+deb13u1" \
              "login.defs 1:4.17.5-0+deb13u1" "passwd 1:4.17.5-0+deb13u1"; do
      p=${pv% *}; min=${pv#* }
      v=$(dpkg-query -W -f="\${db:Status-Status} \${Version}" "$p" 2>/dev/null || true)
      case "$v" in
        "installed "*) dpkg --compare-versions "${v#installed }" ge "$min" \
          || { echo "Correctif de sécurité absent : $p ${v#installed } (minimum $min)"; exit 1; } ;;
      esac
    done
    # Documentation, manuals and translations: never read on a camera.
    # Licences (copyright files) stay. dpkg skips these paths for later updates too.
    cat >/etc/dpkg/dpkg.cfg.d/aurion-minimal <<CFG
path-exclude=/usr/share/doc/*
path-include=/usr/share/doc/*/copyright
path-exclude=/usr/share/man/*
path-exclude=/usr/share/info/*
path-exclude=/usr/share/locale/*
path-include=/usr/share/locale/locale.alias
CFG
    find /usr/share/doc -mindepth 1 ! -name copyright ! -type d -delete
    find /usr/share/doc -mindepth 1 -type d -empty -delete
    rm -rf /usr/share/man/* /usr/share/info/*
    find /usr/share/locale -mindepth 1 -maxdepth 1 ! -name locale.alias -exec rm -rf {} +
    # Everything Aurion calls must still be there
    for c in nmcli iw nft rfkill mkfs.exfat wipefs sfdisk blkid findmnt hwclock timedatectl udevadm \
             ip curl sudo rpicam-still vcgencmd dnsmasq openssl tar; do
      command -v "$c" >/dev/null || { echo "Outil manquant après nettoyage : $c"; exit 1; }
    done
    apt-get clean
    rm -rf /var/lib/apt/lists/*
  '
  rm -f "$ROOT/etc/resolv.conf" "$ROOT/etc/resolv.conf.aurion"
  mv "$ROOT/etc/resolv.conf.orig" "$ROOT/etc/resolv.conf" 2>/dev/null || true
  umount "$ROOT/boot/firmware" "$ROOT/dev/pts" "$ROOT/dev" "$ROOT/proc" "$ROOT/sys"
fi

# ─── 4. Aurion + first boot installation ─────────────────────
echo "▶ Copie d'Aurion"
install -d "$ROOT/usr/lib/aurion"
cp -a "$PKG/." "$ROOT/usr/lib/aurion/"
install -m 0755 "$HERE/deploy/aurion-firstboot.sh" "$ROOT/usr/lib/aurion/aurion-firstboot.sh"
touch "$ROOT/usr/lib/aurion/firstboot-pending"
install -m 0644 "$HERE/deploy/aurion-firstboot.service" "$ROOT/etc/systemd/system/aurion-firstboot.service"
install -d "$ROOT/etc/systemd/system/multi-user.target.wants"
ln -sf /etc/systemd/system/aurion-firstboot.service "$ROOT/etc/systemd/system/multi-user.target.wants/aurion-firstboot.service"

# Name on the network: http://aurion.local answers on any Wi-Fi (the camera's
# own, the phone hotspot, the home Wi-Fi), announced by avahi (mDNS). The
# base image calls itself "raspberrypi".
echo aurion >"$ROOT/etc/hostname"
if grep -q '^127\.0\.1\.1' "$ROOT/etc/hosts"; then
  sed -i 's/^127\.0\.1\.1.*/127.0.1.1\taurion/' "$ROOT/etc/hosts"
else
  printf '127.0.1.1\taurion\n' >>"$ROOT/etc/hosts"
fi
# Also listed as a web page by the "Bonjour" / network discovery apps
install -d "$ROOT/etc/avahi/services"
cat >"$ROOT/etc/avahi/services/aurion.service" <<'XML'
<?xml version="1.0" standalone='no'?>
<!DOCTYPE service-group SYSTEM "avahi-service.dtd">
<service-group>
  <name>Aurion</name>
  <service>
    <type>_http._tcp</type>
    <port>80</port>
  </service>
</service-group>
XML
# avahi is the only daemon besides dnsmasq and NetworkManager that reads packets from Wi-Fi clients, and some of its
# open flaws (no Debian fix yet) let a client crash it. Wide-area DNS-SD (unicast queries to a DNS server, predictable
# ports and IDs: CVE-2024-52615, CVE-2024-52616) is never used for aurion.local: off. A crash restarts it in 2 s.
conf="$ROOT/etc/avahi/avahi-daemon.conf"
if [[ -f "$conf" ]]; then
  if grep -qE '^#?enable-wide-area=' "$conf"; then
    sed -i -E 's/^#?enable-wide-area=.*/enable-wide-area=no/' "$conf"
  else
    printf '\n[wide-area]\nenable-wide-area=no\n' >>"$conf"
  fi
fi
install -d "$ROOT/etc/systemd/system/avahi-daemon.service.d"
printf '[Service]\nRestart=on-failure\nRestartSec=2\n' >"$ROOT/etc/systemd/system/avahi-daemon.service.d/aurion-restart.conf"

# Maintenance account (keyboard + screen only, SSH stays off): pi / aurion.
# Its presence also skips the interactive first-boot user wizard.
echo "pi:$(openssl passwd -6 aurion)" >"$WORK/userconf.txt"
boot_write "$WORK/userconf.txt" userconf.txt

cat >"$WORK/AURION-LISEZMOI.txt" <<TXT
Aurion - caméra d'aurores boréales

1. Carte SD dans le Raspberry Pi, caméra et clé USB branchées.
2. Allumez. Le premier démarrage prend 3 à 5 minutes.
3. Sur le téléphone, rejoignez le Wi-Fi « Aurion » (mot de passe : aurora2024).
4. La page Aurion s'ouvre toute seule (sinon : http://192.168.4.1:8080).
   L'accueil propose de choisir votre mot de passe, vérifie la caméra et la clé,
   puis « Lancer la nuit ».

Nouvelle carte SD avec une clé déjà utilisée : vos réglages sont repris
depuis la clé (fichier aurion-reglages.json), vos photos restent sur la clé.
TXT
boot_write "$WORK/AURION-LISEZMOI.txt" AURION-LISEZMOI.txt

# config.txt is read by the firmware at boot: written now (same block as
# install.sh), LEDs, Bluetooth, audio and the hardware watchdog are already
# right on the first boot, which would otherwise only apply them at the next.
if mcopy -n -i "$P1" ::/config.txt "$WORK/config.txt" 2>/dev/null; then
  mkdir -p "$WORK/bootroot/boot/firmware"
  cp "$WORK/config.txt" "$WORK/bootroot/boot/firmware/config.txt"
  AURION_TEST_ROOT="$WORK/bootroot" bash "$HERE/scripts/install.sh" --boot-config-only
  boot_write "$WORK/bootroot/boot/firmware/config.txt" config.txt
fi

# ─── 5. Finish ───────────────────────────────────────────────
sync
# Blocks freed by the package purge still hold old data, which xz cannot
# compress: discard them so they read as zeros and the image stays small.
fstrim "$ROOT" 2>/dev/null || true
umount "$ROOT"
e2fsck -fy "$P2" >/dev/null || true
detach_all

echo "▶ Compression"
mkdir -p "$(dirname "$OUT")"
xz -T0 -6 -c "$IMG" >"$OUT"
( cd "$(dirname "$OUT")" && sha256sum "$(basename "$OUT")" >"$(basename "$OUT").sha256" )
echo "✅ $OUT"
