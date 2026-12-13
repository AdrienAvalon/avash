#!/usr/bin/env bash
# Contrôle reproductible : dans .github/workflows/release.yml, aucun job
# n'exécute, ne signe ni ne publie un fichier reçu par artefact sans l'avoir
# comparé à l'empreinte que le job qui l'a produit a transmise par une SORTIE
# de job.
#
# Les artefacts d'une exécution sont modifiables par tout job de cette
# exécution (une dépendance compromise dans un job sans secret peut supprimer
# l'artefact `outil-signature` et en déposer un autre du même nom) ; les
# sorties de job ne le sont pas. Sans cette vérification, `signer` lancerait
# avec la clé de la mise à jour un exécutable substitué.
#
# Règles vérifiées :
#   1. chaque job qui envoie un artefact publie des sorties, et chacune vient
#      d'une étape de ce job ;
#   2. chaque job qui télécharge un artefact fait suivre ses téléchargements
#      de l'étape « Empreintes transmises par les jobs producteurs », AVANT
#      toute autre étape ; le texte de cette étape est le même partout ;
#   3. cette étape lit toutes les sorties des jobs dont il reçoit les
#      artefacts, par `needs.<job>.outputs.<sortie>` (jobs de `needs`), et
#      couvre chaque dossier téléchargé ;
#   4. le script de l'étape, joué sur des fichiers factices, accepte des
#      fichiers conformes et refuse un fichier substitué, manquant ou en
#      trop, et une liste vide ;
#   5. l'étape « Empreintes des paquets » du job `build` hache exactement les
#      motifs que le job envoie, et sa sortie se relit (Linux et macOS ;
#      Windows passe par sa chaîne, release-chaine-windows.sh).
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import fnmatch
import os
import re
import subprocess
import sys
import tempfile

import yaml

WF = ".github/workflows/release.yml"
NOM_ETAPE = "Empreintes transmises par les jobs producteurs"
wf = yaml.safe_load(open(WF, encoding="utf-8"))
jobs = wf["jobs"]
echecs = []


def ko(m):
    echecs.append(m)


def etapes(job):
    return jobs[job].get("steps") or []


def besoins(job):
    n = jobs[job].get("needs") or []
    return [n] if isinstance(n, str) else list(n)


# Qui envoie quoi : nom d'artefact (les expressions deviennent des jokers).
envois = {}
for nom, job in jobs.items():
    for e in etapes(nom):
        if str(e.get("uses", "")).startswith("actions/upload-artifact@"):
            artefact = re.sub(r"\$\{\{[^}]*\}\}", "*", str(e["with"]["name"]))
            envois.setdefault(nom, []).append(artefact)

# 1. Les producteurs publient leurs empreintes par sortie de job.
for nom in envois:
    sorties = jobs[nom].get("outputs") or {}
    if not sorties:
        ko(f"{nom} envoie un artefact sans sortie de job portant ses empreintes")
    ids = {e.get("id") for e in etapes(nom)}
    for cle, valeur in sorties.items():
        m = re.fullmatch(r"\$\{\{\s*steps\.([\w-]+)\.outputs\.[\w-]+\s*\}\}", str(valeur).strip())
        if not m or m.group(1) not in ids:
            ko(f"{nom}.outputs.{cle} ne vient d'aucune étape du job ({valeur})")

textes = set()
for nom, job in jobs.items():
    tel = [i for i, e in enumerate(etapes(nom)) if str(e.get("uses", "")).startswith("actions/download-artifact@")]
    if not tel:
        continue
    # 2. L'étape de vérification suit immédiatement les téléchargements.
    premiere_autre = next((i for i, e in enumerate(etapes(nom))
                           if not str(e.get("uses", "")).startswith(("actions/download-artifact@", "actions/checkout@"))), None)
    if premiere_autre is None or etapes(nom)[premiere_autre].get("name") != NOM_ETAPE:
        ko(f"{nom} : la première étape après les téléchargements n'est pas « {NOM_ETAPE} »")
        continue
    if max(tel) > premiere_autre:
        ko(f"{nom} : un téléchargement suit la vérification des empreintes")
    etape = etapes(nom)[premiere_autre]
    textes.add(etape["run"])
    env = etape.get("env") or {}
    # 3. Chaque sortie de chaque producteur reçu est lue.
    lues = set()
    for cle, valeur in env.items():
        if not cle.startswith("EMPREINTES_"):
            continue
        m = re.fullmatch(r"\$\{\{\s*needs\.([\w-]+)\.outputs\.([\w-]+)\s*\}\}", str(valeur).strip())
        if not m:
            ko(f"{nom} : {cle} ne vient pas d'une sortie de job ({valeur})")
            continue
        if m.group(1) not in besoins(nom):
            ko(f"{nom} : {cle} lit {m.group(1)}, absent de ses `needs`")
        lues.add((m.group(1), m.group(2)))
    dossiers = str(env.get("DOSSIERS", "")).split()
    for i in tel:
        avec = etapes(nom)[i].get("with") or {}
        motif = str(avec.get("name") or avec.get("pattern") or "")
        chemin = str(avec.get("path", ""))
        if chemin not in dossiers:
            ko(f"{nom} : le dossier téléchargé « {chemin} » n'est pas vérifié (DOSSIERS : {' '.join(dossiers)})")
        producteurs = [p for p, noms in envois.items() if any(fnmatch.fnmatch(n, motif) or fnmatch.fnmatch(motif, n) for n in noms)]
        if not producteurs:
            ko(f"{nom} : aucun job ne produit l'artefact « {motif} »")
        for p in producteurs:
            for sortie in (jobs[p].get("outputs") or {}):
                if (p, sortie) not in lues:
                    ko(f"{nom} : reçoit « {motif} » de {p} sans lire needs.{p}.outputs.{sortie}")

for job in ("signer", "publier"):
    if not any(str(e.get("uses", "")).startswith("actions/download-artifact@") for e in etapes(job)):
        ko(f"{job} ne télécharge rien : la garde ne sait plus où regarder")
if len(textes) > 1:
    ko(f"l'étape « {NOM_ETAPE} » n'a pas le même texte dans tous les jobs ({len(textes)} variantes)")
if not textes:
    ko(f"aucune étape « {NOM_ETAPE} »")


# 4. Le script refuse ce qu'il doit refuser.
def h(chemin):
    return subprocess.run(["sha256sum", chemin], capture_output=True, text=True, check=True).stdout.split()[0]


def jouer(script, d, env_sup):
    env = {"PATH": os.environ["PATH"], "RUNNER_TEMP": d, "DOSSIERS": "a b"}
    env.update(env_sup)
    r = subprocess.run(["bash", "-e", "-c", script], cwd=d, env=env, capture_output=True, text=True)
    return r.returncode


if textes:
    script = next(iter(textes))
    with tempfile.TemporaryDirectory() as d:
        os.makedirs(f"{d}/a/sous")
        os.makedirs(f"{d}/b")
        open(f"{d}/a/sous/paquet.deb", "wb").write(b"paquet")
        open(f"{d}/b/outil", "wb").write(b"outil")
        un = f"{h(d + '/a/sous/paquet.deb')}  paquet.deb"
        deux = f"{h(d + '/b/outil')}  outil"
        if jouer(script, d, {"EMPREINTES_A": un + "\n", "EMPREINTES_B": deux}) != 0:
            ko("le script refuse des fichiers conformes")
        if jouer(script, d, {"EMPREINTES_A": un, "EMPREINTES_B": ""}) == 0:
            ko("le script accepte une liste d'empreintes vide")
        if jouer(script, d, {"EMPREINTES_A": un}) == 0:
            ko("le script accepte un fichier reçu sans empreinte annoncée")
        if jouer(script, d, {"EMPREINTES_A": un + "\n" + deux + "\n" + "0" * 64 + "  absent.rpm"}) == 0:
            ko("le script accepte qu'un fichier annoncé manque")
        if jouer(script, d, {"EMPREINTES_A": un, "EMPREINTES_B": deux + "\n" + deux}) == 0:
            ko("le script accepte un nom annoncé deux fois")
        open(f"{d}/b/outil", "wb").write(b"outil substitue")
        if jouer(script, d, {"EMPREINTES_A": un, "EMPREINTES_B": deux}) == 0:
            ko("le script accepte un fichier substitué (empreinte différente)")

# 5. Les empreintes du build couvrent ce qu'il envoie, et se relisent.
build = jobs["build"]
etape = next((e for e in build["steps"] if e.get("id") == "empreintes"), None)
envoi = next((e for e in build["steps"] if str(e.get("uses", "")).startswith("actions/upload-artifact@")), None)
if not etape or not envoi:
    ko("build : étape « empreintes » ou envoi des artefacts introuvable")
else:
    m = re.search(r"for f in (.*?); do", etape["run"], re.S)
    hachés = set(m.group(1).replace("\\\n", " ").split()) if m else set()
    envoyes = set(str(envoi["with"]["path"]).split())
    if hachés != envoyes:
        ko(f"build : les motifs hachés ({sorted(hachés)}) ne sont pas ceux envoyés ({sorted(envoyes)})")
    if build["steps"].index(etape) > build["steps"].index(envoi):
        ko("build : les empreintes sont calculées après l'envoi")
    with tempfile.TemporaryDirectory() as d:
        os.makedirs(f"{d}/target/release/bundle/deb")
        os.makedirs(f"{d}/target/release/bundle/dmg")
        open(f"{d}/target/release/bundle/deb/Avash_1.2.3_amd64.deb", "wb").write(b"deb")
        open(f"{d}/target/release/bundle/dmg/Avash_1.2.3_aarch64.dmg", "wb").write(b"dmg")
        sortie = f"{d}/sortie"
        r = subprocess.run(["bash", "-e", "-c", etape["run"]], cwd=d, capture_output=True, text=True,
                           env={"PATH": os.environ["PATH"], "NOM": "linux", "GITHUB_OUTPUT": sortie})
        lu = open(sortie, encoding="utf-8").read() if os.path.exists(sortie) else ""
        attendu = (f"linux<<FIN_DES_EMPREINTES\n{h(d + '/target/release/bundle/deb/Avash_1.2.3_amd64.deb')}  Avash_1.2.3_amd64.deb\n"
                   f"{h(d + '/target/release/bundle/dmg/Avash_1.2.3_aarch64.dmg')}  Avash_1.2.3_aarch64.dmg\nFIN_DES_EMPREINTES\n")
        if r.returncode != 0 or lu != attendu:
            ko(f"build : la sortie des empreintes n'a pas la forme attendue :\n{lu}{r.stderr}")
    for p in ("linux", "macos"):
        if f"steps.empreintes.outputs.{p}" not in str(build.get("outputs", {}).get(f"empreintes-{p}", "")):
            ko(f"build : sortie empreintes-{p} absente")

if echecs:
    for e in echecs:
        print(f"  ✗ release.yml : {e}", file=sys.stderr)
    sys.exit(1)
print("  ✓ signer et publier ne gardent que des fichiers dont l'empreinte vient, par sortie de job, du job qui les a produits")
PY
