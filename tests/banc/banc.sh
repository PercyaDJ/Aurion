#!/usr/bin/env bash
# Banc d'essai virtuel : Aurion installé comme sur un Pi (systemd, sudo, helper
# root, programme construit pour le Pi), dans un conteneur par scénario.
#
#   bash tests/banc/banc.sh                 # tous les scénarios, en parallèle
#   bash tests/banc/banc.sh nuit maj        # certains seulement (aussi : endurance)
#
# Compter 15 minutes. Demande docker et root. BINAIRE= et ANCIEN= : dossiers des programmes déjà
# construits (sinon construits ici). ANCIEN contient la version précédente.
# Ce que le banc ne prouve pas : caméra, Wi-Fi, clé et consommation réels.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ICI="$REPO/tests/banc"
SCENARIOS=(nuit coupure gel maj pleine wifi expedition asi asi_coupure ssd)
[[ $# -gt 0 ]] && SCENARIOS=("$@")
W=$(mktemp -d)
IMAGE=aurion-banc
CID="aurion-banc-$$"
cleanup() {
  for s in "${SCENARIOS[@]}"; do docker rm -f "$CID-$s" >/dev/null 2>&1 || true; done
  rm -rf "$W"
}
trap cleanup EXIT

# ─── Préparation ─────────────────────────────────────────────
BINAIRE="${BINAIRE:-}"
if [[ -z "$BINAIRE" ]]; then
  ( cd "$REPO" && cargo build --locked --features rpi --target-dir target/banc )
  BINAIRE="$REPO/target/banc/debug/aurion"
fi
docker build -q -t "$IMAGE" ${DOCKER_BUILD_ARGS:-} "$ICI" >/dev/null

# Clé de signature du banc, à la place de celle du projet
openssl genpkey -algorithm ed25519 -out "$W/banc.key" 2>/dev/null
openssl pkey -in "$W/banc.key" -pubout -out "$W/banc.pub" 2>/dev/null
signer() { openssl pkeyutl -sign -rawin -inkey "$W/banc.key" -in "$1" -out "$2"; }

# paquet <nom> <racine du dépôt> <programme>
paquet() {
  local p="$W/$1"
  mkdir -p "$p/deploy" "$p/config" "$p/keys"
  install -m 0755 "$3" "$p/aurion"
  strip "$p/aurion" 2>/dev/null || true # le helper refuse plus de 64 Mo
  install -m 0755 "$2/scripts/install.sh" "$2/scripts/aurion-helper" "$p/"
  cp "$2"/deploy/aurion.service "$2"/deploy/99-aurion-usb.rules "$p/deploy/"
  cp "$2/config/default.json" "$p/config/"
  cp "$W/banc.pub" "$p/keys/"
  if [[ -d "$2/native/asi" ]]; then # vrai programme de capture, fausse bibliothèque ZWO
    mkdir -p "$p/asi"
    cc -std=c11 -O2 -o "$p/asi/aurion-asi" "$2/native/asi/aurion-asi.c" -ldl
    cc -std=c11 -O2 -shared -fPIC -o "$p/asi/libASICamera2.so" "$2/native/asi/faux-asi.c" -lm
    cp "$2/native/asi/LICENCE-ZWO.txt" "$p/asi/"
  fi
  tar -C "$p" --owner=0 --group=0 -czf "$W/$1.tar.gz" .
  signer "$W/$1.tar.gz" "$W/$1.sig"
}
paquet neuf "$REPO" "$BINAIRE"
# Version signée mais cassée : donne son numéro, puis s'arrête aussitôt
printf '#!/bin/sh\ncase "$*" in *--version*) echo "aurion 9.9.9";; *check-config*) ;; *) exit 1;; esac\n' >"$W/casse.sh"
chmod +x "$W/casse.sh"
paquet casse "$REPO" "$W/casse.sh"
[[ -n "${ANCIEN:-}" ]] && paquet ancien "$ANCIEN" "${ANCIEN_BINAIRE:-$ANCIEN/target/debug/aurion}"

# systemd récent veut les cgroups v2 : fournis à part si la machine est en v1
CG=(--cgroupns=private)
if [[ "$(stat -fc %T /sys/fs/cgroup)" != cgroup2fs ]]; then
  mkdir -p /run/aurion-banc-cg2
  mountpoint -q /run/aurion-banc-cg2 || mount -t cgroup2 none /run/aurion-banc-cg2
  CG=(--cgroupns=host -v /run/aurion-banc-cg2:/sys/fs/cgroup:rw)
fi

# ─── Outils des scénarios (S = nom, C = conteneur) ───────────
ok()   { printf '  ok   %-12s %s\n' "$S" "$*"; }
rate() { printf '  ÉCHEC %-11s %s\n' "$S" "$*"; journal >"$W/$S.journal" 2>&1 || true; tail -n 25 "$W/$S.journal" | sed "s/^/        $S | /"; exit 1; }
journal() { docker cp -q "$C:/banc/journal.txt" "$W/$S.brut" && grep -vE "INFO aurion::(core::orchestrator: Orchestrator: (\\[|save_frame)|adapters::rpi::camera)" "$W/$S.brut"; }
dans() { docker exec "$C" bash -c "$1"; }
api()  { dans "curl -fsS -m 20 $2 http://127.0.0.1:8080/api/$1"; }
# attendre <secondes> <description> <commande dans le conteneur>
attendre() {
  local fin=$((SECONDS + $1))
  while (( SECONDS < fin )); do dans "$3" >/dev/null 2>&1 && { ok "$2"; return 0; }; sleep 2; done
  rate "$2 (toujours pas après $1 s)"
}
verifier() { if dans "$2" >/dev/null 2>&1; then ok "$1"; else rate "$1"; fi; }
photos() { dans 'find /mnt/capture/sessions -name "*.jpg" -path "*/JPG/*" 2>/dev/null | wc -l'; }
eteint() { # attendre l'extinction demandée par Aurion
  local fin=$((SECONDS + $1))
  while (( SECONDS < fin )); do
    [[ "$(docker inspect -f '{{.State.Running}}' "$C")" == false ]] && { ok "extinction du Pi"; return 0; }
    sleep 2
  done
  rate "extinction du Pi"
}
demarrer() { # <paquet> ; CLE : taille de la clé
  docker run -d --name "$C" --user root --privileged "${CG[@]}" --tmpfs /run --tmpfs /tmp:exec "$IMAGE" >/dev/null
  local _; for _ in $(seq 30); do dans 'systemctl show-environment' >/dev/null 2>&1 && break; sleep 1; done
  # Journal gardé hors de systemd : lisible même Pi éteint
  dans 'mkdir -p /etc/systemd/journald.conf.d; printf "[Journal]\nStorage=persistent\n" >/etc/systemd/journald.conf.d/banc.conf
        printf "[Unit]\nDescription=Journal du banc\n[Service]\nExecStart=/bin/sh -c \"exec journalctl -f -n all -o short-iso -u aurion -u aurion-rollback -u mnt-capture.mount >>/banc/journal.txt\"\n[Install]\nWantedBy=multi-user.target\n" >/etc/systemd/system/banc-journal.service
        systemctl daemon-reload; systemctl restart systemd-journald; systemctl enable -q --now banc-journal
        truncate -s '"${CLE:-300M}"' /banc/cle.img && mkfs.ext4 -q -E root_owner=$(id -u pi):$(id -g pi) /banc/cle.img && touch /banc/cle-branchee' \
    || rate "préparation du conteneur"
  docker cp -q "$W/$1" "$C:/banc/paquet"
  dans 'chown -R root:root /banc/paquet; /banc/paquet/install.sh --user pi --no-packages --no-hardening --no-power-saving --default-wifi-password --no-start >/banc/install.txt 2>&1 || { cat /banc/install.txt; exit 1; }
        systemctl start aurion' || rate "installation"
  attendre 60 "installé, interface joignable" "curl -fsS http://127.0.0.1:8080/api/status"
  attendre 30 "Wi-Fi Aurion actif" "test -e /run/faux-ap"
  attendre 40 "clé montée" "mountpoint -q /mnt/capture"
}
regler() { # <heures> [format] : poses d'une seconde, JPEG par défaut
  dans "curl -fsS http://127.0.0.1:8080/api/config | jq '.exposure.shutter_min_us=1000000 | .exposure.shutter_max_us=1000000 | .capture.output_format=\"${2:-Jpg}\" | .time_range.duration_hours=$1' >/tmp/c.json
        curl -fsS -X POST -H 'Content-Type: application/json' -d @/tmp/c.json http://127.0.0.1:8080/api/config" >/dev/null || rate "réglages enregistrés"
}
lancer_nuit() {
  attendre 40 "nuit lancée depuis le téléphone" "curl -fsS -X POST http://127.0.0.1:8080/api/disconnect"
  attendre 90 "premières photos" 'test $(find /mnt/capture/sessions -name "*.jpg" -path "*/JPG/*" | wc -l) -ge 5'
  verifier "Wi-Fi coupé pendant la nuit" "! test -e /run/faux-ap"
}
nuits() { dans 'ls /mnt/capture/sessions | wc -l'; }
debrancher() { dans 'rm -f /banc/cle-branchee; umount -l /mnt/capture'; }

# ─── Scénarios ───────────────────────────────────────────────

# Une nuit entière, clé débranchée puis en lecture seule, extinction, bilan
scenario_nuit() {
  demarrer neuf
  regler 0.09
  lancer_nuit
  debrancher
  sleep 12
  verifier "clé débranchée : rien sur la carte SD" 'test -z "$(ls -A /mnt/capture)"'
  dans 'touch /banc/cle-branchee'
  attendre 60 "clé rebranchée : remontée" "mountpoint -q /mnt/capture"
  local avant; avant=$(photos)
  attendre 40 "les photos reprennent" "test \$(find /mnt/capture/sessions -path '*/JPG/*.jpg' | wc -l) -gt $((avant + 3))"
  # Une clé abîmée revient en lecture seule : Aurion doit la démonter pour la récupérer
  dans 'touch /banc/cle-lecture-seule'; debrancher; dans 'touch /banc/cle-branchee'
  attendre 60 "clé revenue en lecture seule" 'findmnt -no OPTIONS /mnt/capture | grep -qE "^ro"'
  dans 'rm /banc/cle-lecture-seule'
  attendre 80 "clé remontée en écriture" 'findmnt -no OPTIONS /mnt/capture | grep -qE "^rw"'
  avant=$(photos)
  attendre 40 "les photos reprennent encore" "test \$(find /mnt/capture/sessions -path '*/JPG/*.jpg' | wc -l) -gt $((avant + 3))"
  [[ "$(nuits)" == 1 ]] && ok "un seul dossier de nuit" || rate "un seul dossier de nuit"
  verifier "aucun numéro de photo en double" 'cd /mnt/capture/sessions/*/JPG && test -z "$(ls | grep -oE "_[0-9]{5}[._]" | sort | uniq -d)"'
  eteint 300
  docker start "$C" >/dev/null
  attendre 90 "rallumé, interface joignable" "curl -fsS http://127.0.0.1:8080/api/status"
  verifier "bilan : la clé perdue est signalée" 'curl -fsS http://127.0.0.1:8080/api/night/report | grep -q "Clé USB perdue"'
  verifier "nuit finie : pas de reprise" 'test ! -e /opt/aurion/config/night.json'
}

camera_usb() { # caméra USB ZWO ASI294MC (simulée) à la place de la caméra à nappe
  dans 'mkdir -p /banc/asi /banc/usb/2-1; echo 03c3 >/banc/usb/2-1/idVendor; echo ASI294MC >/banc/usb/2-1/product; touch /banc/asi/imx294
        mkdir -p /etc/systemd/system/aurion.service.d
        printf "[Service]\nEnvironment=AURION_USB_DIR=/banc/usb AURION_FAUX_ASI=/banc/asi\n" >/etc/systemd/system/aurion.service.d/banc.conf
        systemctl daemon-reload; systemctl restart aurion'
  attendre 60 "caméra USB reconnue" 'curl -fsS http://127.0.0.1:8080/api/preflight | grep -q "Caméra ZWO ASI294MC détectée"'
}

# Caméra USB débranchée en pleine nuit
scenario_asi() {
  demarrer neuf
  camera_usb
  verifier "aperçu par la caméra USB" 'curl -fsS -m 60 -X POST http://127.0.0.1:8080/api/preview/capture -o /dev/null'
  regler 0.07
  lancer_nuit
  verifier "caméra gardée ouverte, poses enchaînées" 'pgrep -f "aurion-asi serve"'
  verifier "photos prises par la caméra USB" 'grep -qa "ZWO ASI294MC" $(ls /mnt/capture/sessions/*/JPG/*.jpg | head -1)'
  dans 'touch /banc/asi/absente'
  attendre 40 "câble débranché : le journal dit quoi faire" 'grep -q "La caméra USB ne répond pas" /banc/journal.txt'
  sleep 10
  local avant; avant=$(photos)
  dans 'mv /banc/asi/absente /banc/asi/rebranchee'
  attendre 90 "câble rebranché : les photos reprennent" "test \$(find /mnt/capture/sessions -path '*/JPG/*.jpg' | wc -l) -gt $((avant + 3))"
  verifier "un seul programme tient la caméra" 'test $(pgrep -c aurion-asi) -le 1'
  eteint 300
}

# Caméra USB en RAW, alimentation coupée en pleine nuit : reprise sans téléphone
scenario_asi_coupure() {
  CLE=4G demarrer neuf
  camera_usb
  regler 0.5 RawAndJpg
  lancer_nuit
  docker kill "$C" >/dev/null; docker start "$C" >/dev/null
  attendre 90 "rallumé après la coupure" "curl -fsS http://127.0.0.1:8080/api/status"
  attendre 40 "clé remontée" "mountpoint -q /mnt/capture"
  # Fin de fichier d'un RAW entier : le répertoire annoncé au début, et ses valeurs, tiennent dans le fichier
  verifier "aucun RAW tronqué" 'n=0; for f in $(find /mnt/capture/sessions -name "*.dng"); do n=$((n + 1)); d=$(od -An -tu4 -j4 -N4 "$f"); test $(stat -c %s "$f") -gt $((d + 700)) || exit 1; done; test $n -ge 4'
  local avant; avant=$(photos)
  attendre 420 "la nuit reprend seule avec la caméra USB (5 min)" "test \$(find /mnt/capture/sessions -path '*/JPG/*.jpg' | wc -l) -gt $((avant + 3))"
  [[ "$(nuits)" == 1 ]] && ok "même dossier de nuit" || rate "même dossier de nuit"
  verifier "les RAW reprennent aussi" "test \$(find /mnt/capture/sessions -name '*.dng' | wc -l) -gt $((avant + 1))"
  verifier "aucun numéro de photo en double" 'cd /mnt/capture/sessions/*/JPG && test -z "$(ls | grep -oE "_[0-9]{5}[._]" | sort | uniq -d)"'
}

# Alimentation coupée en pleine nuit, puis rallumage sans téléphone
scenario_coupure() {
  demarrer neuf
  regler 0.5
  lancer_nuit
  docker kill "$C" >/dev/null; docker start "$C" >/dev/null
  attendre 90 "rallumé après la coupure" "curl -fsS http://127.0.0.1:8080/api/status"
  attendre 40 "clé remontée" "mountpoint -q /mnt/capture"
  intactes "aucune photo tronquée"
  local avant; avant=$(photos)
  attendre 420 "la nuit reprend seule (5 min)" "test \$(find /mnt/capture/sessions -path '*/JPG/*.jpg' | wc -l) -gt $((avant + 3))"
  [[ "$(nuits)" == 1 ]] && ok "même dossier de nuit" || rate "même dossier de nuit"
  # La clé est remplacée par une autre, vide
  debrancher
  dans 'mv /banc/cle.img /banc/cle1.img; truncate -s 300M /banc/cle.img; mkfs.ext4 -q -E root_owner=$(id -u pi):$(id -g pi) /banc/cle.img; touch /banc/cle-branchee'
  attendre 90 "autre clé branchée : la nuit continue dessus" 'test $(find /mnt/capture/sessions -path "*/JPG/*.jpg" | wc -l) -ge 3'
}

# Au logement : SSD branché, copie vérifiée, coupure au milieu, puis clé vidée
scenario_ssd() {
  demarrer neuf
  regler 0.02 RawAndJpg
  lancer_nuit
  eteint 200
  docker start "$C" >/dev/null
  attendre 90 "rallumé, interface joignable" "curl -fsS http://127.0.0.1:8080/api/status"
  attendre 40 "clé remontée" "mountpoint -q /mnt/capture"
  verifier "clé jamais vidée sans SSD" '! curl -fsS -X POST -H "Content-Type: application/json" -d "{\"confirm\":\"VIDER\"}" http://127.0.0.1:8080/api/backup/clear'
  # Photos en plus, pour couper pendant la copie
  dans 'd=$(ls -d /mnt/capture/sessions/*/RAW); for i in $(seq 90001 90040); do head -c 3000000 /dev/urandom >"$d/aurora_20270320_230000_${i}_AURORA.dng"; done; chown -R pi: /mnt/capture/sessions
        cd /mnt/capture/sessions && find . -name "*.dng" -exec md5sum {} + | sed "s/ .*//" | sort >/banc/avant.md5
        truncate -s 600M /banc/ssd.img && mkfs.ext4 -q -E root_owner=$(id -u pi):$(id -g pi) /banc/ssd.img'
  local brancher='mkdir -p /mnt/sauvegarde; for i in $(seq 0 31); do [ -e /dev/loop$i ] || mknod /dev/loop$i b 7 $i; done; mount -o loop,noatime /banc/ssd.img /mnt/sauvegarde'
  dans "$brancher" || rate "SSD branché"
  attendre 30 "la copie démarre seule" 'test -s "$(ls /mnt/sauvegarde/Aurion/*/empreintes.sha256)"'
  docker kill "$C" >/dev/null; docker start "$C" >/dev/null
  attendre 90 "rallumé après la coupure" "curl -fsS http://127.0.0.1:8080/api/status"
  attendre 40 "clé remontée après la coupure" "mountpoint -q /mnt/capture"
  dans "$brancher" || rate "SSD rebranché"
  attendre 120 "copie reprise et terminée" "curl -fsS http://127.0.0.1:8080/api/backup | jq -e '.result==\"ok\" and .running==false and all(.nights[]; .files==.saved)'"
  verifier "empreintes relues sur le SSD" 'for d in /mnt/sauvegarde/Aurion/*/; do (cd "$d" && sha256sum -c --quiet empreintes.sha256) || exit 1; done'
  verifier "clé vidée sur demande" 'curl -fsS -X POST -H "Content-Type: application/json" -d "{\"confirm\":\"VIDER\"}" http://127.0.0.1:8080/api/backup/clear | jq -e ".nights==1 and .kept==[]" && test -z "$(ls /mnt/capture/sessions)"'
  verifier "tous les RAW sont sur le SSD, à l'identique" 'find /mnt/sauvegarde/Aurion -name "*.dng" -exec md5sum {} + | sed "s/ .*//" | sort | cmp - /banc/avant.md5'
}

# Programme figé : systemd le relance, la nuit continue
scenario_gel() {
  demarrer neuf
  dans 'mkdir -p /etc/systemd/system/aurion.service.d; printf "[Service]\nWatchdogSec=70\n" >/etc/systemd/system/aurion.service.d/banc.conf; systemctl daemon-reload; systemctl restart aurion'
  attendre 60 "service relancé" "curl -fsS http://127.0.0.1:8080/api/status"
  regler 0.5
  lancer_nuit
  local pid; pid=$(dans 'systemctl show -p MainPID --value aurion')
  dans "kill -STOP $pid"
  attendre 150 "programme figé : relancé par systemd" "p=\$(systemctl show -p MainPID --value aurion); test \$p != 0 && test \$p != $pid && curl -fsS http://127.0.0.1:8080/api/status"
  local avant; avant=$(photos)
  attendre 60 "reprise immédiate depuis le téléphone" "curl -fsS -X POST http://127.0.0.1:8080/api/disconnect"
  attendre 90 "la nuit continue" "test \$(find /mnt/capture/sessions -path '*/JPG/*.jpg' | wc -l) -gt $((avant + 3))"
  # Caméra bloquée : la photo est abandonnée, le service n'est pas relancé
  dans 'touch /banc/camera-en-panne'; sleep 35; dans 'rm /banc/camera-en-panne'
  avant=$(photos)
  attendre 90 "caméra bloquée puis revenue : la nuit continue" "test \$(find /mnt/capture/sessions -path '*/JPG/*.jpg' | wc -l) -gt $((avant + 3))"
}

installer() { # <paquet> : ce que fait Aurion à la fin d'un téléchargement
  docker cp -q "$W/$1.tar.gz" "$C:/home/pi/p.tar.gz"; docker cp -q "$W/$1.sig" "$C:/home/pi/p.sig"
  dans 'chown pi: /home/pi/p.*; sudo -u pi sudo -n /usr/local/sbin/aurion-helper app-update /home/pi/p.tar.gz /home/pi/p.sig'
}

# Mise à jour depuis la version publiée, version cassée, Wi-Fi en panne
scenario_maj() {
  if [[ -n "${ANCIEN:-}" ]]; then
    demarrer ancien
    dans "curl -fsS http://127.0.0.1:8080/api/config | jq '.exposure.iso_max=1600' >/tmp/c.json; curl -fsS -X POST -H 'Content-Type: application/json' -d @/tmp/c.json http://127.0.0.1:8080/api/config" >/dev/null
    installer neuf >/dev/null || rate "mise à jour depuis l'ancienne version"
    dans 'systemctl restart aurion'
    attendre 60 "mise à jour : la nouvelle version répond" "curl -fsS http://127.0.0.1:8080/api/status"
    attendre 240 "mise à jour confirmée après 3 min" "test ! -e /opt/aurion/aurion.trial"
    verifier "réglages conservés" 'jq -e ".exposure.iso_max==1600" /opt/aurion/config/aurion.json'
  else
    demarrer neuf
  fi
  verifier "programme à root" 'test "$(stat -c %U /opt/aurion /opt/aurion/aurion | sort -u)" = root'
  verifier "sauvegarde fermée au service" '! sudo -u pi ls /var/lib/aurion-systeme'
  verifier "le service ne peut pas remplacer son programme" '! sudo -u pi sh -c "echo x >/opt/aurion/aurion" 2>/dev/null && ! sudo -u pi touch /opt/aurion/x 2>/dev/null'
  local version; version=$(dans '/opt/aurion/aurion --version')
  installer casse >/dev/null || rate "installation de la version cassée"
  dans 'systemctl restart aurion || true'
  attendre 120 "version cassée : retour arrière automatique" "test \"\$(/opt/aurion/aurion --version)\" = '$version' && curl -fsS http://127.0.0.1:8080/api/status"
  attendre 30 "retour arrière annoncé" 'curl -fsS http://127.0.0.1:8080/api/logs | grep -q "9.9.9"'
  local vieux=""
  [[ -n "${ANCIEN:-}" ]] && vieux=$("$W/ancien/aurion" --version | cut -d' ' -f2)
  if [[ -n "$vieux" && "$(printf '%s\n1.21.0\n' "$vieux" | sort -V | head -n1)" != 1.21.0 ]]; then
    installer ancien >/dev/null 2>&1 && rate "ancienne version refusée" || ok "ancienne version refusée"
  fi
  # Même version, mais son Wi-Fi ne démarre pas : jamais confirmée
  installer neuf >/dev/null || rate "réinstallation"
  dans 'touch /banc/wifi-en-panne; systemctl restart aurion'
  attendre 260 "Wi-Fi en panne : version retirée au bout de 3 min" "test -e /opt/aurion/aurion.rolled-back || grep -q 'non confirmée' /banc/journal.txt"
}

intactes() { verifier "$1" 'for f in /mnt/capture/sessions/*/JPG/*.jpg; do cmp -s "$f" /banc/ciel.jpg || exit 1; done'; }

# Clé pleine en pleine nuit : arrêt propre, photos intactes, puis clé vidée
scenario_pleine() {
  demarrer neuf
  regler 0.5
  lancer_nuit
  dans 'libre=$(df --output=avail -B1 /mnt/capture | tail -n1); fallocate -l $((libre - 40000000)) /mnt/capture/films.bin' || rate "remplissage de la clé"
  eteint 90
  docker start "$C" >/dev/null
  attendre 90 "rallumé, interface joignable" "curl -fsS http://127.0.0.1:8080/api/status"
  attendre 40 "clé pleine montée" "mountpoint -q /mnt/capture"
  verifier "bilan : la clé pleine est signalée" 'curl -fsS http://127.0.0.1:8080/api/night/report | grep -q "clé USB est pleine"'
  verifier "contrôle avant départ : clé pleine signalée" "curl -fsS http://127.0.0.1:8080/api/preflight | jq -e '[.checks[] | select(.id==\"usb\" and .level==\"error\")] | length == 1'"
  intactes "aucune photo tronquée"
  verifier "nuit finie : pas de reprise" 'test ! -e /opt/aurion/config/night.json'
  local avant; avant=$(photos)
  dans 'rm /mnt/capture/films.bin'
  attendre 40 "clé vidée : nouvelle nuit lancée" "curl -fsS -X POST http://127.0.0.1:8080/api/disconnect"
  attendre 90 "les photos reprennent" "test \$(find /mnt/capture/sessions -path '*/JPG/*.jpg' | wc -l) -gt $((avant + 3))"
}

# Wi-Fi qui rate son démarrage : sans lui, Aurion est injoignable
scenario_wifi() {
  demarrer neuf
  dans 'touch /banc/wifi-en-panne'
  docker restart "$C" >/dev/null
  attendre 90 "rallumé sans Wi-Fi" "curl -fsS http://127.0.0.1:8080/api/status && ! test -e /run/faux-ap"
  verifier "panne notée, pas de « Wi-Fi prêt »" 'l=$(curl -fsS http://127.0.0.1:8080/api/logs); grep -q "non démarré" <<<"$l" && ! grep -q "Wi-Fi Aurion prêt" <<<"$l"'
  sleep 40
  dans 'rm /banc/wifi-en-panne'
  attendre 60 "le Wi-Fi revient seul" "test -e /run/faux-ap"
  regler 0.5
  lancer_nuit
}

# Expédition sur Pi 5 : première nuit lancée du téléphone, la suivante sans
# personne. Pas d'appel à l'interface la deuxième nuit : ce serait un visiteur.
scenario_expedition() {
  demarrer neuf
  regler null
  dans "curl -fsS http://127.0.0.1:8080/api/config | jq '.expedition.enabled=true' >/tmp/c.json; curl -fsS -X POST -H 'Content-Type: application/json' -d @/tmp/c.json http://127.0.0.1:8080/api/config" >/dev/null || rate "mode expédition"
  docker cp -q "$ICI/pi5.sh" "$C:/banc/pi5.sh"; docker cp -q "$ICI/banc-pi5.service" "$C:/etc/systemd/system/banc-pi5.service"
  dans 'echo "-1 3" >/banc/plage; mkdir -p /etc/systemd/system/aurion.service.d
        printf "[Service]\nEnvironment=AURION_MODEL_FILE=/banc/modele\n" >/etc/systemd/system/aurion.service.d/pi5.conf
        systemctl daemon-reload; systemctl stop aurion; systemctl enable -q banc-pi5; systemctl start aurion' || rate "faux Raspberry Pi 5"
  attendre 60 "Raspberry Pi 5 reconnu" "curl -fsS http://127.0.0.1:8080/api/preflight | jq -e '.wake_capable and .expedition'"
  lancer_nuit
  fin_de_nuit 1
  # Le lendemain soir : l'horloge rallume le Pi, personne n'est là
  echo "6 9" >"$W/plage"; docker cp -q "$W/plage" "$C:/banc/plage"
  docker start "$C" >/dev/null
  attendre 60 "nuit 2 : Pi rallumé, clé montée" "mountpoint -q /mnt/capture"
  dans 'cd /mnt/capture/sessions && find . -type f -path "*/JPG/*" -exec md5sum {} + >/banc/nuit1.md5'
  attendre 700 "nuit 2 : démarrée sans personne" 'test $(find /mnt/capture/sessions -path "*/JPG/*.jpg" -newer /banc/nuit1.md5 | wc -l) -ge 5'
  [[ "$(nuits)" == 2 ]] && ok "un dossier par nuit" || rate "un dossier par nuit"
  verifier "photos de la nuit 1 intactes" 'cd /mnt/capture/sessions && test -s /banc/nuit1.md5 && md5sum --quiet -c /banc/nuit1.md5'
  fin_de_nuit 2
}
fin_de_nuit() { # <n° de nuit> : éteint, réveil demain 10 min avant le début
  local debut alarme attendu
  debut=$(dans 'jq -r .time_range.start /opt/aurion/config/aurion.json')
  attendu=$(( $(dans "date -d 'tomorrow $debut' +%s") - 600 ))
  eteint 330
  docker cp -q "$C:/banc/rtc/rtc0/wakealarm" "$W/$S.alarme"; alarme=$(cat "$W/$S.alarme")
  if (( ${alarme:-0} >= attendu - 5 && ${alarme:-0} <= attendu + 5 )); then ok "nuit $1 : réveil programmé demain, 10 min avant"
  else rate "nuit $1 : réveil programmé (${alarme:-aucun}, attendu $attendu)"; fi
}

# Sur demande (13 min) : autant de photos qu'une longue nuit, RAW et JPEG. La
# mémoire et les fichiers ouverts ne doivent pas grandir au fil des photos.
scenario_endurance() {
  demarrer neuf
  dans 'umount /mnt/capture; truncate -s 5G /banc/cle.img; mkfs.ext4 -qF -E root_owner=$(id -u pi):$(id -g pi) /banc/cle.img'
  attendre 40 "grande clé montée" "udevadm trigger; mountpoint -q /mnt/capture"
  regler 0.22
  dans "curl -fsS http://127.0.0.1:8080/api/config | jq '.capture.output_format=\"RawAndJpg\"' >/tmp/c.json; curl -fsS -X POST -H 'Content-Type: application/json' -d @/tmp/c.json http://127.0.0.1:8080/api/config" >/dev/null || rate "format RAW et JPEG"
  lancer_nuit
  local mesure='p=$(systemctl show -p MainPID --value aurion); echo "$(awk "/VmRSS/{print \$2}" /proc/$p/status) $(ls /proc/$p/fd | wc -l)"'
  sleep 60
  local m0 f0 mi _ m1 f1 n
  read -r m0 f0 < <(dans "$mesure")
  sleep 300
  read -r mi _ < <(dans "$mesure")
  sleep 300
  read -r m1 f1 < <(dans "$mesure"); n=$(photos)
  ok "$n photos ; mémoire $m0, $mi puis $m1 ko ; fichiers ouverts $f0 puis $f1"
  (( m1 < mi + 3000 )) || rate "la mémoire grandit"
  (( f1 <= f0 + 5 )) || rate "des fichiers restent ouverts"
  eteint 240
}

# ─── Lancement ───────────────────────────────────────────────
declare -A PIDS
for S in "${SCENARIOS[@]}"; do
  declare -F "scenario_$S" >/dev/null || { echo "Scénario inconnu : $S (${SCENARIOS[*]})"; exit 2; }
  ( set +e; C="$CID-$S"; "scenario_$S" ) &
  PIDS[$S]=$!
done
echecs=0
for S in "${SCENARIOS[@]}"; do wait "${PIDS[$S]}" || echecs=$((echecs + 1)); done
echo
[[ $echecs -eq 0 ]] && echo "Banc virtuel : tous les scénarios OK (${SCENARIOS[*]})" || { echo "Banc virtuel : $echecs scénario(s) en échec"; exit 1; }
