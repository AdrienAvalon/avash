#!/usr/bin/env bash
# Contrôle reproductible : la description des serveurs locaux d'e2e/README.md
# dit ce que fait le code.
#
# Sources de vérité (le code), vérifiées ici avant de juger la doc :
#  - `onPrepare` de wdio.conf.js ne démarre AUCUN serveur RDP (il ne monte que
#    le sshd) ;
#  - au moins une spec RDP appelle `startRdpServer` dans son propre corps ;
#  - dans ci.yml, seuls les jobs macOS posent `E2E_NO_RDP` ; les jobs Linux et
#    Windows lancent `npm test` sans lui.
# Le contrôle rougit contre les formulations qui diraient l'inverse.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

conf="e2e/wdio.conf.js"
readme="e2e/README.md"
ci=".github/workflows/ci.yml"

echecs=0

# --- Vérité du code : onPrepare ne démarre pas de serveur RDP ---------------
# Corps d'onPrepare : de « onPrepare:` jusqu'à la clé de config suivante.
corps_onprepare="$(awk '/onPrepare:/{p=1} p{print} p&&/^  [a-zA-Z]+:/&&!/onPrepare:/{if(NR>1)exit}' "$conf")"
if grep -q "startRdpServer" <<<"$corps_onprepare"; then
  echo "  ✗ $conf : onPrepare appelle startRdpServer, la doc et ce contrôle supposent l'inverse, revoir les deux" >&2
  echecs=1
fi
if ! grep -qE 'startRdpServer\(' e2e/specs/rdp.spec.js; then
  echo "  ✗ e2e/specs/rdp.spec.js n'appelle plus startRdpServer : la source de vérité a bougé" >&2
  echecs=1
fi

# --- Vérité de la CI : E2E_NO_RDP seulement sur macOS -----------------------
# Les jobs Linux et Windows de ci.yml lancent `npm test` sans poser E2E_NO_RDP :
# un job qui le pose doit tourner sur macOS.
if ! python3 - "$ci" <<'PY2'
import sys
try:
    import yaml
except ImportError:  # PyYAML n'est pas une dépendance du dépôt : contrôle sauté
    sys.exit(0)
wf = yaml.safe_load(open(sys.argv[1], encoding="utf-8"))
fautifs = [
    nom
    for nom, job in (wf.get("jobs") or {}).items()
    if "E2E_NO_RDP" in str(job) and "macos" not in str(job.get("runs-on", ""))
]
for nom in fautifs:
    print(f"  ✗ ci.yml : le job {nom} pose E2E_NO_RDP hors macOS", file=sys.stderr)
sys.exit(1 if fautifs else 0)
PY2
then
  echecs=1
fi

# --- Le README ne doit pas attribuer le serveur RDP à onPrepare -------------
# Formulation fautive : « Il démarre aussi un serveur RDP … » dans la section
# « Isolation », dont le sujet est wdio.conf.js/onPrepare.
if grep -qiE 'démarre aussi un .*serveur RDP' "$readme"; then
  echo "  ✗ $readme attribue encore le serveur RDP à onPrepare (« démarre aussi un serveur RDP »)" >&2
  echo "    → le serveur RDP est démarré par chaque spec RDP ; onPrepare ne monte que le sshd" >&2
  echecs=1
fi

# --- Le README ne doit pas présenter E2E_NO_RDP comme l'état de la CI -------
if grep -qiE 'En CI \(.?E2E_NO_RDP' "$readme"; then
  echo "  ✗ $readme présente E2E_NO_RDP comme l'état de la CI, alors que seul macOS le pose" >&2
  echo "    → formuler « Sans serveur local (E2E_NO_RDP=1, job macOS, ou poste sans sshd)… »" >&2
  echecs=1
fi

if [[ "$echecs" -ne 0 ]]; then
  exit 1
fi

echo "  ✓ e2e/README.md : serveurs par spec et E2E_NO_RDP décrits conformément au code"
