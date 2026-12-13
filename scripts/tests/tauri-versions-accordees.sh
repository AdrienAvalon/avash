#!/usr/bin/env bash
# Contrôle reproductible : chaque paquet npm `@tauri-apps/*` du front a la même
# version majeure.mineure que son pendant Rust dans Cargo.lock
# (`@tauri-apps/api` et `tauri`, `@tauri-apps/plugin-X` et `tauri-plugin-X`).
#
# tauri-cli refuse normalement de construire quand les deux côtés divergent
# (« Found version mismatched Tauri packages »), mais il lit les paquets npm du
# dossier qui porte le package.json le plus proche : ici le marqueur vide de
# crates/avash-ui/ (dependabot-couvre-tous-les-verrous.sh). Il ne compare donc
# rien. Et Dependabot met à jour npm et cargo dans des groupes séparés : l'API
# JavaScript peut prendre une mineure d'avance sur le crate, et appeler une
# commande ou passer une option que le côté Rust ne connaît pas encore, ce que
# ni tsc ni les tests unitaires ne voient.
#
# Un paquet `@tauri-apps/plugin-X` sans `tauri-plugin-X` côté Rust est refusé
# aussi : le front appellerait un greffon absent. L'inverse est admis (un
# greffon Rust peut servir sans API JavaScript).
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import json
import sys
import tomllib

npm = {}
paquets = json.load(open("web/package-lock.json", encoding="utf-8"))["packages"]
for chemin, info in paquets.items():
    prefixe = "node_modules/@tauri-apps/"
    if chemin.startswith(prefixe) and "/" not in chemin[len(prefixe):]:
        npm["@tauri-apps/" + chemin[len(prefixe):]] = info["version"]

cargo = {}
with open("Cargo.lock", "rb") as f:
    for p in tomllib.load(f)["package"]:
        if p["name"] == "tauri" or p["name"].startswith("tauri-plugin-"):
            cargo.setdefault(p["name"], set()).add(p["version"])


def mineure(version):
    return ".".join(version.split(".")[:2])


echecs = []
for nom, version in sorted(npm.items()):
    court = nom.split("/", 1)[1]
    if court == "api":
        pendant = "tauri"
    elif court.startswith("plugin-"):
        pendant = "tauri-" + court
    else:
        continue  # cli, outils : sans pendant livré
    versions = cargo.get(pendant)
    if not versions:
        echecs.append(f"{nom} {version} : aucun {pendant} dans Cargo.lock")
        continue
    if {mineure(v) for v in versions} != {mineure(version)}:
        echecs.append(
            f"{nom} {version} contre {pendant} {', '.join(sorted(versions))} : "
            "majeure.mineure différentes"
        )

if echecs:
    print("Versions Tauri désaccordées entre web/package-lock.json et Cargo.lock :")
    for e in echecs:
        print(f"  - {e}")
    print("Aligner les deux côtés sur la même mineure (npm et cargo en même temps).")
    sys.exit(1)
print(f"Versions Tauri accordées ({len(npm)} paquets npm comparés).")
PY
