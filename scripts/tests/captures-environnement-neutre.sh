#!/usr/bin/env bash
# Contrôle reproductible : les captures du README se prennent dans un
# environnement neutre, jamais sur la machine qui les lance.
#
# - Le sshd du harnais tourne sous le compte local : `E2E_NO_RDP=1` l'écarte,
#   la session vient du conteneur `app` (compte `alice`).
# - Les images de e2e/captures ne reçoivent rien de la machine qui construit
#   (ni COPY ni ADD) : tout vient des paquets de la distribution.
# - Les commandes tapées dans le terminal ne montrent ni date, ni heure, ni
#   noyau (partagé avec la machine hôte) : pas d'`uptime`, d'`uname`, de
#   `date`, de `ls -l`.
# - L'arborescence que montre le panneau SFTP porte une date fixe.
# - Ni nom de compte local (`userInfo`), ni trousseau de la machine (`secret-tool`).
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

echecs=0
ko() { echo "  ✗ $1" >&2; echecs=$((echecs + 1)); }

SCRIPT=scripts/captures-readme.sh
CONF=e2e/wdio.captures.conf.js
SPEC=e2e/captures/readme.spec.js

grep -q 'E2E_NO_RDP=1' "$SCRIPT" || ko "$SCRIPT ne pose pas E2E_NO_RDP=1 (sshd local sous le compte de la machine)"
grep -q 'unset WAYLAND_DISPLAY' "$SCRIPT" || ko "$SCRIPT ne retire pas WAYLAND_DISPLAY"
grep -q 'secret-tool' "$SCRIPT" && ko "$SCRIPT lit le trousseau de la machine"
for f in "$CONF" "$SPEC"; do
  grep -q 'userInfo' "$f" && ko "$f lit le nom du compte local"
  grep -q 'test-ssh' "$f" && ko "$f vise test-ssh, le sshd local du harnais"
done
for f in e2e/captures/Containerfile.*; do
  [ -f "$f" ] || { ko "aucun Containerfile dans e2e/captures"; break; }
  grep -Eq '^[[:space:]]*(COPY|ADD)[[:space:]]' "$f" && ko "$f copie un fichier de la machine qui construit"
done
# Le panneau SFTP affiche l'heure d'un fichier du jour : l'arborescence
# montrée porte une date fixe, pas celle de la construction de l'image.
grep -Eq 'touch -h -d "[0-9-]+ [0-9:]+"' e2e/captures/Containerfile.ssh \
  || ko "e2e/captures/Containerfile.ssh ne fixe pas la date de /srv/app (le panneau SFTP montrerait l'heure)"
# Les commandes tapées : la liste entre `for (const commande of [` et `])`.
commandes="$(sed -n '/for (const commande of \[/,/\])/p' "$SPEC")"
[ -n "$commandes" ] || ko "liste des commandes tapées introuvable dans $SPEC"
if printf '%s\n' "$commandes" | grep -Eq '"(uptime|uname|date|w|who|last)\b|ls -[a-zA-Z]*l'; then
  ko "une commande tapée dans $SPEC montre une date, une heure ou le noyau"
fi

[ "$echecs" -eq 0 ] || exit 1
echo "  ✓ captures : conteneurs neutres, ni compte local, ni trousseau, ni date"
