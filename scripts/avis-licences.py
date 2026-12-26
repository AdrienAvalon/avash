#!/usr/bin/env python3
"""Rassemble les avis de licence des dépendances embarquées dans les binaires.

Usage : scripts/avis-licences.py [--verifier]

Sans option, réécrit THIRD_PARTY_LICENSES à la racine du dépôt ; avec
--verifier, le régénère en mémoire et échoue s'il diffère du fichier suivi.

Sources, hors ligne :
- Rust : `cargo metadata --locked --offline` de l'espace de travail et du
  processus RDP ; on suit les seules arêtes normales (ni dev, ni build) depuis
  les paquets livrés, pour les trois cibles publiées. Les textes sont lus dans
  le dossier de chaque paquet (registre cargo ou copie vendorisée).
- npm : les paquets de production de web/package-lock.json (ni dev ni
  devOptional), textes lus dans web/node_modules.
- Composants copiés dans le dépôt : polices et contenu de web/doom.

Les textes identiques ne sont écrits qu'une fois, avec la liste des paquets
qu'ils couvrent. Sortie triée : deux exécutions sur le même arbre donnent le
même fichier.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

RACINE = Path(__file__).resolve().parent.parent
SORTIE = RACINE / "THIRD_PARTY_LICENSES"
# Cibles des binaires publiés (release.yml) : les dépendances propres à
# d'autres plateformes (Android, iOS, wasm) n'entrent dans aucun binaire.
CIBLES = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-apple-darwin"]
RACINES_RUST = {
    ".": {"avash", "avash-ui"},
    "rdp-sidecar": {"avash-rdp"},
    "shell": {"avash-shell"},
}
MOTIF_LICENCE = re.compile(
    r"^(licen[cs]e|copying|notice|copyright|unlicense|ofl)([-._].*)?$", re.IGNORECASE
)
COPIES_DU_DEPOT = [
    ("MesloLGS Nerd Font Mono (web/public/fonts)", "web/public/fonts/LICENSE-MesloLGS-NerdFont.txt"),
    ("MesloLGS Nerd Font Mono (web/public/fonts)", "web/public/fonts/THIRD-PARTY-NOTICES.md"),
    ("Space Grotesk (web/public/fonts)", "web/public/fonts/licenses/SPACE-GROTESK-OFL.txt"),
    ("doomgeneric (web/doom/moteur.js)", "web/doom/LICENCE-moteur-GPL-2.txt"),
    ("Freedoom (web/doom/doom.wad)", "web/doom/LICENCE-freedoom-BSD.txt"),
    ("Freedoom (web/doom/doom.wad)", "web/doom/CREDITS-freedoom.txt"),
]
# Licences des jeux de glyphes fusionnés dans MesloLGS Nerd Font.
DOSSIER_GLYPHES = "web/public/fonts/licenses"


class Echec(Exception):
    pass


def normaliser(texte: str) -> str:
    lignes = [l.rstrip() for l in texte.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    while lignes and not lignes[-1]:
        lignes.pop()
    while lignes and not lignes[0]:
        lignes.pop(0)
    return "\n".join(lignes)


def lire(chemin: Path) -> str:
    return normaliser(chemin.read_bytes().decode("utf-8", errors="replace"))


def fichiers_de_licence(dossier: Path, declare: str | None = None) -> list[Path]:
    trouves = set()
    if declare:
        p = (dossier / declare).resolve()
        if p.is_file():
            trouves.add(p)
    if dossier.is_dir():
        for p in dossier.iterdir():
            if p.is_file() and MOTIF_LICENCE.match(p.name):
                trouves.add(p.resolve())
    return sorted(trouves, key=lambda p: p.name)


def paquets_rust() -> list[dict]:
    """Paquets atteints par des arêtes normales depuis les binaires livrés."""
    retenus: dict[tuple[str, str], dict] = {}
    for sous, noms in RACINES_RUST.items():
        manifeste = RACINE / sous / "Cargo.toml"
        try:
            brut = subprocess.run(
                ["cargo", "metadata", "--format-version", "1", "--locked", "--offline",
                 "--manifest-path", str(manifeste),
                 *[a for c in CIBLES for a in ("--filter-platform", c)]],
                check=True, capture_output=True, text=True,
            ).stdout
        except subprocess.CalledProcessError as e:
            raise Echec(f"cargo metadata a échoué pour {manifeste} :\n{e.stderr.strip()}") from e
        meta = json.loads(brut)
        par_id = {p["id"]: p for p in meta["packages"]}
        noeuds = {n["id"]: n for n in meta["resolve"]["nodes"]}
        membres = set(meta["workspace_members"])
        depart = [i for i in membres if par_id[i]["name"] in noms]
        if len(depart) != len(noms):
            raise Echec(f"{sous} : paquets livrés introuvables ({sorted(noms)})")
        vus, pile = set(depart), list(depart)
        while pile:
            for dep in noeuds[pile.pop()]["deps"]:
                if any(k.get("kind") is None for k in dep["dep_kinds"]) and dep["pkg"] not in vus:
                    vus.add(dep["pkg"])
                    pile.append(dep["pkg"])
        for i in vus - membres:
            p = par_id[i]
            retenus[(p["name"], p["version"])] = p
    return [retenus[k] for k in sorted(retenus)]


def paquets_npm() -> list[dict]:
    verrou = json.loads((RACINE / "web/package-lock.json").read_text(encoding="utf-8"))
    sortie = []
    for chemin, entree in verrou["packages"].items():
        if not chemin or entree.get("dev") or entree.get("devOptional"):
            continue
        dossier = RACINE / "web" / chemin
        manifeste = dossier / "package.json"
        if not manifeste.is_file():
            raise Echec(f"{manifeste.relative_to(RACINE)} absent : lancer `npm ci` dans web/")
        pj = json.loads(manifeste.read_text(encoding="utf-8"))
        nom = chemin.rsplit("node_modules/", 1)[1]
        auteur = pj.get("author")
        if isinstance(auteur, dict):
            auteur = auteur.get("name")
        sortie.append({
            "name": nom,
            "version": entree.get("version") or pj.get("version", "?"),
            "license": entree.get("license") or pj.get("license") or "?",
            "authors": [auteur] if auteur else [],
            "dossier": dossier,
        })
    return sorted(sortie, key=lambda p: (p["name"], p["version"]))


def generer() -> tuple[str, list[str]]:
    textes: dict[str, list[str]] = {}
    sans_fichier: list[str] = []
    inventaire_rust, inventaire_npm = [], []

    def couvrir(etiquette: str, texte: str) -> None:
        textes.setdefault(texte, []).append(etiquette)

    for p in paquets_rust():
        etiquette = f"{p['name']} {p['version']}"
        licence = p.get("license") or (f"voir {p['license_file']}" if p.get("license_file") else "?")
        inventaire_rust.append(f"{etiquette} ({licence})")
        dossier = Path(p["manifest_path"]).parent
        if not dossier.is_dir():
            raise Echec(f"sources de {etiquette} absentes : lancer `cargo fetch --locked`")
        fichiers = fichiers_de_licence(dossier, p.get("license_file"))
        if not fichiers:
            sans_fichier.append(f"crate {etiquette}")
            auteurs = ", ".join(p.get("authors") or []) or "non déclarés"
            couvrir(etiquette, f"Licence déclarée (SPDX) : {licence}\nAuteurs : {auteurs}")
        for f in fichiers:
            couvrir(etiquette, lire(f))

    for p in paquets_npm():
        etiquette = f"{p['name']} {p['version']}"
        inventaire_npm.append(f"{etiquette} ({p['license']})")
        fichiers = fichiers_de_licence(p["dossier"])
        if not fichiers:
            sans_fichier.append(f"npm {etiquette}")
            auteurs = ", ".join(p["authors"]) or "non déclarés"
            couvrir(etiquette, f"Licence déclarée (SPDX) : {p['license']}\nAuteurs : {auteurs}")
        for f in fichiers:
            couvrir(etiquette, lire(f))

    copies = list(COPIES_DU_DEPOT)
    for f in sorted((RACINE / DOSSIER_GLYPHES).glob("*.txt")):
        if f.name not in ("SPACE-GROTESK-OFL.txt",):
            copies.append(("MesloLGS Nerd Font Mono (web/public/fonts)", str(f.relative_to(RACINE))))
    for etiquette, chemin in copies:
        couvrir(etiquette, lire(RACINE / chemin))

    morceaux = [
        "Avash : avis de licence des composants tiers / third-party license notices",
        "",
        "Fichier généré par scripts/avis-licences.py, ne pas modifier à la main.",
        "Avash est distribué sous licence AGPL-3.0-or-later (fichier LICENSE).",
        "",
        f"== Paquets Rust ({len(inventaire_rust)}) ==",
        "",
        *inventaire_rust,
        "",
        f"== Paquets npm ({len(inventaire_npm)}) ==",
        "",
        *inventaire_npm,
        "",
        "== Composants copiés dans le dépôt ==",
        "",
        *sorted({e for e, _ in copies}),
        "",
        "== Textes de licence ==",
    ]
    ordre = sorted(textes.items(), key=lambda kv: (sorted(set(kv[1]))[0], kv[0]))
    for n, (texte, qui) in enumerate(ordre, 1):
        morceaux += [
            "",
            "-" * 78,
            f"[{n}] " + ", ".join(sorted(set(qui))),
            "-" * 78,
            "",
            texte,
        ]
    return "\n".join(morceaux) + "\n", sorted(sans_fichier)


def main() -> int:
    verifier = "--verifier" in sys.argv[1:]
    try:
        contenu, sans_fichier = generer()
    except Echec as e:
        print(f"avis-licences : {e}", file=sys.stderr)
        return 2
    if verifier:
        actuel = SORTIE.read_text(encoding="utf-8") if SORTIE.is_file() else ""
        if actuel != contenu:
            print("THIRD_PARTY_LICENSES n'est plus à jour : lancer scripts/avis-licences.py",
                  file=sys.stderr)
            return 1
        print("avis de licence à jour")
        return 0
    SORTIE.write_text(contenu, encoding="utf-8")
    print(f"{SORTIE.relative_to(RACINE)} : {len(contenu.encode())} octets")
    for s in sans_fichier:
        print(f"  sans fichier de licence : {s}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
