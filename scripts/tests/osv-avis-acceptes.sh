#!/usr/bin/env bash
# Contrôle reproductible : les fichiers osv-scanner.toml n'acceptent rien en
# douce. Chaque entrée porte une raison, et un avis qui n'est pas un simple
# « non maintenu » doit déjà être accepté dans un .cargo/audit.toml du dépôt,
# où vivent la justification complète et la condition de retrait.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 -I - <<'PY'
import pathlib
import re
import subprocess
import sys
import tomllib

suivis = subprocess.run(
    ["git", "ls-files", "--cached", "--others", "--exclude-standard"],
    check=True, capture_output=True, text=True,
).stdout.split("\n")
acceptes = set()
for f in suivis:
    if f.endswith(".cargo/audit.toml"):
        ignore = tomllib.loads(pathlib.Path(f).read_text()).get("advisories", {}).get("ignore", [])
        acceptes.update(ignore)

fautes = []
fichiers = [f for f in suivis if f.endswith("osv-scanner.toml")]
for f in fichiers:
    for e in tomllib.loads(pathlib.Path(f).read_text()).get("IgnoredVulns", []):
        ident, raison = e.get("id", ""), e.get("reason", "").strip()
        if not re.fullmatch(r"(RUSTSEC|GHSA)-[0-9A-Za-z-]+", ident):
            fautes.append(f"{f} : identifiant invalide « {ident} »")
        if len(raison) < 20:
            fautes.append(f"{f} : {ident} sans raison")
        if "non maintenu" not in raison and ident not in acceptes:
            fautes.append(f"{f} : {ident} n'est accepté dans aucun .cargo/audit.toml")
if not fichiers:
    fautes.append("aucun osv-scanner.toml trouvé")
for x in fautes:
    print(x, file=sys.stderr)
if fautes:
    sys.exit(1)
print(f"{len(fichiers)} fichiers osv-scanner.toml accordés aux avis acceptés")
PY
