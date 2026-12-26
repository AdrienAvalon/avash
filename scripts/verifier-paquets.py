#!/usr/bin/env python3
"""Vérifie les binaires d'Avash DANS les paquets qui seront publiés.

    scripts/verifier-paquets.py --json sortie.json <paquet>...

Les contrôles du job `build` regardent l'arbre de construction. Celui-ci
ouvre chaque paquet tel qu'il sera téléchargé (.deb, .rpm, .AppImage,
installateur et archive Windows, .dmg et archive macOS), en sort les binaires
d'Avash et leur applique :

- scripts/durcissement.py : protections exigées et relevées ;
- scripts/verifier-glibc.sh : glibc maximale exigée (binaires Linux) ;
- scripts/verifier-sans-webdriver.sh : aucun serveur WebDriver (interface).

Un paquet dont on ne sort pas l'interface ET le processus de bureau distant
est une erreur : le contrôle ne doit pas réussir sur un paquet vide ou sur un
format que l'outil d'extraction ne sait plus lire.

Outils d'extraction : dpkg-deb ou bsdtar (.deb), bsdtar (.rpm), unsquashfs ou
7z (.AppImage), 7z (.exe, .dmg) ; .zip et .tar.gz par la bibliothèque
standard.
"""

import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile

ICI = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, ICI)
import durcissement  # noqa: E402

# Les binaires d'Avash, sous les noms qu'ils portent dans les paquets.
INTERFACE = {"avash-ui", "avash-ui.exe", "avash.exe"}
BUREAU_DISTANT = {"avash-rdp", "avash-rdp.exe"}
SHELL = {"avash-shell", "avash-shell.exe"}
# Les paquets qui livrent le shell incorporé : ceux de Windows (installeur et
# version portable). Ailleurs, sa présence est une erreur d'empaquetage.
AVEC_SHELL = (".exe", ".zip")


def lancer(*commande, **kw):
    subprocess.run(commande, check=True, stdout=subprocess.DEVNULL, **kw)


def sept_zip():
    # Le paquet 7zip installe `7z` ou `7zz` selon la distribution.
    return shutil.which("7z") or shutil.which("7zz") or "7z"


def extraire(paquet, dossier):
    nom = paquet.lower()
    if nom.endswith(".deb"):
        if shutil.which("dpkg-deb"):
            lancer("dpkg-deb", "-x", paquet, dossier)
        else:
            lancer("bsdtar", "-xf", paquet, "-C", dossier)
            for f in os.listdir(dossier):
                if f.startswith("data.tar"):
                    lancer("bsdtar", "-xf", os.path.join(dossier, f), "-C", dossier)
    elif nom.endswith(".rpm"):
        lancer("bsdtar", "-xf", paquet, "-C", dossier)
    elif nom.endswith(".appimage"):
        if shutil.which("unsquashfs"):
            # L'image SquashFS suit l'exécutable ELF de lancement : elle
            # commence à la fin de sa table des sections.
            with open(paquet, "rb") as f:
                e = f.read(64)
            e_shoff, = struct.unpack_from("<Q", e, 40)
            e_shentsize, e_shnum = struct.unpack_from("<HH", e, 58)
            lancer(
                "unsquashfs", "-q", "-n", "-o", str(e_shoff + e_shentsize * e_shnum),
                "-d", os.path.join(dossier, "racine"), paquet, "usr/bin",
            )
        else:
            lancer(sept_zip(), "x", "-y", "-tSquashFS", f"-o{dossier}", paquet, "usr/bin")
    elif nom.endswith(".exe"):
        lancer(sept_zip(), "x", "-y", f"-o{dossier}", paquet)
    elif nom.endswith(".dmg"):
        # Les binaires seuls : l'image porte un lien vers /Applications, que
        # 7z refuse d'extraire en sortant en erreur. Le shell est du nombre :
        # s'il s'y trouvait, il faut le voir pour le refuser.
        lancer(sept_zip(), "x", "-y", f"-o{dossier}", paquet, *(f"-ir!{b}" for b in sorted(INTERFACE | BUREAU_DISTANT | SHELL)))
    elif nom.endswith(".zip"):
        with zipfile.ZipFile(paquet) as z:
            z.extractall(dossier)
    elif nom.endswith(".tar.gz"):
        with tarfile.open(paquet) as t:
            t.extractall(dossier, filter="data")
    else:
        raise ValueError("format de paquet inconnu")


def sha256(chemin):
    h = hashlib.sha256()
    with open(chemin, "rb") as f:
        for bloc in iter(lambda: f.read(1 << 20), b""):
            h.update(bloc)
    return h.hexdigest()


def verifier_binaire(chemin):
    """Renvoie (résultat, liste des défauts)."""
    r = durcissement.analyser(chemin)
    defauts = [f"protection exigée absente : {k}" for k, v in r["exige"].items() if not v]
    nom = os.path.basename(chemin)
    r = {"fichier": nom, "sha256": sha256(chemin), **r}
    if r["format"] == "ELF":
        p = subprocess.run(
            ["bash", os.path.join(ICI, "verifier-glibc.sh"), chemin],
            capture_output=True, text=True,
        )
        m = re.search(r"GLIBC_([0-9.]+)", p.stdout)
        r["glibc_maximale"] = m.group(1) if m else None
        if p.returncode != 0:
            defauts.append(f"glibc au-delà du plafond ({r['glibc_maximale']})")
    if nom in INTERFACE:
        p = subprocess.run(
            ["bash", os.path.join(ICI, "verifier-sans-webdriver.sh"), chemin],
            capture_output=True, text=True,
        )
        r["sans_webdriver"] = p.returncode == 0
        if p.returncode != 0:
            defauts.append("serveur WebDriver embarqué")
    return r, defauts


def main(argv):
    if len(argv) < 3 or argv[0] != "--json":
        print(f"usage : {sys.argv[0]} --json sortie.json <paquet>...", file=sys.stderr)
        return 2
    sortie, paquets = argv[1], argv[2:]
    echec = False
    rapport = []
    for paquet in sorted(paquets, key=os.path.basename):
        nom = os.path.basename(paquet)
        print(f"▸ {nom}")
        binaires = []
        with tempfile.TemporaryDirectory() as dossier:
            try:
                extraire(paquet, dossier)
            except (subprocess.CalledProcessError, OSError, ValueError, tarfile.TarError, zipfile.BadZipFile) as e:
                print(f"::error::{nom} : extraction impossible ({e})")
                echec = True
                continue
            trouves = set()
            for racine, _, fichiers in os.walk(dossier):
                for f in sorted(fichiers):
                    if f not in INTERFACE | BUREAU_DISTANT | SHELL:
                        continue
                    chemin = os.path.join(racine, f)
                    if os.path.islink(chemin):
                        continue
                    try:
                        r, defauts = verifier_binaire(chemin)
                    except (ValueError, struct.error, IndexError) as e:
                        print(f"::error::{nom} : {f} illisible ({e})")
                        echec = True
                        continue
                    trouves.add("interface" if f in INTERFACE else "bureau distant" if f in BUREAU_DISTANT else "shell")
                    binaires.append(r)
                    print(f"  {f} ({r['format']}) : " + ("conforme" if not defauts else " ; ".join(defauts)))
                    for d in defauts:
                        print(f"::error::{nom} : {f} : {d}")
                        echec = True
            attendus = ["interface", "bureau distant"]
            if nom.lower().endswith(AVEC_SHELL):
                attendus.append("shell")
            for attendu in attendus:
                if attendu not in trouves:
                    print(f"::error::{nom} : binaire introuvable dans le paquet ({attendu})")
                    echec = True
            for inattendu in sorted(trouves - set(attendus)):
                print(f"::error::{nom} : binaire inattendu dans le paquet ({inattendu})")
                echec = True
        rapport.append({"fichier": nom, "sha256": sha256(paquet), "binaires": binaires})
    with open(sortie, "w", encoding="utf-8") as f:
        json.dump(rapport, f, ensure_ascii=False, indent=2)
        f.write("\n")
    return 1 if echec else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
