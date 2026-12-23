#!/usr/bin/env bash
# Contrôle reproductible : chaque garde de scripts/tests/ est appelée par
# scripts/gardes.sh ou par un workflow, donc jouée en CI.
#
# Appelée du seul check.sh, une garde ne tourne que sur la machine de qui la
# lance : une pull request qui retire ce qu'elle protège passerait au vert.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# Une ligne de commentaire qui cite une garde n'est pas un appel.
appels="$(grep -hv '^[[:space:]]*#' scripts/gardes.sh .github/workflows/*.yml)"
oubliees=0
for garde in scripts/tests/*.sh; do
  nom="$(basename "$garde")"
  if [[ "$appels" != *"scripts/tests/$nom"* ]]; then
    echo "  ✗ $garde : ni scripts/gardes.sh ni un workflow ne l'appelle" >&2
    oubliees=1
  fi
done
[ "$oubliees" -eq 0 ] || exit 1
echo "✓ chaque garde de scripts/tests/ est jouée en CI"
