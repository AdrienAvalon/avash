#!/usr/bin/env bash
# Les paquets portés (rdp-sidecar/vendor, test-rdp-server/vendor) contre
# crates.io : dit lesquels ont une version amont plus récente que celle portée.
#
# Un paquet porté ne remonte pas tout seul : Dependabot ne voit que les
# dépendances déclarées, jamais un répertoire vendor/. Sans ce relevé, l'amont
# avance en silence et la fusion de ses correctifs sur les nôtres devient de
# plus en plus lourde. Joué chaque semaine par le workflow Qualité ; rougit dès
# qu'un paquet est en retard, pour que ce soit une décision et non un oubli.
# Réseau nécessaire (index crates.io). Un paquet qui n'a pas pu être comparé
# (registre injoignable, sortie de `cargo info` illisible) fait sortir en 2 :
# le relevé ne dit « tous à la version amont » que s'il les a tous lus (garde
# scripts/tests/portes-amont-registre-injoignable.sh).
set -uo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

en_retard=0
illisibles=0
compares=0
erreurs="$(mktemp)"
trap 'rm -f "$erreurs"' EXIT
for manifeste in rdp-sidecar/vendor/*/Cargo.toml test-rdp-server/vendor/*/Cargo.toml; do
  [ -f "$manifeste" ] || continue
  nom="$(sed -n 's/^name *= *"\([^"]*\)".*/\1/p' "$manifeste" | head -1)"
  local_v="$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$manifeste" | head -1)"
  # Une seule requête par paquet ; son erreur est gardée pour être dite : un
  # relevé « illisible » sans raison ne se répare pas.
  # `--color never` : sous CARGO_TERM_COLOR=always (posé par les workflows),
  # la ligne « version: » sort colorée et ne se lit plus.
  fiche="$(cargo info --color never "$nom" 2>"$erreurs")" || true
  amont="$(sed -n 's/^version: *\([0-9][^ ]*\).*/\1/p' <<<"$fiche" | head -1)"
  if [ -z "$amont" ]; then
    printf '  ? %-22s %-10s (crates.io injoignable ou paquet inconnu)\n' "$nom" "$local_v"
    grep -v -E '^ *(Updating|Downloading|Downloaded|Locking|Blocking) ' "$erreurs" | head -5 | sed 's/^/      /'
    illisibles=$((illisibles + 1))
    continue
  fi
  # `cargo info` répond la version résolue ou, sans verrou, la plus récente ;
  # la mention « (latest X) » porte la plus récente quand elles diffèrent.
  derniere="$(sed -n 's/.*(latest \([0-9][^)]*\)).*/\1/p' <<<"$fiche" | head -1)"
  [ -n "$derniere" ] && amont="$derniere"
  compares=$((compares + 1))
  if [ "$amont" != "$local_v" ]; then
    printf '  ✗ %-22s porté %-10s amont %s\n' "$nom" "$local_v" "$amont"
    en_retard=1
  else
    printf '  ✓ %-22s %s\n' "$nom" "$local_v"
  fi
done

if [ "$illisibles" -ne 0 ] || [ "$compares" -eq 0 ]; then
  echo "✗ paquets portés : $illisibles paquet(s) non comparé(s), $compares comparé(s) : relevé incomplet, aucun verdict." >&2
  exit 2
fi
if [ "$en_retard" -ne 0 ]; then
  echo "✗ paquets portés : l'amont a avancé ; fusionner ses correctifs sur les nôtres (voir vendor/README.md), ou noter ici pourquoi on attend." >&2
  exit 1
fi
echo "✓ paquets portés : tous à la version amont courante"
