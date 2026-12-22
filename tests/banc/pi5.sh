#!/bin/bash
# Fausse horloge de Raspberry Pi 5 (service banc-pi5) : heure et alarme de
# réveil. L'alarme est gardée dans /banc/rtc, lisible une fois le Pi éteint.
set -e
mkdir -p /banc/rtc/rtc0
printf 'Raspberry Pi 5 Model B Rev 1.0\0' >/banc/modele
[[ -e /banc/rtc/rtc0/wakealarm ]] || : >/banc/rtc/rtc0/wakealarm
if [[ -d /sys/class/rtc ]]; then
  mount --bind /banc/rtc /sys/class/rtc
else
  mount -t tmpfs tmpfs /sys/class && mkdir /sys/class/rtc && mount --bind /banc/rtc /sys/class/rtc
fi
heure() { date +%s >/banc/rtc/heure && mv /banc/rtc/heure /banc/rtc/rtc0/since_epoch; }
heure
# « Le lendemain soir » : la plage suit l'heure du démarrage (en minutes)
if [[ -e /banc/plage ]]; then
  read -r debut fin </banc/plage
  c=/opt/aurion/config/aurion.json
  jq --arg d "$(date -d "+$debut min" +%H:%M:%S)" --arg f "$(date -d "+$fin min" +%H:%M:%S)" \
    '.time_range={start:$d,end:$f,duration_hours:null}' "$c" >/tmp/plage.json && cat /tmp/plage.json >"$c"
fi
systemd-notify --ready
while sleep 1; do heure; done
