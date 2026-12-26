#!/usr/bin/env bash
# Contrôle reproductible : la chaîne d'intégration vérifie que
# THIRD_PARTY_LICENSES suit les verrous. check.sh le fait déjà, mais une
# montée de dépendance ouverte par un robot ne passe pas par check.sh : sans
# ce contrôle dans la CI, le fichier livré prend du retard sans alerte.
#
# Le script d'avis lit les sources hors ligne : la CI doit donc télécharger les
# dépendances de chaque projet Cargo qu'il parcourt (`RACINES_RUST` de
# scripts/avis-licences.py), aux deux endroits où il tourne : l'étape des
# licences et le job des gardes. Un projet ajouté au script sans son
# téléchargement ne rougirait qu'en CI.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

if ! grep -qE '^\s+scripts/tests/avis-licences-a-jour\.sh\s*$' .github/workflows/ci.yml; then
  echo "ci.yml n'appelle pas scripts/tests/avis-licences-a-jour.sh" >&2
  exit 1
fi

python3 - <<'PY'
import pathlib
import re
import sys

script = pathlib.Path("scripts/avis-licences.py").read_text(encoding="utf-8")
bloc = re.search(r"^RACINES_RUST = \{\n(.*?)^\}", script, re.S | re.M)
if not bloc:
    sys.exit("scripts/avis-licences.py : RACINES_RUST introuvable, ce contrôle ne sait plus quels projets sont lus")
racines = re.findall(r'^\s+"([^"]+)":', bloc.group(1), re.M)
if "." not in racines or len(racines) < 2:
    sys.exit(f"scripts/avis-licences.py : RACINES_RUST lu de travers ({racines})")

ci = pathlib.Path(".github/workflows/ci.yml").read_text(encoding="utf-8")
echecs = []
for racine in racines:
    ligne = "cargo fetch --locked" if racine == "." else f"cargo fetch --locked --manifest-path {racine}/Cargo.toml"
    fois = len(re.findall(rf"^\s+{re.escape(ligne)}\s*$", ci, re.M))
    if fois < 2:
        echecs.append(f"ci.yml : « {ligne} » attendu avant l'avis des licences et avant les gardes, trouvé {fois} fois")
for e in echecs:
    print(e, file=sys.stderr)
if echecs:
    sys.exit(1)
print(f"la CI vérifie les avis de licence, dépendances téléchargées pour {len(racines)} projets")
PY
