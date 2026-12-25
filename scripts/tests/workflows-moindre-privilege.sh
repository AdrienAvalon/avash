#!/usr/bin/env bash
# Contrôle reproductible : les workflows tiennent le moindre privilège.
#
#   1. toute action tierce ou officielle est épinglée par un SHA de 40
#      caractères (un tag se déplace : `@v7` exécuterait demain un autre code) ;
#   2. le jeton par défaut d'un workflow ne fait que lire le contenu
#      (`contents: read` ou rien) ; `read-all` et `write-all` sont refusés
#      partout ;
#   3. un droit d'écriture (ou `id-token`) n'est accordé qu'aux jobs de la
#      liste ci-dessous, et exactement ceux qu'elle dit ;
#   4. un job qui détient un tel droit n'exécute que des actions de GitHub
#      (`actions/*`, `github/codeql-action/*`), sauf l'exception nommée du
#      Scorecard : une action tierce y aurait le jeton d'écriture, et un outil
#      téléchargé à l'exécution pourrait réécrire ce qui est publié ou atteste ;
#   5. les déclencheurs de chaque workflow sont ceux de la liste ; jamais
#      `pull_request_target` ni `workflow_run`, qui exécutent le code d'une PR
#      avec les droits du dépôt ; Release ne part que sur un tag ;
#   6. aucune entrée contrôlée par un tiers (`github.event.*`,
#      `github.head_ref`, `inputs.*`) n'est interpolée dans un `run:` : elle
#      passe par `env:` ;
#   7. chaque job a un `timeout-minutes` (un exécuteur bloqué tient sinon six
#      heures) ;
#   8. aucune étape de release.yml, promouvoir.yml ni securite.yml ne porte
#      `continue-on-error` : un contrôle qui conditionne une publication ne se
#      tait pas.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import glob
import re
import sys

import yaml

ECRITURE = {
    "release.yml:publier": {"contents", "id-token", "attestations"},
    "promouvoir.yml:promouvoir": {"contents"},
    "securite.yml:codeql": {"security-events"},
    "securite.yml:scorecard": {"security-events", "id-token"},
    "pages.yml:publier": {"pages", "id-token"},
}
# Action non GitHub admise dans un job qui écrit : le Scorecard publie son
# résultat par un jeton OIDC, et n'existe que sous cette forme.
EXCEPTIONS = {"securite.yml:scorecard": ("ossf/scorecard-action@",)}
ACTIONS_GITHUB = ("actions/", "github/codeql-action/")
DECLENCHEURS = {
    "ci.yml": {"push", "pull_request", "workflow_dispatch"},
    "release.yml": {"push", "workflow_dispatch"},
    "promouvoir.yml": {"workflow_dispatch"},
    "securite.yml": {"push", "pull_request", "schedule"},
    "qualite.yml": {"schedule", "workflow_dispatch"},
    "pages.yml": {"push", "workflow_dispatch"},
    "banc.yml": {"pull_request", "schedule", "workflow_dispatch"},
    "essai-windows.yml": {"workflow_dispatch"},
}
NON_FIABLE = re.compile(r"\$\{\{[^}]*\b(github\.event\.|github\.head_ref|inputs\.)")
SHA = re.compile(r"^[^@\s]+@[0-9a-f]{40}$")
SANS_ECHEC_TU = ("release.yml", "promouvoir.yml", "securite.yml")
echecs = []


def droits(bloc):
    if bloc is None:
        return None
    if isinstance(bloc, str):
        return bloc
    return {k: v for k, v in bloc.items()}


fichiers = sorted(glob.glob(".github/workflows/*.yml"))
for chemin in fichiers:
    nom_wf = chemin.split("/")[-1]
    texte = open(chemin, encoding="utf-8").read()
    if re.search(r"\b(read-all|write-all)\b", texte):
        echecs.append(f"{nom_wf} : `read-all` ou `write-all` accorde des droits sans les nommer")
    wf = yaml.safe_load(texte)
    # PyYAML lit la clé `on` comme le booléen True.
    on = wf.get("on", wf.get(True))
    declencheurs = set(on) if isinstance(on, dict) else ({on} if isinstance(on, str) else set(on or []))
    for interdit in ("pull_request_target", "workflow_run"):
        if interdit in declencheurs:
            echecs.append(f"{nom_wf} : déclencheur {interdit} (code d'une PR avec les droits du dépôt)")
    attendus = DECLENCHEURS.get(nom_wf)
    if attendus is None:
        echecs.append(f"{nom_wf} : workflow inconnu de la liste des déclencheurs de cette garde")
    elif declencheurs != attendus:
        echecs.append(f"{nom_wf} : déclencheurs {sorted(declencheurs)}, attendus {sorted(attendus)}")
    if nom_wf == "release.yml":
        push = (on or {}).get("push") or {}
        if set(push) != {"tags"}:
            echecs.append(f"release.yml : `push` déclenche sur {sorted(push)}, la publication ne part que d'un tag")
    p = droits(wf.get("permissions"))
    if p not in ({"contents": "read"}, {}):
        echecs.append(f"{nom_wf} : droits du workflow {p}, attendu `contents: read` (chaque job élargit ce qu'il lui faut)")
    for nom_job, job in (wf.get("jobs") or {}).items():
        court = f"{nom_wf}:{nom_job}"
        if "timeout-minutes" not in job:
            echecs.append(f"{court} : aucun `timeout-minutes`")
        pj = droits(job.get("permissions"))
        if isinstance(pj, str):
            echecs.append(f"{court} : droits « {pj} »")
            pj = {}
        ecrit = {k for k, v in (pj or {}).items() if v == "write"}
        attendu = ECRITURE.get(court, set())
        if ecrit != attendu:
            echecs.append(f"{court} : droits d'écriture {sorted(ecrit)}, attendus {sorted(attendu)}")
        for etape in job.get("steps") or []:
            uses = str(etape.get("uses", ""))
            nom = etape.get("name") or uses.split("@")[0] or "run"
            if uses and not uses.startswith("./") and not SHA.match(uses):
                echecs.append(f"{court} : « {uses} » n'est pas épinglée par un SHA de 40 caractères")
            if uses and ecrit and not uses.startswith(ACTIONS_GITHUB) and not uses.startswith(EXCEPTIONS.get(court, ("\0",))):
                echecs.append(f"{court} : l'action tierce {uses.split('@')[0]} tourne dans un job qui écrit ou atteste")
            run = str(etape.get("run", ""))
            if NON_FIABLE.search(run):
                echecs.append(f"{court} : l'étape « {nom} » interpole une entrée d'événement dans son script (passer par env:)")
            if nom_wf in SANS_ECHEC_TU and etape.get("continue-on-error"):
                echecs.append(f"{court} : l'étape « {nom} » porte continue-on-error")
        if nom_wf in SANS_ECHEC_TU and job.get("continue-on-error"):
            echecs.append(f"{court} : le job porte continue-on-error")

for court in ECRITURE:
    nom_wf, nom_job = court.split(":")
    if not any(c.endswith("/" + nom_wf) for c in fichiers):
        echecs.append(f"{court} : workflow absent, la liste de cette garde est à revoir")

if echecs:
    for e in echecs:
        print(f"  ✗ {e}", file=sys.stderr)
    sys.exit(1)
print(f"  ✓ {len(fichiers)} workflows : actions épinglées, jetons au plus juste, déclencheurs connus, entrées hors des scripts, délais posés")
PY
