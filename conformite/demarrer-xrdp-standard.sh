#!/bin/sh
# Lance xrdp comme le fait l'unité systemd de Debian : sesman sous root, le
# service lui-même sous l'utilisateur `xrdp` (voir Containerfile.standard).
#
# Deux réglages de xrdp.ini se posent au lancement, pour qu'une seule image
# serve les trois conteneurs de test :
#   XRDP_COUCHE  security_layer : negotiate (défaut) ou rdp
#   XRDP_NIVEAU  crypt_level : high (défaut), medium, low, none ou fips
set -eu
sed -i \
  -e "s/^security_layer=.*/security_layer=${XRDP_COUCHE:-negotiate}/" \
  -e "s/^crypt_level=.*/crypt_level=${XRDP_NIVEAU:-high}/" \
  /etc/xrdp/xrdp.ini
mkdir -p /run/xrdp
chown xrdp:xrdp /run/xrdp
sh /usr/share/xrdp/socksetup
/usr/sbin/xrdp-sesman
exec runuser -u xrdp -- /usr/sbin/xrdp -n
