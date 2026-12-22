# Faux Raspberry Pi : Debian (la même que Raspberry Pi OS) avec un vrai systemd
# et un vrai sudo ; caméra, Wi-Fi et clé USB simulés (dossier faux/).
ARG BASE=debian:trixie-slim
FROM $BASE
RUN apt-get update \
 && apt-get install -y --no-install-recommends systemd systemd-sysv sudo openssl curl util-linux e2fsprogs dosfstools jq procps \
 && rm -rf /var/lib/apt/lists/* \
 && systemctl mask systemd-networkd systemd-resolved systemd-timesyncd getty.target console-getty.service \
 && useradd -m -s /bin/bash pi && groupadd -f render
COPY faux/ /usr/local/bin/
COPY ciel.jpg /banc/ciel.jpg
COPY NetworkManager.service partage.service /etc/systemd/system/
RUN chmod 0755 /usr/local/bin/* && systemctl enable NetworkManager.service partage.service
STOPSIGNAL SIGRTMIN+3
# systemd répond : le faux Pi est démarré
HEALTHCHECK --interval=60s --timeout=10s --start-period=30s CMD systemctl show-environment >/dev/null || exit 1
# Sans droits par défaut. systemd (PID 1) a besoin de root : banc.sh le demande
# explicitement, avec "docker run --user root".
USER pi
CMD ["/sbin/init"]
