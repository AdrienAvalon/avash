#!/usr/bin/env bash
# Contrôle reproductible : les outils installés par la chaîne le sont en
# version exacte, et chaque outil a la même version partout.
#
# `--version "^2" --locked` fige les dépendances de l'outil, pas sa version :
# une version défectueuse ou malveillante publiée la veille servirait telle
# quelle à une release signée (tauri-cli assemble et signe les bundles), et
# deux exécutions du même tag ne produiraient pas les mêmes binaires. Même
# chose pour cargo-audit, cargo-deny, tauri-driver, cargo-fuzz, cargo-llvm-cov
# et cargo-mutants ; Dependabot ne voit aucune de ces lignes, d'où l'exigence
# de cohérence : une montée se fait partout à la fois, à la main.
#
# Les compilateurs aussi : l'action rust-toolchain est épinglée par SHA, mais
# ce SHA fixe le code de l'action, pas le compilateur qu'elle installe. Dans
# release.yml, chaque installation de Rust nomme une version exacte (1.x.y)
# ou une nightly datée ; partout, une nightly est datée, la même dans tous les
# workflows, et la variable TOOLCHAIN_FUZZ que lit fuzz/fuzz.sh la reprend.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import collections
import glob
import re
import sys

import yaml

EXACTE = re.compile(r"^=?\d+\.\d+\.\d+$")
AVEC_VALEUR = {"--version", "--vers", "--root", "--target", "--features", "-F", "--profile",
               "--index", "--registry", "--git", "--branch", "--tag", "--rev", "--path",
               "-j", "--jobs", "--target-dir", "--config", "-Z"}
fichiers = sorted(
    glob.glob(".github/workflows/*.yml")
    + ["check.sh", "scripts/hooks/pre-commit"]
    + glob.glob("scripts/*.sh")
)
echecs = []
versions = collections.defaultdict(set)


def lignes_logiques(texte):
    tampon, debut = "", None
    for n, ligne in enumerate(texte.splitlines(), 1):
        if debut is None:
            debut = n
        if ligne.rstrip().endswith("\\"):
            tampon += ligne.rstrip()[:-1] + " "
            continue
        yield debut, tampon + ligne
        tampon, debut = "", None


for chemin in fichiers:
    try:
        texte = open(chemin, encoding="utf-8").read()
    except FileNotFoundError:
        continue
    for n, ligne in lignes_logiques(texte):
        if ligne.strip().startswith("#"):
            continue
        for m in re.finditer(r"\bcargo\s+install\b(.*)", ligne):
            reste = re.split(r"\s(?:&&|\|\||;)\s|\"|'\s*[>)]|\s>&2", m.group(1))[0]
            jetons = reste.replace("'", " ").replace('"', " ").split()
            crates, version, i = [], None, 0
            while i < len(jetons):
                j = jetons[i]
                if j in ("--version", "--vers"):
                    version = jetons[i + 1] if i + 1 < len(jetons) else ""
                    i += 2
                    continue
                if j in AVEC_VALEUR:
                    i += 2
                    continue
                if j.startswith("-"):
                    i += 1
                    continue
                crates.append(j)
                i += 1
            lieu = f"{chemin}:{n}"
            if "--locked" not in jetons:
                echecs.append(f"{lieu} : cargo install sans --locked")
            if not crates:
                echecs.append(f"{lieu} : aucun paquet lisible dans « {reste.strip()} »")
            for c in crates:
                if "@" in c:
                    nom, v = c.split("@", 1)
                elif version is not None and len(crates) == 1:
                    nom, v = c, version
                else:
                    nom, v = c, None
                if v is None or not EXACTE.match(v):
                    echecs.append(f"{lieu} : {nom} sans version exacte ({v or 'aucune'})")
                else:
                    versions[nom].add((v.lstrip("="), lieu))

for chemin in sorted(glob.glob(".github/workflows/*.yml")):
    wf = yaml.safe_load(open(chemin, encoding="utf-8"))
    for nom_job, job in (wf.get("jobs") or {}).items():
        for etape in job.get("steps") or []:
            if not str(etape.get("uses", "")).startswith("taiki-e/install-action@"):
                continue
            outils = str((etape.get("with") or {}).get("tool", ""))
            for outil in filter(None, (o.strip() for o in outils.split(","))):
                lieu = f"{chemin}:{nom_job}"
                if "@" not in outil or not EXACTE.match(outil.split("@", 1)[1]):
                    echecs.append(f"{lieu} : install-action installe {outil} sans version exacte")
                else:
                    nom, v = outil.split("@", 1)
                    versions[nom].add((v, lieu))

STABLE_EXACTE = re.compile(r"^\d+\.\d+\.\d+$")
NIGHTLY_DATEE = re.compile(r"^nightly-\d{4}-\d{2}-\d{2}$")
for chemin in sorted(glob.glob(".github/workflows/*.yml")):
    wf = yaml.safe_load(open(chemin, encoding="utf-8"))
    nom_wf = chemin.split("/")[-1]
    for nom_job, job in (wf.get("jobs") or {}).items():
        lieu = f"{chemin}:{nom_job}"
        env_job = job.get("env") or {}
        if "TOOLCHAIN_FUZZ" in env_job:
            v = str(env_job["TOOLCHAIN_FUZZ"])
            if not NIGHTLY_DATEE.match(v):
                echecs.append(f"{lieu} : TOOLCHAIN_FUZZ={v}, attendu nightly-AAAA-MM-JJ")
            versions["nightly"].add((v, lieu))
        if "fuzz/fuzz.sh" in yaml.safe_dump(job) or "fuzz build" in yaml.safe_dump(job):
            if "TOOLCHAIN_FUZZ" not in env_job:
                echecs.append(f"{lieu} : joue le fuzz sans TOOLCHAIN_FUZZ (fuzz.sh prendrait la nightly du jour)")
        for etape in job.get("steps") or []:
            if not str(etape.get("uses", "")).startswith("dtolnay/rust-toolchain@"):
                continue
            chaine = str((etape.get("with") or {}).get("toolchain", ""))
            if "nightly" in chaine or "nightly" in str(etape.get("uses", "")).split("#")[0]:
                if not NIGHTLY_DATEE.match(chaine):
                    echecs.append(f"{lieu} : nightly non datée ({chaine or 'celle du jour'})")
                else:
                    versions["nightly"].add((chaine, lieu))
            elif nom_wf == "release.yml":
                if not STABLE_EXACTE.match(chaine):
                    echecs.append(f"{lieu} : compilateur de la publication sans version exacte ({chaine or 'stable du jour'})")
                else:
                    versions["rustc (release.yml)"].add((chaine, lieu))

for nom, occurrences in sorted(versions.items()):
    distinctes = {v for v, _ in occurrences}
    if len(distinctes) > 1:
        detail = ", ".join(f"{v} ({lieu})" for v, lieu in sorted(occurrences))
        echecs.append(f"{nom} : versions divergentes : {detail}")

if echecs:
    for e in echecs:
        print(f"  ✗ {e}", file=sys.stderr)
    sys.exit(1)
resume = ", ".join(f"{nom} {next(iter({v for v, _ in occ}))}" for nom, occ in sorted(versions.items()))
print(f"  ✓ outils épinglés et cohérents : {resume}")
PY
