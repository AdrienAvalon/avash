#!/usr/bin/env bash
# Régénère les certificats de test du processus RDP, sous des noms fictifs et
# des dates de validité fixes (du 1er janvier 2030 au 1er janvier 2040), pour
# que rien dans ces fichiers ne dépende du moment où ils ont été produits :
#
# - rdp-sidecar/src/tls_epingle_cert_test.der : certificat RSA-2048 auto-signé
#   `CN=avash-test-vnc`, lu par les tests de vnc_tls.rs ;
# - rdp-sidecar/src/securite_standard_chaine_x509_test.bin : chaîne
#   `X509_CERTIFICATE_CHAIN` à la forme de celle d'un serveur de terminaux
#   Windows (version 0x80000002, « temporaire », deux certificats, seize
#   octets de remplissage final). L'autorité `CN=autorite.essai.invalid` signe
#   `CN=essai.invalid`, clés RSA-2048 ; la clé publique du dernier certificat
#   est déclarée sous `shaWithRSAEncryption` (1.3.14.3.2.15) comme le font ces
#   serveurs, ce qui casse sa signature : la lecture ne la vérifie pas.
#
# Les clés sont tirées au hasard à chaque passage. Ensuite, dans rdp-sidecar/ :
# `AVASH_ECRIRE_GRAINES=1 cargo test graines` recopie la chaîne dans
# fuzz/seeds/securite_standard/. Exige OpenSSL 3.4 ou plus (`-not_before`).
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

DEBUT=20300101000000Z
FIN=20400101000000Z
SRC=rdp-sidecar/src
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

openssl req -x509 -newkey rsa:2048 -nodes -keyout "$tmp/vnc.key" \
  -subj /CN=avash-test-vnc -not_before "$DEBUT" -not_after "$FIN" \
  -outform DER -out "$SRC/tls_epingle_cert_test.der" 2>/dev/null

openssl req -x509 -newkey rsa:2048 -nodes -keyout "$tmp/ac.key" \
  -subj /CN=autorite.essai.invalid -not_before "$DEBUT" -not_after "$FIN" \
  -addext basicConstraints=critical,CA:TRUE \
  -addext subjectKeyIdentifier=hash -addext authorityKeyIdentifier=none \
  -out "$tmp/ac.pem" 2>/dev/null
openssl req -new -newkey rsa:2048 -nodes -keyout "$tmp/feuille.key" \
  -subj /CN=essai.invalid -out "$tmp/feuille.csr" 2>/dev/null
printf 'subjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid\n' >"$tmp/ext"
openssl x509 -req -in "$tmp/feuille.csr" -CA "$tmp/ac.pem" -CAkey "$tmp/ac.key" \
  -set_serial 2 -not_before "$DEBUT" -not_after "$FIN" -extfile "$tmp/ext" \
  -outform DER -out "$tmp/feuille.der" 2>/dev/null
openssl x509 -in "$tmp/ac.pem" -outform DER -out "$tmp/ac.der"

python3 -I - "$tmp/ac.der" "$tmp/feuille.der" "$SRC/securite_standard_chaine_x509_test.bin" <<'EOF'
import struct, sys

ac = open(sys.argv[1], "rb").read()
feuille = bytearray(open(sys.argv[2], "rb").read())
# AlgorithmIdentifier rsaEncryption (1.2.840.113549.1.1.1, paramètre NULL)
# remplacé par shaWithRSAEncryption (1.3.14.3.2.15) : quatre octets de moins.
rsa = bytes.fromhex("300d06092a864886f70d0101010500")
sha = bytes.fromhex("300906052b0e03020f0500")
assert feuille.count(rsa) == 1
pos = feuille.index(rsa)
spki = pos - 4  # SEQUENCE de la clé publique, longueur sur deux octets
for entete in (0, 4, spki):
    assert feuille[entete : entete + 2] == b"\x30\x82"
    (longueur,) = struct.unpack_from(">H", feuille, entete + 2)
    struct.pack_into(">H", feuille, entete + 2, longueur - (len(rsa) - len(sha)))
feuille[pos : pos + len(rsa)] = sha

chaine = struct.pack("<II", 0x80000002, 2)
for der in (ac, bytes(feuille)):
    chaine += struct.pack("<I", len(der)) + der
chaine += bytes(16)
open(sys.argv[3], "wb").write(chaine)
EOF
