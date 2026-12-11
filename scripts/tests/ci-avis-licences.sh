#!/usr/bin/env bash
# Contrôle reproductible : la chaîne d'intégration vérifie que
# THIRD_PARTY_LICENSES suit les verrous. check.sh le fait déjà, mais une
# montée de dépendance ouverte par un robot ne passe pas par check.sh : sans
# ce contrôle dans la CI, le fichier livré prend du retard sans alerte.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

if ! grep -qE '^\s+scripts/tests/avis-licences-a-jour\.sh\s*$' .github/workflows/ci.yml; then
  echo "ci.yml n'appelle pas scripts/tests/avis-licences-a-jour.sh" >&2
  exit 1
fi
echo "la CI vérifie les avis de licence"
