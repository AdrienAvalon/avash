#!/usr/bin/env bash
# Contrôle reproductible : scripts/authenticode-verifier.py accepte un binaire
# signé qui est exactement le binaire transmis, et refuse tout le reste.
#
# Sur un exécutable PE synthétique, signé ici par osslsigncode avec des
# certificats jetables (l'autorité de confiance est passée par
# AUTHENTICODE_CAFILE) :
#   - accepté : le binaire transmis, signé par le signataire attendu ;
#   - refusés : un octet du code modifié avant la signature, des octets
#     ajoutés avant la signature, un autre signataire, un fichier sans
#     signature, un non signé qui porte déjà une signature, une signature
#     altérée.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERIF="$PWD/scripts/authenticode-verifier.py"

if ! command -v osslsigncode >/dev/null 2>&1; then
  echo "  ⚠ osslsigncode absent (apt-get install osslsigncode) : contrôle non joué" >&2
  exit 77
fi

d="$(mktemp -d)"
trap 'rm -rf "$d"' EXIT
cd "$d"

# PE32+ minimal : en-tête DOS, en-tête PE, en-tête optionnel à 16 répertoires,
# aucune section, puis 1001 octets de « code » (longueur non multiple de 8,
# pour que la signature ajoute un alignement).
python3 -I - <<'PY'
import struct
dos = bytearray(64)
dos[0:2] = b"MZ"
struct.pack_into("<I", dos, 0x3C, 64)
coff = struct.pack("<HHIIIHH", 0x8664, 0, 0, 0, 0, 240, 0x22)
opt = bytearray(240)
struct.pack_into("<HBBIIIII", opt, 0, 0x20B, 14, 0, 0, 0, 0, 0x1000, 0x1000)
struct.pack_into("<Q", opt, 24, 0x140000000)
struct.pack_into("<II", opt, 32, 0x1000, 0x200)
struct.pack_into("<HHHHHH", opt, 40, 6, 0, 0, 0, 6, 0)
struct.pack_into("<IIII", opt, 52, 0, 0x1000, 0x200, 0)
struct.pack_into("<HH", opt, 68, 2, 0x8160)
struct.pack_into("<QQQQ", opt, 72, 0x100000, 0x1000, 0x100000, 0x1000)
struct.pack_into("<II", opt, 104, 0, 16)
entete = bytes(dos) + b"PE\0\0" + coff + bytes(opt)
corps = entete + b"\0" * (0x200 - len(entete)) + bytes((i * 7) % 251 for i in range(1001))
open("app.exe", "wb").write(corps)
modifie = bytearray(corps)
modifie[0x300] ^= 1
open("modifie.exe", "wb").write(bytes(modifie))
open("rallonge.exe", "wb").write(corps + b"\x90" * 16)
PY

certificat() { # <nom> <CN>
  openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/O=$2/CN=$2" \
    -keyout "$1.key" -out "$1.pem" >/dev/null 2>&1
}
certificat bon "SignPath Foundation"
certificat autre "Someone Else"
cat bon.pem autre.pem > autorites.pem

signer() { # <clé> <entrée> <sortie>
  osslsigncode sign -certs "$1.pem" -key "$1.key" -h sha256 -in "$2" -out "$3" >/dev/null
}
signer bon app.exe app-signe.exe
signer bon modifie.exe modifie-signe.exe
signer bon rallonge.exe rallonge-signe.exe
signer autre app.exe autre-signe.exe
python3 -I - <<'PY'
d = bytearray(open("app-signe.exe", "rb").read())
d[-40] ^= 0xFF
open("altere-signe.exe", "wb").write(bytes(d))
PY

export AUTHENTICODE_CAFILE="$d/autorites.pem"
echecs=0
attendu() { # <0|1> <libellé> <non signé> <signé>
  local code=0
  python3 -I "$VERIF" --signataire "SignPath Foundation" "$3" "$4" >/dev/null 2>&1 || code=1
  if [ "$code" -ne "$1" ]; then
    echo "  ✗ $2 : $([ "$1" -eq 0 ] && echo refusé || echo accepté)" >&2
    echecs=1
  fi
}
attendu 0 "binaire transmis, bon signataire" app.exe app-signe.exe
attendu 1 "octet du code modifié avant signature" app.exe modifie-signe.exe
attendu 1 "octets ajoutés avant signature" app.exe rallonge-signe.exe
attendu 1 "autre signataire" app.exe autre-signe.exe
attendu 1 "fichier non signé" app.exe app.exe
attendu 1 "non signé qui porte déjà une signature" app-signe.exe app-signe.exe
attendu 1 "signature altérée" app.exe altere-signe.exe

[ "$echecs" -eq 0 ] || exit 1
echo "  ✓ authenticode-verifier : accepte le binaire transmis signé par le bon signataire, refuse 6 substitutions"
