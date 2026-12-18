#!/usr/bin/env bash
# Contrôle reproductible : le palier rapide refuse une référence qui ne
# désigne aucun commit.
#
# `scripts/verif-rapide.sh --depuis <réf>` ne joue que les zones touchées
# depuis la référence. Si elle ne se résout pas (faute de frappe, branche
# jamais récupérée), `git diff` ne liste rien : sans contrôle, le palier
# répondrait « rien à vérifier » et sortirait vert sans avoir rien joué.
#
# Le script est copié dans un dépôt jetable, à un commit, sans rien d'autre :
# une référence inconnue doit rendre 2 et le dire ; la référence connue, sur
# un arbre propre, rend 0 sans rien lancer.
set -euo pipefail
RACINE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
bac="$(mktemp -d)"
trap 'rm -rf "$bac"' EXIT

mkdir -p "$bac/scripts"
cp "$RACINE/scripts/verif-rapide.sh" "$bac/scripts/"
git -C "$bac" init -q
git -C "$bac" -c user.name=essai -c user.email=essai@exemple.invalid -c commit.gpgsign=false \
  -c core.hooksPath=/dev/null add -A
git -C "$bac" -c user.name=essai -c user.email=essai@exemple.invalid -c commit.gpgsign=false \
  -c core.hooksPath=/dev/null commit -q -m essai

code=0
sortie="$("$bac/scripts/verif-rapide.sh" --depuis refs/heads/n-existe-pas 2>&1)" || code=$?
if [ "$code" != 2 ] || ! grep -q "ne désigne aucun commit" <<<"$sortie"; then
  echo "  ✗ une référence inconnue ne fait pas échouer le palier rapide (code $code) : $sortie" >&2
  exit 1
fi
code=0
sortie="$("$bac/scripts/verif-rapide.sh" --depuis HEAD 2>&1)" || code=$?
if [ "$code" != 0 ] || ! grep -q "rien à vérifier" <<<"$sortie"; then
  echo "  ✗ la référence connue, sur un arbre propre, ne rend pas « rien à vérifier » (code $code) : $sortie" >&2
  exit 1
fi
echo "  ✓ palier rapide : référence inconnue refusée, arbre propre reconnu"
