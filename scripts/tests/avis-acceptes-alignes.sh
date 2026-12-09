#!/usr/bin/env bash
# Garde : scripts/avis-acceptes.json dit exactement les avis que les outils
# acceptent, ni plus ni moins.
#
#   scripts/tests/avis-acceptes-alignes.sh [racine du dépôt]
#
# Ce fichier est la source du document VEX publié avec chaque release. Les
# outils, eux, lisent .cargo/audit.toml, rdp-sidecar/.cargo/audit.toml, les
# deux deny.toml et scripts/npm-audit-acceptes.txt. Un avis accepté dans une
# liste et absent du fichier serait passé sous silence dans le rapport ; un
# avis du fichier qu'aucune liste n'accepte y figurerait à tort. Chaque avis
# porte aussi un statut et une justification OpenVEX valides, et une
# explication.
set -euo pipefail
ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"

python3 - "$ROOT" <<'PY'
import json, re, sys, tomllib
racine = sys.argv[1]
ok = True
def ko(m):
    global ok
    print(f"  ✗ {m}")
    ok = False

outils = set()
for f in (".cargo/audit.toml", "rdp-sidecar/.cargo/audit.toml", "deny.toml", "rdp-sidecar/deny.toml"):
    with open(f"{racine}/{f}", "rb") as fd:
        outils |= set(tomllib.load(fd).get("advisories", {}).get("ignore", []))
with open(f"{racine}/scripts/npm-audit-acceptes.txt", encoding="utf-8") as fd:
    outils |= {m.group(0) for l in fd if (m := re.match(r"GHSA-[0-9a-z-]+", l))}

avis = json.load(open(f"{racine}/scripts/avis-acceptes.json", encoding="utf-8"))["avis"]
ids = [a["id"] for a in avis]
if len(ids) != len(set(ids)):
    ko("avis-acceptes.json : un avis figure deux fois")
for i in sorted(outils - set(ids)):
    ko(f"{i} est accepté par un outil mais absent de scripts/avis-acceptes.json")
for i in sorted(set(ids) - outils):
    ko(f"{i} est dans scripts/avis-acceptes.json mais aucun outil ne l'accepte")

STATUTS = {"not_affected", "affected", "fixed", "under_investigation"}
JUSTIFICATIONS = {
    "component_not_present", "vulnerable_code_not_present",
    "vulnerable_code_not_in_execute_path",
    "vulnerable_code_cannot_be_controlled_by_adversary",
    "inline_mitigations_already_exist",
}
for a in avis:
    if a.get("statut") not in STATUTS:
        ko(f"{a['id']} : statut OpenVEX inconnu ({a.get('statut')})")
    if a.get("statut") == "not_affected" and a.get("justification") not in JUSTIFICATIONS:
        ko(f"{a['id']} : justification OpenVEX inconnue ({a.get('justification')})")
    for champ in ("paquet", "composant", "explication"):
        if not str(a.get(champ, "")).strip():
            ko(f"{a['id']} : champ « {champ} » vide")
if ok:
    print(f"  ✓ {len(ids)} avis acceptés, les mêmes dans les outils et dans le fichier du rapport")
sys.exit(0 if ok else 1)
PY
