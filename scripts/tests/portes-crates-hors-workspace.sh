#!/usr/bin/env bash
# Contrôle reproductible : la règle des « portes » de CONTRIBUTING.md ne
# sur-promet pas le hook de pré-commit, et les portes qu'elle déclare
# obligatoires jouent réellement les tests des crates hors espace de travail.
# Le hook, barrière rapide, ne joue que le workspace et le processus RDP, pas
# les tests de test-rdp-server ni de test-vnc-server : la règle ne doit pas le
# compter parmi les portes obligatoires.
#
# Deux invariants :
#   1. Les portes obligatoires (check.sh, ci.yml) lancent
#      bien `cargo test` pour test-rdp-server ET test-vnc-server.
#   2. Si le hook n'exécute pas ces serveurs, la règle de CONTRIBUTING.md ne
#      doit pas l'énumérer parmi les portes sur lesquelles tout crate hors
#      workspace « doit être branché ».
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import pathlib
import re
import sys

SERVEURS = ("test-rdp-server", "test-vnc-server")
echecs = []

def lit(nom):
    return pathlib.Path(nom).read_text(encoding="utf-8")

# --- Invariant 1 : les portes obligatoires jouent les deux serveurs ---------
# On cherche, dans chaque porte, une ligne « cargo test » qui vise le serveur :
# check.sh la lance dans son dossier (`run … "$SERVEUR_RDP" cargo test`), ci.yml
# par une boucle « for s in … test-rdp-server …; do … cargo test
# --manifest-path "$s/Cargo.toml" … done ». Le nom et la commande présents
# ailleurs dans le fichier ne prouvent rien.
VARIABLES = {"$SERVEUR_RDP": "test-rdp-server", "$SERVEUR_VNC": "test-vnc-server"}


def serveurs_testes(texte):
    testes, boucle = set(), []
    for ligne in texte.splitlines():
        nue = ligne.strip()
        if nue.startswith("#"):
            continue
        entete = re.match(r"for (\w+) in (.+?); do$", nue)
        if entete:
            boucle = [(entete.group(1), entete.group(2).split())]
        elif nue == "done":
            boucle = []
        if not re.search(r"\bcargo test\b", nue):
            continue
        for nom, valeurs in boucle:
            if f'--manifest-path "${nom}/Cargo.toml"' in nue:
                testes.update(valeurs)
        for serveur in SERVEURS:
            if f"--manifest-path {serveur}/Cargo.toml" in nue:
                testes.add(serveur)
        for variable, serveur in VARIABLES.items():
            if f'"{variable}" cargo test' in nue:
                testes.add(serveur)
    return testes


portes = {
    "check.sh": lit("check.sh"),
    ".github/workflows/ci.yml": lit(".github/workflows/ci.yml"),
}
for porte, texte in portes.items():
    for serveur in sorted(set(SERVEURS) - serveurs_testes(texte)):
        echecs.append(
            f"{porte} : aucun `cargo test` ne vise {serveur}, la porte "
            f"obligatoire ne joue plus ses tests"
        )

# --- Invariant 2 : le hook ne doit pas être sur-promis par la règle ----------
hook = pathlib.Path("scripts/hooks/pre-commit").read_text(encoding="utf-8")
# Le hook « joue » un serveur s'il lance ses tests. On exige la conjonction du
# nom du serveur et d'un `cargo test` : le seul fait de nommer le dossier ne
# suffit pas (le hook ne le nomme d'ailleurs pas aujourd'hui).
hook_joue_serveurs = "cargo test" in hook and all(s in hook for s in SERVEURS)

contributing = lit("CONTRIBUTING.md")
# La règle : la phrase impérative « … hors de l'espace de travail doit être
# branchée … »
# suivie de l'énumération des portes, jusqu'à la fin du bloc de citation (une
# ligne qui ne commence plus par « > »).
lignes = contributing.splitlines()
regle = None
for i, ligne in enumerate(lignes):
    if "hors de l'espace de travail doit être branché" in ligne:
        bloc = []
        j = i
        while j < len(lignes) and lignes[j].lstrip().startswith(">"):
            bloc.append(lignes[j])
            j += 1
        regle = (i + 1, "\n".join(bloc))
        break

if regle is None:
    echecs.append(
        "CONTRIBUTING.md : règle « tout crate hors de l'espace de travail doit être "
        "branchée … » introuvable (a-t-elle été renommée ?)"
    )
else:
    no_ligne, texte_regle = regle
    # On aplatit le bloc de citation (« > » et retours à la ligne retirés) puis
    # on n'inspecte QUE l'énumération des portes : le segment entre le tiret ou
    # les deux-points qui l'introduisent et la fin de sa phrase. Un point suivi d'une espace et d'une
    # majuscule borne la phrase, ni « check.sh » ni « ci.yml » ne s'y trompent
    # (leur point est suivi d'une minuscule). Ainsi une phrase ULTÉRIEURE qui
    # nomme le hook pour dire qu'il n'est PAS une porte obligatoire (« Le hook
    # reste une barrière rapide… ») n'est pas comptée comme une énumération.
    plat = " ".join(
        ligne.lstrip().lstrip(">").strip() for ligne in texte_regle.splitlines()
    )
    apres_tiret = re.search(r"(?:—|\s:)(.*)", plat)
    enumeration = ""
    if apres_tiret:
        zone = apres_tiret.group(1)
        borne = re.search(r"\.\s+[A-ZÀ-Ý]", zone)
        enumeration = zone[: borne.start()] if borne else zone
    nomme_le_hook = "hook" in enumeration
    if nomme_le_hook and not hook_joue_serveurs:
        echecs.append(
            f"CONTRIBUTING.md:{no_ligne} : la règle énumère le hook de "
            f"pré-commit parmi les portes où tout crate hors workspace doit "
            f"être branché, alors que le hook ne joue pas les tests des "
            f"serveurs de test. Sortir le hook de la liste des portes "
            f"obligatoires (barrière rapide : workspace + processus RDP)."
        )

if echecs:
    for e in echecs:
        print(f"  ✗ {e}", file=sys.stderr)
    sys.exit(1)

print(
    "  ✓ les portes obligatoires jouent les serveurs de test ; "
    "la règle ne sur-promet pas le hook"
)
PY
