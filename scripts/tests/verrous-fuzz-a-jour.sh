#!/usr/bin/env bash
# Contrôle reproductible : les verrous des cibles de fuzzing (`fuzz/` et
# `fuzz/rdp/`) concordent avec les manifestes qu'ils décrivent. Ces cibles sont
# hors espace de travail et une PR les compile sans --locked : une dépendance
# ajoutée ou montée dans le cœur ou le processus RDP sans que ces verrous
# suivent ne se verrait qu'après la fusion, à la campagne de fuzzing de main,
# puis au job « Sécurité avant publication ».
#
# Appelé par check.sh, par le hook de pré-commit et par la CI.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

echecs=0
for manifeste in fuzz/Cargo.toml fuzz/rdp/Cargo.toml; do
  if ! sortie=$(cargo metadata --locked --format-version 1 --manifest-path "$manifeste" 2>&1 >/dev/null); then
    printf '%s\n' "$sortie" | tail -3 >&2
    echo "verrou en retard : ${manifeste%Cargo.toml}Cargo.lock (cargo update --manifest-path $manifeste, voir RELEASE.md)" >&2
    echecs=$((echecs + 1))
  fi
done
[ "$echecs" -eq 0 ] || exit 1
echo "verrous de fuzzing à jour"
