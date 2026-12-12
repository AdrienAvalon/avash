#!/usr/bin/env bash
# Contrôle reproductible du manifeste de mise à jour (latest.json) produit par
# le job `publier` de .github/workflows/release.yml.
#
# L'étape réelle est jouée telle quelle sur des dossiers factices
# (`artefacts/`, `signatures/`) :
#   1. avec des paquets qui portent la version du tag et leurs signatures, le
#      manifeste annonce exactement linux-x86_64 (AppImage), windows-x86_64
#      (setup NSIS) et darwin-aarch64 (archive .app), aux adresses des
#      fichiers réellement construits. Les paquets .deb et .rpm n'y figurent
#      pas : une installation par paquet est mise à jour par son gestionnaire
#      (crates/avash-ui/src/commands/maj.rs), et une signature sans usage n'a
#      pas à exister ;
#   2. des paquets d'une autre version que le tag (tag posé sur le mauvais
#      commit, oubli d'un emplacement de version) arrêtent la publication, au
#      lieu d'annoncer à toutes les installations une mise à jour introuvable ;
#   3. un fichier sans sa signature, ou deux AppImage, l'arrêtent aussi ;
#   4. l'archive macOS porte la version dans son nom, comme les autres : le
#      greffon ne lie la version à la signature que par le nom du fichier
#      signé (commentaire de confiance de minisign), et une archive
#      `Avash.app.tar.gz` sans numéro est refusée ;
#   5. le job `build` nomme ainsi l'archive avant de l'envoyer, donc avant sa
#      signature.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import json
import os
import subprocess
import sys
import tempfile

import yaml

etapes = yaml.safe_load(open(".github/workflows/release.yml", encoding="utf-8"))["jobs"]["publier"]["steps"]
run = next(e["run"] for e in etapes if e.get("name", "").startswith("Manifeste de mise à jour"))
echecs = []
BASE = "https://github.com/essai/essai/releases/download/v1.2.3"


def jouer(fichiers, signes):
    """Joue l'étape ; rend (code, manifeste ou None)."""
    with tempfile.TemporaryDirectory() as d:
        for f in fichiers:
            chemin = os.path.join(d, "artefacts", "avash-x", f)
            os.makedirs(os.path.dirname(chemin), exist_ok=True)
            open(chemin, "w").write("paquet")
        os.makedirs(os.path.join(d, "signatures"))
        for f in signes:
            open(os.path.join(d, "signatures", os.path.basename(f) + ".sig"), "w").write("sig-" + os.path.basename(f))
        r = subprocess.run(["bash", "-e", "-c", run], cwd=d, capture_output=True, text=True,
                           env={"PATH": os.environ["PATH"], "GITHUB_REF_NAME": "v1.2.3", "GITHUB_REPOSITORY": "essai/essai"})
        manifeste = None
        if r.returncode == 0:
            manifeste = json.load(open(os.path.join(d, "latest.json"), encoding="utf-8"))
        return r.returncode, manifeste, r.stderr


BONS = ["appimage/Avash_1.2.3_amd64.AppImage", "nsis/Avash_1.2.3_x64-setup.exe", "macos/Avash_1.2.3_aarch64.app.tar.gz",
        "deb/Avash_1.2.3_amd64.deb", "rpm/Avash-1.2.3-1.x86_64.rpm"]
MAJ = BONS[:3]

code, m, err = jouer(BONS, MAJ)
if code != 0:
    echecs.append(f"paquets conformes refusés :\n{err}")
else:
    attendu = {
        "linux-x86_64": ("Avash_1.2.3_amd64.AppImage",),
        "windows-x86_64": ("Avash_1.2.3_x64-setup.exe",),
        "darwin-aarch64": ("Avash_1.2.3_aarch64.app.tar.gz",),
    }
    if set(m["platforms"]) != set(attendu):
        echecs.append(f"plateformes {sorted(m['platforms'])}, attendues {sorted(attendu)} (ni deb ni rpm)")
    for p, (nom,) in attendu.items():
        e = m["platforms"].get(p, {})
        if e.get("url") != f"{BASE}/{nom}" or e.get("signature") != f"sig-{nom}":
            echecs.append(f"{p} : {e} au lieu de l'adresse et de la signature de {nom}")
    if m.get("version") != "1.2.3":
        echecs.append(f"version {m.get('version')} au lieu de 1.2.3")

AUTRE = [f.replace("1.2.3", "1.2.2") for f in BONS]
if jouer(AUTRE, AUTRE[:3])[0] == 0:
    echecs.append("des paquets 1.2.2 sont annoncés sous le tag v1.2.3")
if jouer(BONS, MAJ[:2])[0] == 0:
    echecs.append("l'archive macOS est annoncée sans sa signature")
if jouer(BONS + ["appimage/Avash_1.2.3_amd64-bis.AppImage"], MAJ)[0] == 0:
    echecs.append("deux AppImage : le manifeste en choisit une au hasard")
SANS_NUMERO = [f.replace("Avash_1.2.3_aarch64.app.tar.gz", "Avash.app.tar.gz") for f in BONS]
if jouer(SANS_NUMERO, SANS_NUMERO[:3])[0] == 0:
    echecs.append("l'archive macOS sans numéro de version est annoncée")

# 5. Le build nomme l'archive macOS d'après la version, avant l'envoi.
build = yaml.safe_load(open(".github/workflows/release.yml", encoding="utf-8"))["jobs"]["build"]["steps"]
noms = [e.get("name", "") for e in build]
archive = next((e for e in build if "scripts/archiver-app-macos.sh" in str(e.get("run", ""))), None)
if archive is None or 'Avash_${version}_aarch64.app.tar.gz' not in archive["run"]:
    echecs.append("build : l'archive macOS n'est pas renommée Avash_<version>_aarch64.app.tar.gz")
elif noms.index(archive.get("name", "")) > next(i for i, e in enumerate(build) if str(e.get("uses", "")).startswith("actions/upload-artifact@")):
    echecs.append("build : l'archive macOS est renommée après l'envoi")

if echecs:
    for e in echecs:
        print("  ✗ latest.json :", e, file=sys.stderr)
    sys.exit(1)
print("  ✓ latest.json annonce les trois fichiers construits aux bonnes adresses, et refuse une version qui n'est pas celle du tag")
PY
