#!/usr/bin/env bash
# Garde : chaque phrase française du Rust qui peut atteindre l'utilisateur a sa
# traduction dans web/messages-coeur-en.ts, et chaque entrée de ce dictionnaire
# correspond encore à une phrase. L'auto-test prouve d'abord que la garde mord.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 -I scripts/tests/messages-coeur-traduits.py --auto-test
python3 -I scripts/tests/messages-coeur-traduits.py
