#!/usr/bin/env bash
# Garde : chaque release publie un rapport de vérification fait de contrôles
# qui ont réellement tourné, et ces contrôles savent refuser.
#
#   scripts/tests/release-rapport-verification.sh [racine du dépôt]
#
# Côté release.yml :
#   1. le job `build` passe ses binaires à scripts/durcissement.py ;
#   2. `verification` ouvre les paquets, n'a ni secret ni environnement ;
#   3. `antivirus` ne voit que la clé VirusTotal et ne peut que lire le dépôt ;
#   4. `publier` attend les deux, joint le rapport à la release, l'ajoute à
#      SHA256SUMS et aux sujets de l'attestation.
#   4 bis. l'étape des alertes d'analyse de code, jouée avec un `gh` factice,
#      rougit sur une alerte ouverte, sur un `gh` en échec et sur une réponse
#      illisible : une API muette ne vaut jamais « 0 alerte » ;
# Côté scripts (la garde ne doit pas être muette) :
#   5. durcissement.py refuse un binaire à pile exécutable ;
#   6. verifier-paquets.py refuse un paquet sans les binaires d'Avash ;
#   7. virustotal.py, sans clé, dit « non soumis » et ne bloque pas ; une
#      réponse coupée en route non plus ;
#   8. rapport-verification.py écrit les trois fichiers, et refuse des
#      paquets qui ne sont pas ceux de SHA256SUMS.
set -euo pipefail
ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
S="$ROOT/scripts"
echec=0
ko() { echo "  ✗ $*"; echec=1; }

python3 - "$ROOT/.github/workflows/release.yml" <<'PY' || echec=1
import sys, yaml
texte = open(sys.argv[1], encoding="utf-8").read()
jobs = yaml.safe_load(texte)["jobs"]
ok = True
def ko(m):
    global ok
    print(f"  ✗ release.yml : {m}")
    ok = False
def runs(job):
    return "\n".join(s.get("run", "") for s in jobs[job]["steps"])
def brut(job):
    # Le texte du job, pour y chercher les secrets (yaml les a déjà lus).
    debut = texte.index(f"\n  {job}:\n")
    suite = [texte.find(f"\n  {j}:\n", debut + 1) for j in jobs if j != job]
    fins = [i for i in suite if i > debut]
    return texte[debut : min(fins) if fins else len(texte)]

if "scripts/durcissement.py" not in runs("build"):
    ko("le job build n'appelle pas scripts/durcissement.py")
for job in ("verification", "antivirus"):
    if job not in jobs:
        ko(f"job {job} absent")
        sys.exit(1)
    if "environment" in jobs[job]:
        ko(f"{job} passe par un environnement : il ne doit porter aucun secret de publication")
v = jobs["verification"]
if "scripts/verifier-paquets.py" not in runs("verification"):
    ko("verification n'appelle pas scripts/verifier-paquets.py")
if "secrets." in brut("verification"):
    ko("verification lit un secret")
if any(p == "write" for p in v.get("permissions", {}).values()):
    ko("verification a un droit d'écriture")
for outil in ("cargo audit", "cargo deny", "npm-audit.sh", "code-scanning/alerts"):
    if outil not in runs("verification"):
        ko(f"verification ne joue pas « {outil} »")
a = jobs["antivirus"]
if a.get("permissions") != {"contents": "read"}:
    ko(f"antivirus : permissions {a.get('permissions')}, attendu contents: read seul")
secrets = {m.split("}}")[0].strip() for m in brut("antivirus").split("${{ secrets.")[1:]}
if secrets != {"VIRUSTOTAL_API_KEY"}:
    ko(f"antivirus lit {sorted(secrets)}, attendu la seule clé VirusTotal")
if "verification" not in a.get("needs", []):
    ko("antivirus n'attend pas verification")
p = jobs["publier"]
for job in ("verification", "antivirus"):
    if job not in p["needs"]:
        ko(f"publier n'attend pas {job}")
if "rapport-verification.py" not in runs("publier") or "--empreintes SHA256SUMS" not in runs("publier"):
    ko("publier ne génère pas le rapport contre SHA256SUMS")
if ">> SHA256SUMS" not in [s for s in p["steps"] if "rapport-verification.py" in s.get("run", "")][0]["run"]:
    ko("le rapport n'est pas ajouté à SHA256SUMS")
motifs = ("avash-*-verification.md", "avash-*-verification.json", "avash-*.openvex.json")
attest = [s for s in p["steps"] if "attest-build-provenance" in s.get("uses", "")][0]["with"]["subject-path"]
publie = "\n".join(s.get("run", "") for s in p["steps"] if "gh release create" in s.get("run", ""))
if not publie:
    ko("publier ne crée pas la release par `gh release create`")
for m in motifs:
    if m not in attest.split():
        ko(f"{m} n'est pas un sujet de l'attestation")
    if m.replace("*", "${GITHUB_REF_NAME}") not in publie:
        ko(f"{m} n'est pas joint à la release")
sys.exit(0 if ok else 1)
PY

# 4 bis. L'étape des alertes, avec un `gh` factice : ce que rend `gh` pour les
# alertes ouvertes, puis pour les classées (ECHEC : `gh` sort en erreur).
tmp_alertes=$(mktemp -d)
python3 - "$ROOT/.github/workflows/release.yml" "$tmp_alertes/etape.sh" <<'PY' || echec=1
import sys, yaml
etapes = yaml.safe_load(open(sys.argv[1], encoding="utf-8"))["jobs"]["verification"]["steps"]
run = [e["run"] for e in etapes if e.get("id") == "alertes"]
if not run:
    print("  ✗ release.yml : étape des alertes d'analyse de code (id: alertes) introuvable")
    sys.exit(1)
open(sys.argv[2], "w", encoding="utf-8").write(run[0])
PY
alertes() { # <réponse open|ECHEC> <réponse dismissed|ECHEC> -> code de l'étape
  mkdir -p "$tmp_alertes/bin"
  printf '%s\n' '#!/usr/bin/env bash' \
    'case "$*" in *state=open*) r="$OUVERTES" ;; *) r="$CLASSEES" ;; esac' \
    'if [ "$r" = ECHEC ]; then echo "gh: HTTP 403" >&2; exit 1; fi' \
    'printf "%b" "$r"' > "$tmp_alertes/bin/gh"
  chmod +x "$tmp_alertes/bin/gh"
  : > "$tmp_alertes/sortie"
  OUVERTES="$1" CLASSEES="$2" PATH="$tmp_alertes/bin:$PATH" RUNNER_TEMP="$tmp_alertes" \
    GITHUB_OUTPUT="$tmp_alertes/sortie" GITHUB_REPOSITORY=essai/essai \
    bash -e "$tmp_alertes/etape.sh" >/dev/null 2>&1
}
if [ -s "$tmp_alertes/etape.sh" ]; then
  if ! alertes "" '4\n9\n'; then ko "l'étape des alertes refuse une analyse sans alerte ouverte"; fi
  grep -qx 'classees=2' "$tmp_alertes/sortie" || ko "l'étape des alertes ne rend pas le nombre d'alertes classées"
  if alertes '12\n' ""; then ko "l'étape des alertes accepte une alerte ouverte"; fi
  if alertes ECHEC ""; then ko "l'étape des alertes conclut à zéro quand l'API échoue (alertes ouvertes)"; fi
  if alertes "" ECHEC; then ko "l'étape des alertes conclut quand l'API échoue (alertes classées)"; fi
  if alertes 'Not Found\n' ""; then ko "l'étape des alertes accepte une réponse qui n'est pas une liste de numéros"; fi
fi
rm -rf "$tmp_alertes"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# 5. Un binaire du système, puis le même avec la pile rendue exécutable.
binaire=$(readlink -f "$(command -v sh)")
cp "$binaire" "$tmp/sain"
python3 - "$tmp/sain" "$tmp/pile-executable" <<'PY'
import struct, sys
d = bytearray(open(sys.argv[1], "rb").read())
e_phoff, = struct.unpack_from("<Q", d, 32)
e_phentsize, e_phnum = struct.unpack_from("<HH", d, 54)
for i in range(e_phnum):
    o = e_phoff + i * e_phentsize
    if struct.unpack_from("<I", d, o)[0] == 0x6474E551:  # PT_GNU_STACK
        struct.pack_into("<I", d, o + 4, struct.unpack_from("<I", d, o + 4)[0] | 1)
open(sys.argv[2], "wb").write(d)
PY
if ! python3 "$S/durcissement.py" "$tmp/sain" >/dev/null 2>&1; then
  ko "durcissement.py refuse $binaire, pris comme témoin sain"
elif python3 "$S/durcissement.py" "$tmp/pile-executable" >/dev/null 2>&1; then
  ko "durcissement.py accepte un binaire à pile exécutable"
fi

# 6. Une archive sans les binaires d'Avash.
mkdir "$tmp/vide" && echo rien > "$tmp/vide/LISEZ-MOI.txt"
tar -czf "$tmp/vide.tar.gz" -C "$tmp" vide
if python3 "$S/verifier-paquets.py" --json "$tmp/p.json" "$tmp/vide.tar.gz" >/dev/null 2>&1; then
  ko "verifier-paquets.py accepte un paquet sans binaire d'Avash"
fi

# 7. Sans clé : « non soumis », code 0.
if ! env -u VIRUSTOTAL_API_KEY python3 "$S/virustotal.py" --json "$tmp/av.json" "$tmp/vide.tar.gz" >/dev/null 2>&1 \
   || ! grep -q '"non soumis"' "$tmp/av.json"; then
  ko "virustotal.py sans clé ne dit pas « non soumis » en code 0"
fi

# Réponse coupée : une exception de http.client, qui n'est pas une OSError.
if ! VIRUSTOTAL_API_KEY=x python3 - "$S/virustotal.py" "$tmp/av2.json" "$tmp/vide.tar.gz" >/dev/null 2>&1 <<'PY' \
   || ! grep -q '"erreur (IncompleteRead)"' "$tmp/av2.json"; then
import http.client, runpy, sys, urllib.request
def coupee(*_a, **_k):
    raise http.client.IncompleteRead(b"")
urllib.request.urlopen = coupee
script, sortie, fichier = sys.argv[1:]
sys.argv = [script, "--json", sortie, fichier]
runpy.run_path(script, run_name="__main__")
PY
  ko "virustotal.py plante sur une réponse coupée au lieu de dire « erreur »"
fi

# 8. Un rapport cohérent s'écrit ; des empreintes étrangères sont refusées.
empreinte=$(sha256sum "$tmp/vide.tar.gz" | cut -d' ' -f1)
cat > "$tmp/paquets.json" <<JSON
[{"fichier": "vide.tar.gz", "sha256": "$empreinte", "binaires": [
  {"fichier": "avash-ui", "sha256": "0", "format": "ELF",
   "exige": {"pile_non_executable": true}, "releve": {"canaris_de_pile": true},
   "glibc_maximale": "2.34", "sans_webdriver": true}]}]
JSON
echo '[{"nom": "Essai", "resultat": "réussi", "detail": ""}]' > "$tmp/controles.json"
echo "$empreinte  vide.tar.gz" > "$tmp/SHA256SUMS"
rapport() {
  python3 "$S/rapport-verification.py" --tag v0.0.0 --depot essai/essai --commit 0 \
    --execution https://exemple.invalid --date 2000-01-01T00:00:00Z \
    --paquets "$tmp/paquets.json" --controles "$tmp/controles.json" \
    --antivirus "$tmp/av.json" --avis "$S/avis-acceptes.json" \
    --empreintes "$1" --dossier "$tmp/sortie" >/dev/null 2>&1
}
if ! rapport "$tmp/SHA256SUMS"; then
  ko "rapport-verification.py échoue sur des entrées cohérentes"
else
  for f in avash-v0.0.0-verification.md avash-v0.0.0-verification.json avash-v0.0.0.openvex.json; do
    [ -s "$tmp/sortie/$f" ] || ko "rapport-verification.py n'écrit pas $f"
  done
  python3 - "$tmp/sortie/avash-v0.0.0.openvex.json" "$S/avis-acceptes.json" <<'PY' || ko "le document OpenVEX ne reprend pas tous les avis acceptés"
import json, sys
vex = json.load(open(sys.argv[1], encoding="utf-8"))
avis = json.load(open(sys.argv[2], encoding="utf-8"))["avis"]
sys.exit(0 if len(vex["statements"]) == len(avis) and vex["@context"].startswith("https://openvex.dev/") else 1)
PY
fi
echo "0000000000000000000000000000000000000000000000000000000000000000  vide.tar.gz" > "$tmp/SHA256SUMS.faux"
if rapport "$tmp/SHA256SUMS.faux"; then
  ko "rapport-verification.py accepte un paquet dont l'empreinte n'est pas celle de SHA256SUMS"
fi

[ "$echec" = 0 ] && echo "  ✓ rapport de vérification : contrôles branchés dans la release, et capables de refuser"
exit "$echec"
