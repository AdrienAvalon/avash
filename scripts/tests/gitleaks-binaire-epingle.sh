#!/usr/bin/env bash
# Contrôle reproductible : chaque étape gitleaks-action fixe la version du
# binaire qu'elle télécharge, la même partout. L'action est épinglée sur son
# commit, mais le binaire qu'elle télécharge dépend sinon d'une valeur codée
# dans l'action, invisible dans le dépôt et changée sans le dire par une
# montée de l'action. La porte de publication (release.yml, job securite)
# repose sur ce binaire. GITLEAKS_VERSION rend la version visible et relue ;
# l'action ne vérifie aucune empreinte du binaire, limite connue.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import glob
import re
import sys

import yaml

echecs, versions = [], {}
for chemin in sorted(glob.glob(".github/workflows/*.yml")):
    wf = yaml.safe_load(open(chemin, encoding="utf-8"))
    for nom_job, job in (wf.get("jobs") or {}).items():
        for etape in job.get("steps") or []:
            if not str(etape.get("uses", "")).startswith("gitleaks/gitleaks-action@"):
                continue
            lieu = f"{chemin.split('/')[-1]}:{nom_job}"
            v = str((etape.get("env") or {}).get("GITLEAKS_VERSION", ""))
            if not re.fullmatch(r"\d+\.\d+\.\d+", v):
                echecs.append(f"{lieu} : GITLEAKS_VERSION absent ou non exact ({v or 'aucun'})")
            else:
                versions[lieu] = v
if not versions and not echecs:
    echecs.append("aucune étape gitleaks-action trouvée")
if len(set(versions.values())) > 1:
    echecs.append("versions de gitleaks divergentes : " + ", ".join(f"{v} ({l})" for l, v in versions.items()))

if echecs:
    for e in echecs:
        print(f"  ✗ {e}", file=sys.stderr)
    sys.exit(1)
print(f"  ✓ gitleaks {next(iter(versions.values()))} fixé sur {len(versions)} étape(s)")
PY
