#!/usr/bin/env bash
# Contrôle reproductible : toute pré-version (1.2.0-rc.3, 0.6.0-pre.0) d'un
# verrou livré (Cargo.lock, rdp-sidecar/Cargo.lock) figure dans
# scripts/pre-versions-acceptees.txt, avec sa raison, et la liste ne garde
# aucune entrée qui ne sert plus.
#
# Une pré-version reçoit rarement un avis RustSec : ni cargo-audit ni
# cargo-deny ne signalent un défaut corrigé entre deux candidates. L'arrivée
# d'une nouvelle se décide donc à la relecture, et la liste dit ce qui se suit
# à la main. Le suffixe de construction (`+spec-1.1.0`) n'est pas une
# pré-version.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import re
import sys
import tomllib

acceptees = set()
for ligne in open("scripts/pre-versions-acceptees.txt", encoding="utf-8"):
    ligne = ligne.strip()
    if not ligne or ligne.startswith("#"):
        continue
    m = re.match(r"^(\S+) (\S+)\s+#\s*\S", ligne)
    if not m:
        print(f"  ✗ scripts/pre-versions-acceptees.txt : « {ligne} » sans raison", file=sys.stderr)
        sys.exit(1)
    acceptees.add((m.group(1), m.group(2)))

trouvees = set()
for verrou in ("Cargo.lock", "rdp-sidecar/Cargo.lock"):
    for p in tomllib.load(open(verrou, "rb"))["package"]:
        if "-" in p["version"].split("+", 1)[0]:
            trouvees.add((verrou, p["name"], p["version"]))

echecs = []
for verrou, nom, version in sorted(trouvees):
    if (verrou, nom) not in acceptees:
        echecs.append(f"{verrou} : {nom} {version} est une pré-version absente de scripts/pre-versions-acceptees.txt")
for verrou, nom in sorted(acceptees - {(v, n) for v, n, _ in trouvees}):
    echecs.append(f"scripts/pre-versions-acceptees.txt : {nom} n'est plus une pré-version de {verrou}, retirer l'entrée")
if echecs:
    for e in echecs:
        print(f"  ✗ {e}", file=sys.stderr)
    sys.exit(1)
print(f"  ✓ {len(trouvees)} pré-versions livrées, toutes listées avec leur raison")
PY
