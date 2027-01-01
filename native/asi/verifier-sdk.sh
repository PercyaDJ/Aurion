#!/usr/bin/env bash
# Le vrai logiciel de ZWO (arm64) avec notre programme, sans caméra : une fausse prise USB (faux-usb.c) annonce une
# ASI294MC et envoie des images unies. Vérifie ce que la fausse bibliothèque suppose : nom, taille, gains, réglages
# acceptés, photo complète, photos enchaînées, et le bleu et le rouge non multipliés par la caméra.
# Ne prouve ni la qualité des images, ni la tenue d'une vraie liaison USB.
#   native/asi/verifier-sdk.sh     (demande qemu-aarch64-static et gcc-aarch64-linux-gnu)
set -euo pipefail
cd "$(dirname "$0")"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
aarch64-linux-gnu-gcc -O1 -Wall -Wextra -o "$T/aurion-asi" aurion-asi.c -ldl
aarch64-linux-gnu-gcc -O1 -shared -fPIC -Wl,-soname,libusb-1.0.so.0 -o "$T/libusb-1.0.so.0" faux-usb.c
cp libASICamera2-arm64.so "$T/libASICamera2.so"
asi() { timeout 120 qemu-aarch64-static -L /usr/aarch64-linux-gnu -E "LD_LIBRARY_PATH=$T:/usr/aarch64-linux-gnu/lib" \
  -E PID=294b -E "FRAME=${FRAME:-23388736}" ${TRACE:+-E TRACE=1} "$T/aurion-asi" "$@"; }
attend() { grep -q -- "$2" "$T/r" && echo "bon : $1" || { echo "ECHEC : $1"; cat "$T/r"; exit 1; }; }

asi list >"$T/r"
attend "nom, capteur, couleurs, 14 bits" '"name":"ZWO ASI294MC","sensor_width":4144,"sensor_height":2822,"color":true,"bayer":0,"pixel_um":4.630,"bits":14'
TRACE=1 asi capture --exposure-us 1000000 --gain 120 --out "$T/p.raw" >"$T/r" 2>&1
attend "pose de 1 s au gain 120" '"exposure_us":1000000,"gain":120'
[ "$(stat -c %s "$T/p.raw")" = $((4144 * 2822 * 2)) ] && echo "bon : taille du RAW"
# Derniers réglages envoyés à la caméra avant la photo : 0x80 = x1 pour le rouge (0c) et le bleu (0f)
grep -E '^ctl 40 bd 000[cf]' "$T/r" >"$T/wb" || true
[ "$(grep 000c "$T/wb" | tail -1)" = "ctl 40 bd 000c 0080 0" ] && [ "$(grep 000f "$T/wb" | tail -1)" = "ctl 40 bd 000f 0080 0" ] \
  && echo "bon : rouge et bleu à x1 dans la caméra" || { echo "ECHEC : rouge ou bleu multiplié"; cat "$T/wb"; exit 1; }
for i in 1 2 3; do echo "--exposure-us 2000000 --gain 180 --next --out $T/s$i.raw"; sleep 4; done | asi serve >"$T/r"
[ "$(wc -l <"$T/r")" = 3 ] && attend "trois photos enchaînées" '"chained":true'
FRAME=$((824 * 564 * 2)) asi capture --exposure-us 100000 --gain 268 --roi 0.4,0.4,0.2,0.2 --bias --out "$T/p.raw" >"$T/r"
attend "mise au point sur une partie du capteur, avec niveau de noir" '"width":824,"height":564.*"bias_us":32'
echo "Tout est bon."
