#!/usr/bin/env bash
# Contrôle reproductible : THIRD_PARTY_LICENSES, embarqué dans les binaires et
# les paquets, reprend les avis de licence de toutes les dépendances livrées
# (Rust et npm). Une dépendance ajoutée ou montée de version sans régénérer
# le fichier livrerait un binaire sans l'avis que sa licence exige.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 -I scripts/avis-licences.py --verifier
