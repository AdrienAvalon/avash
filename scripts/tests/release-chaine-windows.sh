#!/usr/bin/env bash
# Contrôle reproductible : la chaîne Windows de .github/workflows/release.yml
# livre des binaires signés par Authenticode dès que la signature est active,
# et le jeton de signature n'entre dans aucun job qui compile.
#
# La chaîne : `windows-compilation` (compile, aucun secret) → `authenticode-
# binaires` (fait signer les deux binaires) → `windows` (emballe l'installeur
# et la version portable avec ces binaires, sans rien compiler) →
# `windows-paquets` (fait signer l'installeur, envoie `avash-windows`).
#
# Règles vérifiées :
#   1. le job `build` ne construit plus Windows, ni installeur ni portable ;
#   2. chaque job de la chaîne attend le précédent, et les jobs en aval
#      (verification, antivirus, signer, publier) lisent les empreintes
#      Windows de `windows-paquets` ;
#   3. les deux jobs de signature : environnement `signpath` et variable
#      SIGNE posés par la même condition (poussée de tag ET variable
#      SIGNPATH_ORGANIZATION_ID), aucune condition de job (un job sauté ne
#      transmettrait rien), rien n'y est compilé ni installé hors
#      osslsigncode ; l'action SignPath épinglée, conditionnée à SIGNE, signe
#      l'artefact que le job vient d'envoyer après vérification, puis
#      scripts/authenticode-verifier.py contrôle chaque fichier rendu, et les
#      fichiers livrés sont les fichiers signés quand SIGNE vaut « oui » ;
#   4. le jeton SignPath ne paraît que dans ces deux jobs ;
#   5. `windows` ne compile rien : il emballe par `cargo-tauri bundle` les
#      binaires livrés par `authenticode-binaires` ;
#   6. seul `windows-paquets` envoie `avash-windows`, et aucun artefact
#      intermédiaire ne porte le préfixe `avash-` (le motif des jobs en aval).
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import glob
import re
import sys

import yaml

WF = ".github/workflows/release.yml"
texte = open(WF, encoding="utf-8").read()
jobs = yaml.safe_load(texte)["jobs"]
echecs = []
ko = echecs.append

CONDITION = "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v') && vars.SIGNPATH_ORGANIZATION_ID != ''"
ENVIRONNEMENT = "${{ (" + CONDITION + ") && 'signpath' || '' }}"
SIGNE = "${{ (" + CONDITION + ") && 'oui' || 'non' }}"
ACTION = "SignPath/github-action-submit-signing-request@c92b958760219087e01f8d67a1669ed57afe2627"
VERIFIER = 'python3 scripts/authenticode-verifier.py --signataire "SignPath Foundation"'
COMPILE = re.compile(r"\bcargo\s+(?:\+\S+\s+)?(?:build|install|run|test)\b|cargo-tauri\"?\s+build\b|\bnpm\b|\bnpx\b|\bpip3?\b")
CHAINE = [("windows-compilation", None), ("authenticode-binaires", "windows-compilation"),
          ("windows", "authenticode-binaires"), ("windows-paquets", "windows")]


def besoins(job):
    n = (jobs.get(job) or {}).get("needs") or []
    return [n] if isinstance(n, str) else list(n)


def etapes(job):
    return (jobs.get(job) or {}).get("steps") or []


def envois(job):
    return [str((e.get("with") or {}).get("name", "")) for e in etapes(job)
            if str(e.get("uses", "")).startswith("actions/upload-artifact@")]


# 1. build sans Windows.
build = jobs.get("build") or {}
for m in ((build.get("strategy") or {}).get("matrix") or {}).get("include") or []:
    if "windows" in str(m.get("os", "")):
        ko(f"build construit encore Windows ({m.get('os')}) : ses binaires ne passeraient pas par la signature")
if re.search(r"nsis|portable", yaml.safe_dump(build.get("steps"), allow_unicode=True)):
    ko("build produit encore un installeur NSIS ou une version portable")

# 2. Ordre de la chaîne, et jobs en aval.
for nom, precedent in CHAINE:
    if nom not in jobs:
        ko(f"job `{nom}` absent")
        continue
    if precedent and besoins(nom) != [precedent]:
        ko(f"{nom} attend {besoins(nom)}, attendu [{precedent}]")
    if "if" in jobs[nom]:
        ko(f"{nom} porte une condition de job (if: {jobs[nom]['if']}) : la chaîne ne doit jamais être sautée")
if (jobs.get("windows-compilation") or {}).get("runs-on") != "windows-latest":
    ko("windows-compilation ne tourne pas sur windows-latest")
if "environment" in (jobs.get("windows-compilation") or {}):
    ko("windows-compilation passe par un environnement : un job qui compile ne reçoit aucun secret")
for aval in ("verification", "antivirus", "signer", "publier"):
    if "windows-paquets" not in besoins(aval):
        ko(f"{aval} n'attend pas windows-paquets")
    lus = [str((e.get("env") or {}).get("EMPREINTES_WINDOWS", "")) for e in etapes(aval)]
    if "${{ needs.windows-paquets.outputs.empreintes }}" not in lus:
        ko(f"{aval} ne lit pas les empreintes Windows de windows-paquets")

# 3. Les deux jobs de signature.
for nom in ("authenticode-binaires", "windows-paquets"):
    job = jobs.get(nom) or {}
    if job.get("environment") != ENVIRONNEMENT:
        ko(f"{nom} : environnement « {job.get('environment')} », attendu {ENVIRONNEMENT}")
    if (job.get("env") or {}).get("SIGNE") != SIGNE:
        ko(f"{nom} : SIGNE n'est pas posé par la condition de l'environnement")
    liste = etapes(nom)
    for e in liste:
        run = str(e.get("run", ""))
        sans_ossl = re.sub(r"apt-get (?:update|install -y --no-install-recommends osslsigncode)", "", run)
        if COMPILE.search(run) or re.search(r"\bapt-get\b", sans_ossl):
            ko(f"{nom} : l'étape « {e.get('name')} » compile ou installe autre chose qu'osslsigncode")
    i_verif = next((i for i, e in enumerate(liste) if e.get("name") == "Empreintes transmises par les jobs producteurs"), None)
    i_action = [i for i, e in enumerate(liste) if str(e.get("uses", "")).split("@")[0] == ACTION.split("@")[0]]
    if len(i_action) != 1:
        ko(f"{nom} : {len(i_action)} étape(s) SignPath, une attendue")
        continue
    i = i_action[0]
    action = liste[i]
    avec = action.get("with") or {}
    if action.get("uses") != ACTION:
        ko(f"{nom} : action SignPath « {action.get('uses')} », attendue {ACTION}")
    if action.get("if") != "env.SIGNE == 'oui'":
        ko(f"{nom} : l'action SignPath n'est pas conditionnée à SIGNE")
    if avec.get("api-token") != "${{ secrets.SIGNPATH_API_TOKEN }}":
        ko(f"{nom} : jeton SignPath inattendu ({avec.get('api-token')})")
    if str(avec.get("wait-for-completion")).lower() != "true" or avec.get("output-artifact-directory") != "signes":
        ko(f"{nom} : l'action n'attend pas la signature ou ne rend pas les fichiers signés dans signes/")
    m = re.fullmatch(r"\$\{\{\s*steps\.([\w-]+)\.outputs\.artifact-id\s*\}\}", str(avec.get("github-artifact-id", "")))
    soumis = next((j for j, e in enumerate(liste) if m and e.get("id") == m.group(1)), None)
    if soumis is None or not str(liste[soumis].get("uses", "")).startswith("actions/upload-artifact@") \
            or liste[soumis].get("if") != "env.SIGNE == 'oui'":
        ko(f"{nom} : l'artefact soumis à SignPath n'est pas envoyé par ce job, sous la même condition")
    elif i_verif is None or not (i_verif < soumis < i):
        ko(f"{nom} : l'artefact soumis n'est pas envoyé après la vérification des empreintes reçues")
    suite = liste[i + 1:]
    verif = next((e for e in suite if VERIFIER in str(e.get("run", ""))), None)
    if verif is None or verif.get("if") != "env.SIGNE == 'oui'":
        ko(f"{nom} : aucune vérification par authenticode-verifier.py après la signature")
    livraison = next((e for e in suite if re.search(r'if \[ "\$SIGNE" = oui \]; then cp signes/', str(e.get("run", "")))), None)
    if livraison is None or "if" in livraison:
        ko(f"{nom} : les fichiers livrés ne sont pas pris dans signes/ quand SIGNE vaut « oui »")
    elif verif is not None and suite.index(livraison) < suite.index(verif):
        ko(f"{nom} : les fichiers sont livrés avant d'être vérifiés")
    envoi = [j for j, e in enumerate(suite) if str(e.get("uses", "")).startswith("actions/upload-artifact@")]
    if not envoi or (livraison is not None and envoi[-1] < suite.index(livraison)):
        ko(f"{nom} : l'artefact livré n'est pas envoyé après la livraison")

# 4. Le jeton SignPath ne paraît nulle part ailleurs.
for chemin in sorted(glob.glob(".github/workflows/*.yml")):
    wf = yaml.safe_load(open(chemin, encoding="utf-8"))
    for nom, job in (wf.get("jobs") or {}).items():
        if "SIGNPATH_API_TOKEN" in yaml.safe_dump(job, allow_unicode=True) and not (
                chemin.endswith("/release.yml") and nom in ("authenticode-binaires", "windows-paquets")):
            ko(f"{chemin.split('/')[-1]}:{nom} reçoit le jeton SignPath")

# 5. windows emballe sans compiler, à partir des binaires livrés.
win = etapes("windows")
if any(COMPILE.search(str(e.get("run", ""))) and "cargo install tauri-cli" not in str(e.get("run", "")) for e in win):
    ko("windows compile quelque chose : l'installeur doit être fait des binaires livrés")
if not any(re.search(r"cargo-tauri\"?\s+bundle\b", str(e.get("run", ""))) for e in win):
    ko("windows n'emballe pas par `cargo-tauri bundle`")
tel = [str((e.get("with") or {}).get("name", "")) for e in win if str(e.get("uses", "")).startswith("actions/download-artifact@")]
if tel != ["windows-binaires-livres"] or "windows-binaires-livres" not in envois("authenticode-binaires"):
    ko(f"windows reçoit {tel}, attendu les seuls binaires livrés par authenticode-binaires")

# 6. Noms d'artefacts.
for nom in jobs:
    for a in envois(nom):
        if a == "avash-windows" and nom != "windows-paquets":
            ko(f"{nom} envoie avash-windows")
        if nom in dict(CHAINE) and a.startswith("avash-") and a != "avash-windows":
            ko(f"{nom} envoie l'intermédiaire « {a} », ramassé par le motif avash-* des jobs en aval")
if "avash-windows" not in envois("windows-paquets"):
    ko("windows-paquets n'envoie pas avash-windows")

if echecs:
    for e in echecs:
        print(f"  ✗ release.yml : {e}", file=sys.stderr)
    sys.exit(1)
print("  ✓ chaîne Windows : compilation sans secret, binaires puis installeur signés et vérifiés dès que SignPath est actif")
PY
