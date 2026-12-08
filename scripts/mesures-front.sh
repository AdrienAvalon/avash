#!/usr/bin/env bash
# Point d'entrée court vers le banc de mesures (scripts/banc.mjs, e2e/banc/),
# qui mesure le démarrage, la frappe, le débit du terminal, dix sessions mixtes
# et le bureau à distance, sous Linux comme sous Windows, et compare deux
# versions. Ce script rend une ligne de base de l'arbre courant, jeu rapide.
#
# Usage : scripts/mesures-front.sh [options de scripts/banc.mjs]
set -euo pipefail
cd "$(dirname "$0")/.."
exec node scripts/banc.mjs --jeu rapide --repetitions 1 "$@"
