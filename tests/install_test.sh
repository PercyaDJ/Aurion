#!/usr/bin/env bash
# End-to-end simulation of scripts/install.sh inside a fake root directory
# with stubbed system commands (apt, systemd, udev). Needs root (file
# ownership); in CI: sudo -E bash tests/install_test.sh
# Usage: bash tests/install_test.sh [path/to/aurion/binary]
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${1:-$REPO/target/debug/aurion}"
[[ -x "$BIN" ]] || { echo "binaire absent: $BIN (cargo build)"; exit 1; }
[[ $EUID -eq 0 ]] || { echo "à lancer en root (sudo)"; exit 1; }

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
export AURION_TEST_ROOT="$WORK/root"
export AURION_HELPER_DRYRUN=1
unset SUDO_USER
mkdir -p "$AURION_TEST_ROOT/etc" "$AURION_TEST_ROOT/boot/firmware" "$WORK/stubs"

# Old install artefacts that must be cleaned up
cat >"$AURION_TEST_ROOT/etc/fstab" <<'FSTAB'
proc            /proc           proc    defaults          0       0
PARTUUID=1234-01  /boot/firmware  vfat    defaults          0       2
PARTUUID=1234-02  /               ext4    defaults          0       1
UUID=ABCD-1234  /mnt/capture  vfat  defaults,noatime,nofail,uid=1000,gid=1000,umask=0002  0  0
FSTAB
echo "arm_64bit=1" >"$AURION_TEST_ROOT/boot/firmware/config.txt"

# Stubs: record calls instead of touching the machine
for cmd in apt-get systemctl udevadm raspi-config rfkill usermod systemd-run; do
  printf '#!/bin/sh\necho "%s $*" >>"%s/calls.log"\nexit 0\n' "$cmd" "$WORK" >"$WORK/stubs/$cmd"
  chmod +x "$WORK/stubs/$cmd"
done
# sudo -u <user> cmd... → run cmd directly
printf '#!/bin/sh\n[ "$1" = "-u" ] && shift 2\nexec "$@"\n' >"$WORK/stubs/sudo"; chmod +x "$WORK/stubs/sudo"
command -v visudo >/dev/null || { printf '#!/bin/sh\nexit 0\n' >"$WORK/stubs/visudo"; chmod +x "$WORK/stubs/visudo"; }
export PATH="$WORK/stubs:$PATH"

fails=0
check() { if eval "$2"; then echo "  ok  $1"; else echo "  FAIL $1"; fails=$((fails+1)); fi; }

echo "▶ première installation"
bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody >"$WORK/out1.log" 2>&1 || { cat "$WORK/out1.log"; exit 1; }
R="$AURION_TEST_ROOT"
CFG="$R/opt/aurion/config/aurion.json"
# shellcheck disable=SC2034  # used inside check()
PW=$(grep -o '"password": *"[^"]*"' "$CFG" | sed 's/.*: *"//; s/"$//')

check "binaire installé et exécutable" '[[ -x "$R/opt/aurion/aurion" ]] && cmp -s "$BIN" "$R/opt/aurion/aurion"'
check "programme et dossier à root, réglages au service" '[[ $(stat -c "%U %a" "$R/opt/aurion/aurion") == "root 755" && $(stat -c "%U %a" "$R/opt/aurion") == "root 755" && $(stat -c "%U %a" "$R/opt/aurion/config") == "nobody 700" && $(stat -c %U "$CFG") == nobody ]]'
check "config créée en 0600" '[[ $(stat -c %a "$CFG") == 600 ]]'
check "mot de passe Wi-Fi unique généré" '[[ ${#PW} -eq 14 && "$PW" != aurora2024 ]]'
check "config valide pour le binaire" '"$BIN" --config-dir "$R/opt/aurion/config" check-config >/dev/null'
check "mot de passe affiché dans le résumé" 'grep -qF "$PW" "$WORK/out1.log"'
check "helper root installé" '[[ -x "$R/usr/local/sbin/aurion-helper" && $(stat -c %U "$R/usr/local/sbin/aurion-helper") == root ]]'
check "sudoers limité au helper" '[[ $(grep -v "^#" "$R/etc/sudoers.d/aurion" | grep -c NOPASSWD) -eq 1 ]] && grep -q "NOPASSWD: /usr/local/sbin/aurion-helper$" "$R/etc/sudoers.d/aurion"'
check "sudoers sans cp/mount/dnsmasq" '! grep -v "^#" "$R/etc/sudoers.d/aurion" | grep -Eq "/(cp|mount|dnsmasq|killall|date)\b"'
check "sudoers en 0440" '[[ $(stat -c %a "$R/etc/sudoers.d/aurion") == 440 ]]'
check "unité systemd pour nobody" 'grep -q "^User=nobody$" "$R/etc/systemd/system/aurion.service" && ! grep -q "@AURION_USER@" "$R/etc/systemd/system/aurion.service"'
check "service de type notify + watchdog" 'grep -q "^Type=notify" "$R/etc/systemd/system/aurion.service" && grep -q "^WatchdogSec=" "$R/etc/systemd/system/aurion.service"'
check "retour automatique après échecs répétés" 'grep -q "^OnFailure=aurion-rollback.service" "$R/etc/systemd/system/aurion.service" && grep -q "app-rollback" "$R/etc/systemd/system/aurion-rollback.service" && grep -q "/usr/local/sbin/aurion-helper" "$R/etc/systemd/system/aurion-rollback.service"'
check "retour arrière lancé par le helper sauvegardé s il existe" 'grep -q "/var/lib/aurion-systeme/prev/aurion-helper" "$R/etc/systemd/system/aurion-rollback.service"'
check "clés publiques du projet installées (root, 0644)" 'cmp -s "$REPO/keys/aurion-signing.pub" "$R/usr/local/share/aurion/keys/aurion-signing.pub" && cmp -s "$REPO/keys/aurion-secours.pub" "$R/usr/local/share/aurion/keys/aurion-secours.pub" && [[ $(stat -c "%U %a" "$R/usr/local/share/aurion/keys/aurion-signing.pub") == "root 644" ]]'
check "openssl installé (signature vérifiée par le helper)" 'grep -q "apt-get install.*openssl" "$WORK/calls.log"'
check "service durci sans bloquer sudo" 'grep -q "^ProtectHome=read-only" "$R/etc/systemd/system/aurion.service" && grep -q "^RestrictNamespaces=yes" "$R/etc/systemd/system/aurion.service" && ! grep -qE "^(NoNewPrivileges|ProtectSystem)=" "$R/etc/systemd/system/aurion.service"'
check "pas de dépendance dure à la clé USB" '! grep -q RequiresMountsFor "$R/etc/systemd/system/aurion.service"'
check "règle udev de montage USB" 'grep -q "aurion-helper usb-add" "$R/etc/udev/rules.d/99-aurion-usb.rules"'
check "ancienne ligne fstab liée à une clé supprimée" '! grep -q "/mnt/capture" "$R/etc/fstab"'
check "fstab sauvegardé" '[[ -f "$R/etc/fstab.aurion-bak" ]]'
check "racine en noatime" 'awk "\$2==\"/\" {print \$4}" "$R/etc/fstab" | grep -q noatime'
check "watchdog matériel activé" 'grep -q "^dtparam=watchdog=on" "$R/boot/firmware/config.txt"'
check "surveillance alimentation corrigée (bit 0 seulement)" 'grep -q "t & 0x1" "$R/usr/local/sbin/aurion-power-watch"'
check "journald en RAM" 'grep -q "Storage=volatile" "$R/etc/systemd/journald.conf.d/aurion.conf"'
check "service activé et démarré" 'grep -q "systemctl enable aurion.service" "$WORK/calls.log" && grep -q "systemd-run.*restart aurion.service" "$WORK/calls.log"'
check "paquets installés" 'grep -q "apt-get install.*rpicam-apps" "$WORK/calls.log"'
check "outils de réparation de la clé USB installés" 'grep -q "apt-get install.*dosfstools exfatprogs" "$WORK/calls.log"'
check "démarrage rapide : pas d écran de démarrage ni d attente réseau" 'grep -q "^disable_splash=1" "$R/boot/firmware/config.txt" && grep -q "systemctl disable --now NetworkManager-wait-online.service" "$WORK/calls.log" && grep -q "systemctl disable --now dphys-swapfile.service" "$WORK/calls.log"'
check "économie d énergie : Bluetooth, audio, LED" 'grep -q "^dtoverlay=disable-bt" "$R/boot/firmware/config.txt" && grep -q "^dtparam=audio=off" "$R/boot/firmware/config.txt" && grep -q "^dtparam=act_led_trigger=none" "$R/boot/firmware/config.txt"'
check "témoin de la clé sur le GPIO 17" '[[ $(grep -c "^dtoverlay=gpio-led,gpio=17,.*trigger=default-on$" "$R/boot/firmware/config.txt") -eq 1 ]]'
check "services inutiles désactivés" 'grep -q "systemctl disable --now bluetooth.service" "$WORK/calls.log"'

echo "▶ réinstallation (mise à jour)"
bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody >"$WORK/out2.log" 2>&1 || { cat "$WORK/out2.log"; exit 1; }
# shellcheck disable=SC2034
PW2=$(grep -o '"password": *"[^"]*"' "$CFG" | sed 's/.*: *"//; s/"$//')
check "mot de passe conservé" '[[ "$PW" == "$PW2" ]]'
check "ancienne version gardée en secours" '[[ -f "$R/opt/aurion/aurion.prev" ]]'
check "pas de doublon dans config.txt" '[[ $(grep -c "^dtparam=watchdog=on" "$R/boot/firmware/config.txt") -eq 1 ]]'
check "bloc énergie non dupliqué" '[[ $(grep -c "^dtoverlay=disable-bt" "$R/boot/firmware/config.txt") -eq 1 ]]'

echo "▶ mode paquet (.deb) : pas d apt"
: >"$WORK/calls.log"
bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody --no-packages >"$WORK/out2b.log" 2>&1 || { cat "$WORK/out2b.log"; exit 1; }
check "aucun appel apt en mode paquet" '! grep -q "^apt-get" "$WORK/calls.log"'
check "pas de doublon noatime" '! grep -q "noatime,noatime" "$R/etc/fstab"'

echo "▶ mise à jour signée depuis le téléphone (--update, lancée par le helper)"
: >"$WORK/calls.log"
cp "$R/boot/firmware/config.txt" "$WORK/config.before"
bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody --update >"$WORK/out2c.log" 2>&1 || { cat "$WORK/out2c.log"; exit 1; }
# shellcheck disable=SC2034
PW3=$(grep -o '"password": *"[^"]*"' "$CFG" | sed 's/.*: *"//; s/"$//')
check "mise à jour : mot de passe conservé" '[[ "$PW" == "$PW3" ]]'
check "mise à jour : service ni arrêté ni redémarré (le helper tourne dedans)" '! grep -qE "systemctl (stop|restart)" "$WORK/calls.log" && ! grep -q "^systemd-run" "$WORK/calls.log"'
check "mise à jour : ni apt ni config.txt" '! grep -q "^apt-get" "$WORK/calls.log" && cmp -s "$WORK/config.before" "$R/boot/firmware/config.txt"'
check "mise à jour : unités rechargées" 'grep -q "systemctl daemon-reload" "$WORK/calls.log"'
check "mise à jour : clés remises" '[[ -f "$R/usr/local/share/aurion/keys/aurion-signing.pub" ]]'
echo "▶ mise à jour depuis une version antérieure à 1.21 (dossiers appartenant au service)"
OLD="$R/var/lib/aurion/prev"; mkdir -p "$OLD"; chmod 700 "$OLD"
"$BIN" --version >"$OLD/pour-version"; echo ANCIEN >"$OLD/aurion"
chown -R nobody "$R/opt/aurion"; rm -f "$R"/opt/aurion/aurion.*
ln -s "$WORK/cible" "$R/opt/aurion/aurion.prev"; ln -s "$WORK/cible" "$R/opt/aurion/aurion.trial"
bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody --update >"$WORK/out2e.log" 2>&1 || { cat "$WORK/out2e.log"; exit 1; }
check "migration : dossier repris par root, liens laissés par le service ignorés" '[[ $(stat -c %U "$R/opt/aurion") == root && ! -e "$WORK/cible" && ! -L "$R/opt/aurion/aurion.prev" && ! -L "$R/opt/aurion/aurion.trial" ]]'
check "migration : copie de secours reprise hors du dossier du service" '[[ -f "$R/var/lib/aurion-systeme/prev/avant-1.21" && $(cat "$R/var/lib/aurion-systeme/prev/aurion") == ANCIEN && $(stat -c "%U %a" "$R/var/lib/aurion-systeme") == "root 700" ]]'
rm -rf "$R/var/lib/aurion-systeme/prev"; echo PIEGE >"$OLD/aurion"; chown nobody "$OLD"
bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody --update >"$WORK/out2f.log" 2>&1 || { cat "$WORK/out2f.log"; exit 1; }
check "migration : copie appartenant au service refusée" '[[ ! -e "$R/var/lib/aurion-systeme/prev" ]]'
rm -rf "$R/var/lib/aurion"

cp "$CFG" "$WORK/cfg.before"
echo '{"broken": true}' >"$CFG"
check "mise à jour refusant la config en place : échec, réglages intacts" '! bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody --update >"$WORK/out2d.log" 2>&1 && grep -q "broken" "$CFG" && [[ ! -f "$CFG.invalid" ]]'
cp "$WORK/cfg.before" "$CFG"

echo "▶ configuration invalide réparée"
echo '{"broken": true}' >"$CFG"
bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody --no-hardening >"$WORK/out3.log" 2>&1 || { cat "$WORK/out3.log"; exit 1; }
check "config invalide sauvegardée" '[[ -f "$CFG.invalid" ]]'
check "nouvelle config valide" '"$BIN" --config-dir "$R/opt/aurion/config" check-config >/dev/null'

echo "▶ image SD : mot de passe d'usine conservé"
rm -f "$CFG"
bash "$REPO/scripts/install.sh" --binary "$BIN" --user nobody --no-packages --default-wifi-password >"$WORK/out3b.log" 2>&1 || { cat "$WORK/out3b.log"; exit 1; }
check "mot de passe d'usine en mode image" 'grep -q "\"password\": \"aurora2024\"" "$CFG"'

echo "▶ désinstallation"
bash "$REPO/scripts/install.sh" --uninstall >"$WORK/out4.log" 2>&1 || { cat "$WORK/out4.log"; exit 1; }
check "service de retour arrière supprimé" '[[ ! -f "$R/etc/systemd/system/aurion-rollback.service" ]]'
check "service supprimé" '[[ ! -f "$R/etc/systemd/system/aurion.service" ]]'
check "sudoers supprimé" '[[ ! -f "$R/etc/sudoers.d/aurion" ]]'
check "helper supprimé" '[[ ! -f "$R/usr/local/sbin/aurion-helper" ]]'
check "clés et sauvegardes de mise à jour supprimées" '[[ ! -d "$R/usr/local/share/aurion" && ! -d "$R/var/lib/aurion" ]]'
check "configuration conservée" '[[ -f "$CFG" ]]'
check "bloc énergie retiré de config.txt" '! grep -q "disable-bt" "$R/boot/firmware/config.txt" && grep -q "^arm_64bit=1" "$R/boot/firmware/config.txt"'

echo
if [[ $fails -eq 0 ]]; then echo "install.sh : tous les contrôles OK"; else echo "install.sh : $fails échec(s)"; exit 1; fi
