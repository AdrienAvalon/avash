#!/usr/bin/env bash
# Contrôle reproductible : aucune version n'atteint les utilisateurs sans essai.
#
#   1. release.yml crée la release en préversion, jamais « latest » : ni la
#      mise à jour intégrée ni le site ne la voient ;
#   2. promouvoir.yml ne part qu'à la main, une à la fois, sous l'environnement
#      `release`, l'urgence jamais supposée, et passe par
#      scripts/promouvoir-version.sh, seul à toucher l'état d'une release ;
#   3. ce script, joué contre un faux `gh`, promeut une version essayée assez
#      longtemps, et refuse : un essai trop court (sauf urgence dite), une
#      version déjà publique ou remplacée par une suivante, un brouillon, un
#      fichier remplacé, étranger ou manquant, une provenance refusée, un
#      latest.json d'une autre version ou d'une autre signature,
#      une dernière version illisible ; un correctif d'une version ancienne ne
#      devient pas la dernière.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import datetime
import glob
import hashlib
import json
import os
import re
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
if "if" in job:
    echecs.append("promouvoir.yml : une condition sauterait le job sans rien dire")
if wf.get("concurrency") != {"group": "promouvoir", "cancel-in-progress": False}:
    echecs.append("promouvoir.yml : deux promotions peuvent se croiser")
if wf.get("on", wf.get(True))["workflow_dispatch"]["inputs"]["urgence"].get("default") is not False:
    echecs.append("promouvoir.yml : l'urgence est supposée")
appels = [e for e in job["steps"] if e.get("run") == 'scripts/promouvoir-version.sh "$GITHUB_REF_NAME"']
if len(appels) != 1 or appels[0].get("env", {}).get("URGENCE") != "${{ inputs.urgence }}":
    echecs.append("promouvoir.yml n'appelle pas scripts/promouvoir-version.sh sur son étiquette, avec l'urgence demandée")
for f in glob.glob(".github/workflows/*.yml") + glob.glob("scripts/*"):
    if f != "scripts/promouvoir-version.sh" and os.path.isfile(f) and re.search(r"gh release edit|make_latest", open(f, encoding="utf-8", errors="replace").read()):
        echecs.append(f"{f} change l'état d'une release : seul scripts/promouvoir-version.sh le fait")

FAUX_GH = r'''#!/usr/bin/env python3
import os, shutil, sys
d = os.environ["FAUX"]
a = sys.argv[1:]
if a[0] == "api" and a[1].endswith("/releases/latest"):
    if os.environ["DERNIERE"] == "illisible":
        sys.exit(1)
    print(os.environ["DERNIERE"])
elif a[0] == "api" and a[2].endswith("/releases"):
    print(os.environ["AUTRES"])
elif a[0] == "api":
    print(os.environ["ETAT"])
elif a[:2] == ["release", "download"]:
    shutil.copytree(os.path.join(d, "fichiers"), a[a.index("--dir") + 1], dirs_exist_ok=True)
elif a[:2] == ["attestation", "verify"]:
    attendu = ["--repo", "essai/essai", "--signer-workflow", "essai/essai/.github/workflows/release.yml",
               "--source-ref", "refs/tags/v1.2.3", "--deny-self-hosted-runners"]
    if a[3:] != attendu or os.path.basename(a[2]) == os.environ.get("REFUSE"):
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
          remplace=None, refuse="", version="1.2.3", signature=None, etranger=None, manque=None, linux=None, autres="v1.2.3 v1.2.2",
          base="https://github.com/essai/essai/releases/download/v1.2.3/"):
    """Joue le script ; rend (code, ce que `gh release edit` a reçu ou None)."""
    with tempfile.TemporaryDirectory() as d:
        f = os.path.join(d, "fichiers")
        os.makedirs(f)
        sommes = []
        for nom in [p for p in PAQUETS if p != manque]:
            contenu = f"contenu de {nom}".encode()
            sommes.append(f"{hashlib.sha256(contenu).hexdigest()}  {nom}\n")
            open(os.path.join(f, nom), "wb").write(b"autre" if nom == remplace else contenu)
        open(os.path.join(f, "SHA256SUMS"), "w").writelines(sommes)
        open(os.path.join(f, "avash-v1.2.3.intoto.jsonl"), "w").write("lot")
        if etranger:
            open(os.path.join(f, etranger), "w").write("étranger")
        plateformes = {}
        for p, nom in {**SERVIS, **({"linux-x86_64": linux} if linux else {})}.items():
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
            "ETAT": f"{brouillon}\t{preversion}\t{quand}", "DERNIERE": derniere, "AUTRES": autres.replace(" ", "\n"), "URGENCE": urgence, "REFUSE": refuse})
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
attendre("empreintes de provenance refusée", None, refuse="SHA256SUMS")
attendre("fichier étranger", None, etranger="Avash_1.2.3_x64.msi")
attendre("signature étrangère", None, etranger="autre.AppImage.sig")
attendre("paquet manquant", None, manque=PAQUETS[1])
attendre("installeur Windows servi à Linux", None, linux=PAQUETS[3])
attendre("remplacée par une suivante", None, autres="v1.2.10 v1.2.3")
attendre("correctif pendant l'essai d'une autre série", "true", jours=0, urgence="true", autres="v1.3.0 v1.2.3 v1.2.2")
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
