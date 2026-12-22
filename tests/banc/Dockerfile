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
CMD ["/sbin/init"]
