#!/usr/bin/env python3
"""Rassemble les tranches d'une campagne de mutation en un score par groupe.

Usage : scripts/mutation-bilan.py, depuis le dossier qui porte `tranches/`

`tranches/` porte un sous-dossier par tranche, nommé comme son artefact
(`mutants-<groupe>-<k>-sur-<n>`), avec le `outcomes.json` de cargo-mutants.
Écrit en Markdown, pour le résumé du job : par groupe, les mutants attrapés,
manqués, en délai dépassé et non viables, le score (attrapés sur attrapés plus
manqués), puis les survivants.

Les tranches attendues se lisent dans `MUTATION_PLAN` (la matrice écrite par
scripts/mutation-plan.py) quand la variable est posée : un groupe dont aucune
tranche n'est arrivée figure alors au relevé, à zéro. Sans elle, le nombre
attendu vient du nom des tranches reçues.

Une tranche ne compte comme reçue que si son `outcomes.json` se lit et que sa
ligne de base (l'arbre non muté) a passé : sans cela, elle n'a jugé aucun
mutant. Quand le plan dit combien de mutants le groupe compte, le nombre
d'issues lues doit l'égaler.

Sort en erreur si une tranche manque ou si un groupe est incomplet : un relevé
incomplet n'est pas un score.
"""
import collections
import json
import os
import re
import sys

# Là où le job de bilan dépose les artefacts. Un nom fixe : le script ne lit
# aucun chemin venu de sa ligne de commande.
DOSSIER = "tranches"
NOM = re.compile(r"^mutants-(?P<groupe>.+)-(?P<k>\d+)-sur-(?P<n>\d+)$")
LIBELLES = [
    ("CaughtMutant", "attrapés"),
    ("MissedMutant", "manqués"),
    ("Timeout", "délais dépassés"),
    ("Unviable", "non viables"),
]


def survivant(mutant):
    """Une ligne lisible pour un mutant manqué. `function` est nul pour un
    mutant hors de toute fonction (constante, garde de `match` d'un bloc)."""
    fonction = (mutant.get("function") or {}).get("function_name") or "(hors fonction)"
    ligne = mutant.get("span", {}).get("start", {}).get("line", "?")
    return f"{mutant.get('file', '?')}:{ligne} {fonction} : {mutant.get('replacement', '?')}"


def groupe_vide(attendues, mutants=None):
    return {
        "attendues": attendues,
        "mutants": mutants,
        "recues": set(),
        "lus": 0,
        "comptes": collections.Counter(),
        "survivants": [],
    }


def issues_de(chemin):
    """Les issues d'une tranche, ou None si elle n'a rien jugé : fichier absent
    ou illisible (job coupé en pleine écriture), ligne de base en échec."""
    try:
        with open(chemin, encoding="utf-8") as f:
            issues = json.load(f)["outcomes"]
    except (OSError, ValueError, KeyError, TypeError):
        return None
    bases = [i for i in issues if isinstance(i, dict) and i.get("scenario") == "Baseline"]
    if any(i.get("summary") != "Success" for i in bases):
        return None
    return [i for i in issues if isinstance(i, dict)]


def lire():
    groupes = collections.OrderedDict()
    plan = os.environ.get("MUTATION_PLAN")
    if plan:
        for ligne in json.loads(plan)["include"]:
            groupes.setdefault(
                ligne["nom"], groupe_vide(int(ligne["tranche"].split("/")[1]), ligne.get("mutants"))
            )
    presents = sorted(os.listdir(DOSSIER)) if os.path.isdir(DOSSIER) else []
    for nom in presents:
        trouve = NOM.match(nom)
        if not trouve:
            continue
        groupe = groupes.setdefault(trouve["groupe"], groupe_vide(int(trouve["n"])))
        issues = issues_de(os.path.join(DOSSIER, nom, "outcomes.json"))
        if issues is None:
            continue
        groupe["recues"].add(int(trouve["k"]))
        for issue in issues:
            scenario = issue.get("scenario")
            if not isinstance(scenario, dict) or "Mutant" not in scenario:
                continue
            groupe["lus"] += 1
            groupe["comptes"][issue.get("summary")] += 1
            if issue.get("summary") == "MissedMutant":
                groupe["survivants"].append(survivant(scenario["Mutant"]))
    return groupes


def main():
    if len(sys.argv) != 1:
        sys.exit(__doc__)
    groupes = lire()
    if not groupes:
        sys.exit("mutation-bilan : aucune tranche trouvée, aucun score.")
    incomplets = []
    print("## Mutation : bilan de la campagne\n")
    print("| Groupe | Tranches | " + " | ".join(l for _, l in LIBELLES) + " | Score |")
    print("|---|---:|" + "---:|" * (len(LIBELLES) + 1))
    for nom, g in groupes.items():
        c = g["comptes"]
        juges = c["CaughtMutant"] + c["MissedMutant"]
        score = f"{100 * c['CaughtMutant'] / juges:.1f} %" if juges else "sans objet"
        manque = len(g["recues"]) < g["attendues"]
        # Toutes les tranches sont là mais l'une s'est arrêtée en route.
        ecart = g["mutants"] is not None and g["lus"] != g["mutants"]
        if manque or ecart:
            incomplets.append(f"{nom} ({g['lus']} mutants lus sur {g['mutants']})" if ecart else nom)
            score += " (incomplet)"
        print(
            f"| {nom} | {len(g['recues'])}/{g['attendues']} | "
            + " | ".join(str(c[cle]) for cle, _ in LIBELLES)
            + f" | {score} |"
        )
    for nom, g in groupes.items():
        if g["survivants"]:
            print(f"\n### Survivants : {nom}\n\n```")
            for ligne in sorted(g["survivants"]):
                print(ligne)
            print("```")
    if incomplets:
        print(
            f"\nTranches manquantes ou incomplètes pour : {', '.join(incomplets)}. "
            "Le score de ces groupes n'est pas un verdict."
        )
        sys.exit(1)


if __name__ == "__main__":
    main()
