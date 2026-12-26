#!/usr/bin/env bash
# Contrôle reproductible : le shell incorporé (`shell/`, avash-shell) entre
# dans les paquets Windows, et seulement dans ceux-là.
#
#   1. `tauri.windows.conf.json` remplace la liste `externalBin` de
#      `tauri.conf.json` (fusion par remplacement) : elle doit reprendre tout
#      ce que la liste commune porte, sinon le paquet Windows perdrait le
#      processus RDP, et y ajouter le shell. La liste commune, elle, ne le
#      porte pas ;
#   2. la publication construit le shell sous Windows, le dépose sous le nom
#      que Tauri attend, contrôle son durcissement et ses imports, et le met
#      dans la version portable ;
#   3. les suites de bout en bout de Linux et de Windows posent le vrai shell
#      à côté de l'application : sans lui, le scénario du terminal local ne
#      vérifierait que son absence ;
#   4. `verifier-paquets.py` exige le shell dans un paquet Windows et le refuse
#      dans les autres, image disque de macOS comprise ;
#   5. tout ce qui compile l'application sous Windows sans passer par la
#      publication dépose aussi le shell, sans quoi Tauri refuse de compiler :
#      le cœur Windows de la CI et le banc.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import json
import pathlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile

echecs = []
SHELL = "binaries/avash-shell"

# 1. Les deux listes.
commune = json.loads(pathlib.Path("crates/avash-ui/tauri.conf.json").read_text(encoding="utf-8"))["bundle"]["externalBin"]
windows = json.loads(pathlib.Path("crates/avash-ui/tauri.windows.conf.json").read_text(encoding="utf-8"))["bundle"]["externalBin"]
if SHELL in commune:
    echecs.append("tauri.conf.json livre le shell sur toutes les plateformes")
if windows != [*commune, SHELL]:
    echecs.append(f"tauri.windows.conf.json : externalBin vaut {windows}, attendu {[*commune, SHELL]} "
                  "(la liste Windows remplace la liste commune)")
for autre in ("tauri.linux.conf.json", "tauri.macos.conf.json"):
    if pathlib.Path("crates/avash-ui", autre).exists():
        echecs.append(f"{autre} existe : ce contrôle ne sait pas ce qu'il livre")

# 2 et 3. Les workflows, lus comme du texte : chaque ligne attendue une fois au moins.
def exige(fichier, lignes):
    texte = pathlib.Path(fichier).read_text(encoding="utf-8")
    for quoi, ligne in lignes:
        if ligne not in texte:
            echecs.append(f"{fichier} : {quoi} (ligne attendue : « {ligne} »)")

exige(".github/workflows/release.yml", [
    ("le shell n'est pas déposé sous le nom que Tauri attend",
     "crates/avash-ui/binaries/avash-shell-${{ matrix.triple }}.exe"),
    ("le durcissement du shell n'est pas contrôlé",
     "format('crates/avash-ui/binaries/avash-shell-{0}.exe', matrix.triple)"),
    ("les imports du shell ne sont pas contrôlés",
     "crates/avash-ui/binaries/avash-rdp-${{ matrix.triple }}.exe crates/avash-ui/binaries/avash-shell-${{ matrix.triple }}.exe"),
    ("la version portable n'a pas le shell", '"$dossier/avash-shell.exe"'),
])
publication = pathlib.Path(".github/workflows/release.yml").read_text(encoding="utf-8")
if "working-directory: shell\n        run: cargo build --locked --release" not in publication:
    echecs.append(".github/workflows/release.yml : le shell n'est pas construit en --locked --release")
exige(".github/workflows/essai-windows.yml", [
    ("l'essai à blanc ne dépose pas le shell",
     "crates/avash-ui/binaries/avash-shell-x86_64-pc-windows-msvc.exe"),
])
exige(".github/workflows/ci.yml", [
    ("la suite Linux ne pose pas le shell à côté de l'application",
     "cp shell/target/release/avash-shell target/release/avash-shell"),
    ("la suite Linux ne vérifie pas que le shell est là", "test -x target/release/avash-shell"),
    ("la suite Windows ne dépose pas le shell",
     "crates/avash-ui/binaries/avash-shell-x86_64-pc-windows-msvc.exe"),
    ("la suite Windows ne vérifie pas que le shell est à côté de l'application",
     "Test-Path target/release/avash-shell.exe"),
    ("le cœur Windows ne dépose pas le shell",
     "New-Item -ItemType File -Force -Path crates/avash-ui/binaries/avash-shell-x86_64-pc-windows-msvc.exe"),
])
exige("scripts/banc.mjs", [
    ("le banc ne dépose pas le shell sous Windows",
     'if (WINDOWS) writeFileSync(join(arbre, "crates/avash-ui/binaries", `avash-shell-${tripletHote()}.exe`), "");'),
])
exige("scripts/verifier-paquets.py", [
    ("le shell n'est pas cherché dans une image disque de macOS",
     'sorted(INTERFACE | BUREAU_DISTANT | SHELL)'),
])

# 4. verifier-paquets.py, sur de faux paquets faits d'un binaire du système.
# Le fichier lui-même : `sh` est souvent un lien, qu'une archive tar garderait tel quel.
temoin = str(pathlib.Path(shutil.which("sh")).resolve())
with tempfile.TemporaryDirectory() as bac:
    bac = pathlib.Path(bac)

    def verdict(paquet):
        p = subprocess.run(
            [sys.executable, "scripts/verifier-paquets.py", "--json", str(bac / "r.json"), str(paquet)],
            capture_output=True, text=True,
        )
        return p.stdout + p.stderr

    def archive_zip(nom, fichiers):
        chemin = bac / nom
        with zipfile.ZipFile(chemin, "w") as z:
            for f in fichiers:
                z.write(temoin, f"avash/{f}")
        return chemin

    def archive_tar(nom, fichiers):
        chemin = bac / nom
        with tarfile.open(chemin, "w:gz") as t:
            for f in fichiers:
                t.add(temoin, f"avash/{f}")
        return chemin

    manque = "binaire introuvable dans le paquet (shell)"
    de_trop = "binaire inattendu dans le paquet (shell)"
    complet = verdict(archive_zip("complet.zip", ["avash.exe", "avash-rdp.exe", "avash-shell.exe"]))
    if manque in complet or de_trop in complet:
        echecs.append("verifier-paquets.py se plaint du shell dans un paquet Windows complet")
    if manque not in verdict(archive_zip("sans-shell.zip", ["avash.exe", "avash-rdp.exe"])):
        echecs.append("verifier-paquets.py accepte un paquet Windows sans le shell")
    if de_trop not in verdict(archive_tar("avec-shell.tar.gz", ["avash-ui", "avash-rdp", "avash-shell"])):
        echecs.append("verifier-paquets.py accepte le shell dans un paquet qui ne doit pas le livrer")
    if manque in verdict(archive_tar("ordinaire.tar.gz", ["avash-ui", "avash-rdp"])):
        echecs.append("verifier-paquets.py exige le shell hors de Windows")

for e in echecs:
    print(f"  ✗ {e}", file=sys.stderr)
if echecs:
    sys.exit(1)
print("  ✓ shell incorporé : livré dans les paquets Windows seuls, construit, contrôlé et essayé de bout en bout")
PY
