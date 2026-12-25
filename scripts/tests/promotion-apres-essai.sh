#!/usr/bin/env bash
# Contrôle reproductible : aucune version n'atteint les utilisateurs sans essai.
#
#   1. release.yml crée la release en préversion, jamais « latest » : ni la
#      mise à jour intégrée ni le site ne la voient ;
#   2. promouvoir.yml ne part qu'à la main, d'une étiquette, sous
#      l'environnement `release`, et passe par scripts/promouvoir-version.sh ;
#   3. ce script, joué contre un faux `gh`, promeut une version essayée assez
#      longtemps, et refuse : un essai trop court (sauf urgence dite), une
#      version déjà publique, un brouillon, un fichier remplacé, une provenance
#      refusée, un latest.json d'une autre version ou d'une autre signature,
#      une dernière version illisible ; un correctif d'une version ancienne ne
#      devient pas la dernière.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import datetime
import json
import hashlib
import os
import subprocess
import sys
import tempfile

import yaml

echecs = []
publier = yaml.safe_load(open(".github/workflows/release.yml", encoding="utf-8"))["jobs"]["publier"]
creations = [e["run"] for e in publier["steps"] if "gh release create" in str(e.get("run", ""))]
if len(creations) != 1 or "--prerelease --latest=false" not in creations[0]:
    echecs.append("release.yml : la release n'est pas créée par `--prerelease --latest=false`")

wf = yaml.safe_load(open(".github/workflows/promouvoir.yml", encoding="utf-8"))
if set(wf.get("on", wf.get(True))) != {"workflow_dispatch"}:
    echecs.append("promouvoir.yml part autrement qu'à la main")
job = wf["jobs"]["promouvoir"]
if job.get("environment") != "release":
    echecs.append("promouvoir.yml : le job n'attend pas l'approbation de l'environnement `release`")
if job.get("if") != "startsWith(github.ref, 'refs/tags/v')":
    echecs.append("promouvoir.yml : le job part d'autre chose qu'une étiquette de version")
if not any(e.get("run") == 'scripts/promouvoir-version.sh "$GITHUB_REF_NAME"' for e in job["steps"]):
    echecs.append("promouvoir.yml n'appelle pas scripts/promouvoir-version.sh sur son étiquette")

FAUX_GH = r'''#!/usr/bin/env python3
import os, shutil, sys
d = os.environ["FAUX"]
a = sys.argv[1:]
if a[0] == "api" and a[1].endswith("/releases/latest"):
    if os.environ["DERNIERE"] == "illisible":
        sys.exit(1)
    print(os.environ["DERNIERE"])
elif a[0] == "api":
    print(os.environ["ETAT"])
elif a[:2] == ["release", "download"]:
    shutil.copytree(os.path.join(d, "fichiers"), a[a.index("--dir") + 1], dirs_exist_ok=True)
elif a[:2] == ["attestation", "verify"]:
    attendu = ["--source-ref", "refs/tags/v1.2.3", "--deny-self-hosted-runners"]
    if not all(x in a for x in attendu) or os.path.basename(a[2]) == os.environ.get("REFUSE"):
        sys.exit(1)
elif a[:2] == ["release", "edit"]:
    open(os.path.join(d, "promue"), "w").write(" ".join(a[2:]))
else:
    sys.exit(f"gh inattendu : {a}")
'''
PAQUETS = ["Avash_1.2.3_amd64.AppImage", "Avash_1.2.3_amd64.deb", "Avash-1.2.3-1.x86_64.rpm", "Avash_1.2.3_x64-setup.exe",
           "avash-1.2.3-windows-x64.zip", "Avash_1.2.3_aarch64.dmg", "Avash_1.2.3_aarch64.app.tar.gz"]
SERVIS = {"linux-x86_64": PAQUETS[0], "windows-x86_64": PAQUETS[3], "darwin-aarch64": PAQUETS[6]}


def jouer(tag="v1.2.3", jours=6, brouillon="false", preversion="true", derniere="v1.2.2", urgence="false",
          remplace=None, refuse="", version="1.2.3", signature=None, base="https://github.com/essai/essai/releases/download/v1.2.3/"):
    """Joue le script ; rend (code, ce que `gh release edit` a reçu ou None)."""
    with tempfile.TemporaryDirectory() as d:
        f = os.path.join(d, "fichiers")
        os.makedirs(f)
        sommes = []
        for nom in PAQUETS:
            contenu = f"contenu de {nom}".encode()
            sommes.append(f"{hashlib.sha256(contenu).hexdigest()}  {nom}\n")
            open(os.path.join(f, nom), "wb").write(b"autre" if nom == remplace else contenu)
        open(os.path.join(f, "SHA256SUMS"), "w").writelines(sommes)
        plateformes = {}
        for p, nom in SERVIS.items():
            open(os.path.join(f, nom + ".sig"), "w").write("sig-" + nom)
            plateformes[p] = {"url": base + nom, "signature": signature or "sig-" + nom}
        json.dump({"version": version, "platforms": plateformes}, open(os.path.join(f, "latest.json"), "w"))
        gh = os.path.join(d, "bin", "gh")
        os.makedirs(os.path.dirname(gh))
        open(gh, "w").write(FAUX_GH)
        os.chmod(gh, 0o755)
        quand = (datetime.datetime.now(datetime.UTC) - datetime.timedelta(days=jours, hours=1)).strftime("%Y-%m-%dT%H:%M:%SZ")
        r = subprocess.run(["bash", "scripts/promouvoir-version.sh", tag], capture_output=True, text=True, env={
            "PATH": os.path.dirname(gh) + ":" + os.environ["PATH"], "TMPDIR": d, "FAUX": d, "GITHUB_REPOSITORY": "essai/essai",
            "ETAT": f"{brouillon}\t{preversion}\t{quand}", "DERNIERE": derniere, "URGENCE": urgence, "REFUSE": refuse})
        promue = os.path.join(d, "promue")
        return r.returncode, open(promue).read() if os.path.exists(promue) else None, r.stdout + r.stderr


def attendre(nom, latest, **cas):
    code, promue, sortie = jouer(**cas)
    if latest is None:
        if code == 0 or promue is not None:
            echecs.append(f"promue à tort : {nom}")
    elif code != 0 or promue is None or f"--prerelease=false --latest={latest}" not in promue:
        echecs.append(f"{nom} : code {code}, reçu {promue}\n{sortie}")


attendre("version essayée six jours", "true")
attendre("urgence dite, le jour même", "true", jours=0, urgence="true")
attendre("correctif d'une version ancienne", "false", derniere="v1.3.0")
attendre("première version à deux chiffres dépassée", "true", derniere="v1.2.2")
attendre("essai trop court", None, jours=4)
attendre("préversion au nom de l'étiquette", None, tag="v1.2.3-rc.1")
attendre("brouillon", None, brouillon="true")
attendre("déjà publique", None, preversion="false")
attendre("paquet remplacé", None, remplace=PAQUETS[3])
attendre("provenance refusée", None, refuse=PAQUETS[5])
attendre("latest.json d'une autre version", None, version="1.2.4")
attendre("latest.json d'une autre signature", None, signature="sig-autre")
attendre("latest.json vers un autre dépôt", None, base="https://exemple.invalid/")
attendre("dernière version illisible", None, derniere="illisible")

if echecs:
    for e in echecs:
        print("  ✗", e, file=sys.stderr)
    sys.exit(1)
print("  ✓ une version passe par l'essai ; seule une version essayée, intacte et de provenance vérifiée devient publique")
PY
