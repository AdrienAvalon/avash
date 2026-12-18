#!/usr/bin/env python3
"""Découpe la campagne de mutation en tranches qui tiennent dans un job.

Usage : scripts/mutation-plan.py [--liste]

Chaque groupe de modules compte ses mutants (`cargo mutants --list`) et se
découpe en tranches d'au plus `par_tranche` mutants : un job de mutation joue
une tranche (`--shard`, compté de zéro). Le découpage se recalcule à chaque passage : un
module qui grossit prend une tranche de plus, au lieu de dépasser la limite de
temps de son job sans rendre de mesure.

Sans option, écrit `matrice=<JSON>` pour `$GITHUB_OUTPUT` (matrice du job
`mutation` de qualite.yml). Avec `--liste`, un tableau lisible.

Sort en erreur si un fichier désigné n'existe plus ou si un groupe ne compte
aucun mutant : un filtre qui ne désigne plus rien ne mesure rien.
"""
import json
import math
import os
import subprocess
import sys

RACINE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# `par_tranche` vise une heure et demie de campagne : un mutant du cœur coûte
# environ une minute (compilation puis tests de l'espace de travail), un mutant
# du processus RDP une demi-minute. Les délais dépassés (cinq minutes chacun)
# s'y ajoutent, d'où la marge sous la limite du job.
GROUPES = [
    {
        "nom": "coeur",
        "titre": "cœur : ssh.rs, keys.rs, secrets.rs, lib.rs",
        "racine": ".",
        "cible": "-p avash",
        "fichiers": [
            "crates/avash/src/ssh.rs",
            "crates/avash/src/keys.rs",
            "crates/avash/src/secrets.rs",
            "crates/avash/src/lib.rs",
        ],
        "par_tranche": 100,
    },
    {
        "nom": "sftp",
        "titre": "cœur : sftp.rs",
        "racine": ".",
        "cible": "-p avash",
        "fichiers": ["crates/avash/src/sftp.rs"],
        "par_tranche": 100,
    },
    {
        "nom": "journal",
        "titre": "cœur : journal_commandes.rs",
        "racine": ".",
        "cible": "-p avash",
        "fichiers": ["crates/avash/src/journal_commandes.rs"],
        "par_tranche": 100,
    },
    # Le journal des sessions : format chiffré, clés, repérage des mots de
    # passe tapés et masquage des documents.
    {
        "nom": "journal-session",
        "titre": "cœur : journal/format.rs, cles.rs, secrets_terminal.rs, doc/masquage.rs",
        "racine": ".",
        "cible": "-p avash",
        "fichiers": [
            "crates/avash/src/journal/format.rs",
            "crates/avash/src/journal/cles.rs",
            "crates/avash/src/journal/secrets_terminal.rs",
            "crates/avash/src/journal/doc/masquage.rs",
        ],
        "par_tranche": 100,
    },
    # Hors espace de travail : `-d` désigne le crate, et les filtres se lisent
    # depuis sa racine.
    {
        "nom": "processus-rdp",
        "titre": "processus RDP : disque.rs, empreintes.rs, acces_local.rs, vnc_tls.rs",
        "racine": "rdp-sidecar",
        "cible": "-d rdp-sidecar",
        "fichiers": ["src/disque.rs", "src/empreintes.rs", "src/acces_local.rs", "src/vnc_tls.rs"],
        "par_tranche": 200,
    },
    # Ce qu'un serveur RDP non authentifié atteint, et les fichiers qu'il nomme.
    {
        "nom": "processus-rdp-serveur",
        "titre": "processus RDP : securite_standard.rs, fichiers.rs, tls_herite.rs",
        "racine": "rdp-sidecar",
        "cible": "-d rdp-sidecar",
        "fichiers": ["src/securite_standard.rs", "src/fichiers.rs", "src/tls_herite.rs"],
        "par_tranche": 200,
    },
]


def filtres(groupe):
    return " ".join(f"-f {f}" for f in groupe["fichiers"])


def compter(groupe):
    """Le nombre de mutants du groupe, tel que cargo-mutants les énumère."""
    for f in groupe["fichiers"]:
        chemin = os.path.join(RACINE, groupe["racine"], f)
        if not os.path.isfile(chemin):
            sys.exit(f"mutation-plan : {groupe['nom']} désigne un fichier absent : {chemin}")
    commande = ["cargo", "mutants", *groupe["cible"].split(), *filtres(groupe).split(), "--list"]
    sortie = subprocess.run(commande, cwd=RACINE, capture_output=True, text=True)
    if sortie.returncode != 0:
        sys.exit(f"mutation-plan : `{' '.join(commande)}` a rendu {sortie.returncode} :\n{sortie.stderr}")
    nombre = sum(1 for ligne in sortie.stdout.splitlines() if ligne.strip())
    if nombre == 0:
        sys.exit(f"mutation-plan : {groupe['nom']} ne compte aucun mutant, ses filtres ne désignent plus rien")
    return nombre


def decouper(groupe, nombre):
    """Les jobs d'un groupe de `nombre` mutants. `tranche` se lit de 1 à n
    (titre du job, nom de l'artefact) ; `eclat` est ce que lit `--shard`, que
    cargo-mutants compte de 0 à n-1."""
    tranches = math.ceil(nombre / groupe["par_tranche"])
    return [
        {
            "nom": groupe["nom"],
            "titre": groupe["titre"],
            "cible": groupe["cible"],
            "filtres": filtres(groupe),
            "tranche": f"{k}/{tranches}",
            "eclat": f"{k - 1}/{tranches}",
            "artefact": f"mutants-{groupe['nom']}-{k}-sur-{tranches}",
            "mutants": nombre,
        }
        for k in range(1, tranches + 1)
    ]


def plan():
    lignes = []
    for groupe in GROUPES:
        lignes.extend(decouper(groupe, compter(groupe)))
    return lignes


def main():
    lignes = plan()
    if "--liste" in sys.argv[1:]:
        vus = {}
        for ligne in lignes:
            vus[ligne["nom"]] = (ligne["mutants"], ligne["tranche"].split("/")[1])
        for nom, (mutants, tranches) in vus.items():
            print(f"{nom:24} {mutants:5} mutants, {tranches} tranche(s)")
        print(f"{'total':24} {sum(m for m, _ in vus.values()):5} mutants, {len(lignes)} jobs")
        return
    print("matrice=" + json.dumps({"include": lignes}, ensure_ascii=False, separators=(",", ":")))


if __name__ == "__main__":
    main()
