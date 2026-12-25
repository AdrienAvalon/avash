#!/usr/bin/env bash
# Contrôle reproductible : scripts/conformite-sshd.sh ne passe à sudo que des
# variables nommées. Une ligne de commande se lit dans `ps` et sudo la
# journalise : un jeton de l'environnement de l'appelant finirait dans les
# journaux du système. Joué avec de faux sudo, podman, ssh et ssh-keygen.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
d="$(mktemp -d)"
trap 'rm -rf "$d"' EXIT
mkdir "$d/bin"
printf '#!/bin/sh\nprintf "%%s\\n" "$@" >> "%s/recu"\n' "$d" > "$d/bin/sudo"
printf '#!/bin/sh\nexit 0\n' > "$d/bin/podman"
# shellcheck disable=SC2016  # $a est celui du faux programme
printf '#!/bin/sh\nfor a; do case "$a" in */cle) : > "$a"; echo cle > "$a.pub";; esac; done\n' > "$d/bin/ssh-keygen"
chmod 755 "$d"/bin/*
if ! PATH="$d/bin:$PATH" TMPDIR="$d" MOTEUR=podman JETON_D_ESSAI=ne-doit-pas-sortir \
     scripts/conformite-sshd.sh up > "$d/sortie" 2>&1; then
  echo "  ✗ conformite-sshd.sh up échoue avec les faux programmes :" >&2; cat "$d/sortie" >&2; exit 1
fi
# Non-vacuité : les commandes passent bien par le faux sudo, avec PATH.
grep -q '^PATH=' "$d/recu" || { echo "  ✗ rien n'est passé par sudo : garde à revoir" >&2; exit 1; }
if grep -q 'ne-doit-pas-sortir' "$d/recu"; then
  echo "  ✗ conformite-sshd.sh passe tout l'environnement à sudo, jetons compris" >&2; exit 1
fi
echo "  ✓ conformite-sshd.sh ne passe à sudo que des variables nommées"
