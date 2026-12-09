#!/usr/bin/env bash
# Garde : les binaires Linux publiés démarrent sur la base la plus ancienne
# annoncée (RELEASE.md : Debian 12, Ubuntu 22.04).
#
#   scripts/tests/release-linux-base-glibc.sh [racine du dépôt]
#
# Un binaire lie les versions de symboles de la glibc de l'image qui le
# construit. Construit sur ubuntu-24.04, le processus RDP exigeait
# GLIBC_2.38 : sous Ubuntu 22.04 ou Debian 12, la fenêtre s'ouvrait et aucune
# connexion RDP ni VNC n'aboutissait. On vérifie :
#   1. le job `build` de release.yml construit Linux sur ubuntu-22.04 ;
#   2. il passe l'interface, le processus RDP et le .deb à verifier-glibc.sh ;
#   3. verifier-glibc.sh refuse bien un binaire au-delà du plafond, et
#      l'accepte sous un plafond assez haut (la garde ne doit pas être muette).
set -euo pipefail
ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
WF="$ROOT/.github/workflows/release.yml"
SCRIPT="$ROOT/scripts/verifier-glibc.sh"
echec=0
ko() { echo "  ✗ $*"; echec=1; }

python3 - "$WF" <<'PY' || echec=1
import sys, yaml
wf = yaml.safe_load(open(sys.argv[1], encoding="utf-8"))
build = wf["jobs"]["build"]
linux = [m for m in build["strategy"]["matrix"]["include"] if m.get("nom") == "linux"]
ok = True
if len(linux) != 1 or linux[0].get("os") != "ubuntu-22.04":
    print(f"  ✗ release.yml : Linux construit sur {[m.get('os') for m in linux]}, attendu ubuntu-22.04")
    ok = False
runs = [s.get("run", "") for s in build["steps"] if "verifier-glibc.sh" in s.get("run", "")]
if len(runs) != 1:
    print("  ✗ release.yml : aucune étape n'appelle scripts/verifier-glibc.sh")
    ok = False
else:
    for attendu in ("target/release/avash-ui", "crates/avash-ui/binaries/avash-rdp-", "bundle/deb/*.deb"):
        if attendu not in runs[0]:
            print(f"  ✗ release.yml : verifier-glibc.sh ne vérifie pas {attendu}")
            ok = False
sys.exit(0 if ok else 1)
PY

# Un binaire du système lie forcément la glibc : refusé sous un plafond
# minuscule, accepté sous un plafond démesuré.
binaire=$(command -v sh)
binaire=$(readlink -f "$binaire")
if bash "$SCRIPT" --plafond 2.0 "$binaire" >/dev/null 2>&1; then
  ko "verifier-glibc.sh accepte $binaire sous le plafond 2.0"
fi
if ! bash "$SCRIPT" --plafond 99.0 "$binaire" >/dev/null 2>&1; then
  ko "verifier-glibc.sh refuse $binaire sous le plafond 99.0"
fi

[ "$echec" = 0 ] && echo "  ✓ binaires Linux publiés vérifiés contre la glibc d'Ubuntu 22.04"
exit "$echec"
