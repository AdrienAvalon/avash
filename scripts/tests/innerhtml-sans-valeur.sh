#!/usr/bin/env bash
# Garde : innerHTML, outerHTML et insertAdjacentHTML ne reçoivent que du HTML
# écrit dans le code (gabarits, icônes ic(), textes t()) ; toute autre valeur
# passe par textContent. L'auto-test prouve d'abord que la garde mord.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 -I scripts/tests/innerhtml-sans-valeur.py --auto-test
python3 -I scripts/tests/innerhtml-sans-valeur.py
