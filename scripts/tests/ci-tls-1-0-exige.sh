#!/usr/bin/env bash
# Contrôle reproductible : sous Windows et macOS, les tests du processus RDP
# jouent le plancher TLS du chemin hérité au lieu de le sauter.
#
# `tls_herite::tests::le_chemin_herite_refuse_un_serveur_limite_a_tls_1_0` ne
# mord que là où la pile TLS du système sert encore TLS 1.0 (SChannel, Secure
# Transport) ; ailleurs il se dit « non joué » et passe. Les jobs Windows et
# macOS de ci.yml posent donc `AVASH_EXIGER_TLS_1_0` sur l'étape qui lance
# `cargo test` dans rdp-sidecar : un saut y devient un échec.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import sys

import yaml

with open(".github/workflows/ci.yml", encoding="utf-8") as f:
    ci = yaml.safe_load(f)

echecs = []
vus = set()
for nom, job in ci["jobs"].items():
    systeme = str(job.get("runs-on", ""))
    plateforme = next((p for p in ("windows", "macos") if p in systeme), None)
    if plateforme is None:
        continue
    for etape in job.get("steps", []):
        script = etape.get("run", "")
        if etape.get("working-directory") != "rdp-sidecar" or "cargo test" not in script:
            continue
        vus.add(plateforme)
        env = {**job.get("env", {}), **etape.get("env", {})}
        if str(env.get("AVASH_EXIGER_TLS_1_0", "")) != "1":
            echecs.append(
                f"{nom} / {etape.get('name', '?')} : cargo test du processus RDP "
                "sans AVASH_EXIGER_TLS_1_0=\"1\""
            )

for p in ("windows", "macos"):
    if p not in vus:
        echecs.append(f"aucun job {p} ne lance cargo test dans rdp-sidecar")

if echecs:
    for e in echecs:
        print(f"  ✗ {e}", file=sys.stderr)
    sys.exit(1)
print("  ✓ Windows et macOS exigent le test du plancher TLS 1.0")
PY
