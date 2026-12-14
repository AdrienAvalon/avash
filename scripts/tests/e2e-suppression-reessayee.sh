#!/usr/bin/env bash
# Garde : dans la suite bout en bout, un dossier qu'un processus peut encore
# tenir se supprime par supprimerDossier() (e2e/specs/helpers.js), jamais par
# `rmSync(..., { maxRetries })`. Sous Windows, le retrait d'un dossier encore
# ouvert échoue en `EBUSY`, et la version synchrone de Node ne réessaie pas
# sur ce code (sa boucle ne vaut que pour ENOTEMPTY, EEXIST et EPERM) : le
# `maxRetries` y promet une attente qui n'a jamais lieu.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fautes=$(grep -rnE 'rmSync\([^)]*maxRetries' e2e --include=*.js --include=*.mjs | grep -v node_modules || true)
if [ -n "$fautes" ]; then
  echo "  ✗ rmSync avec maxRetries ne réessaie pas sur EBUSY : utiliser supprimerDossier()" >&2
  printf '    %s\n' "$fautes" >&2
  exit 1
fi
grep -q 'export async function supprimerDossier' e2e/specs/helpers.js \
  || { echo "  ✗ supprimerDossier() absente de e2e/specs/helpers.js" >&2; exit 1; }
grep -qE 'await rm\([^)]*maxRetries' e2e/specs/helpers.js \
  || { echo "  ✗ supprimerDossier() ne passe plus par la suppression asynchrone qui réessaie" >&2; exit 1; }
echo "  ✓ suppressions bout en bout réessayées sur EBUSY"
