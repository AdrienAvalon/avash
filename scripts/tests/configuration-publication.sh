#!/usr/bin/env bash
# Contrôle reproductible : la configuration qui décide de ce qui est publié et
# de ce que les installations acceptent, que les gardes des workflows ne
# lisent pas.
#
#   1. mise à jour intégrée : la clé publique de tauri.conf.json est celle que
#      RELEASE.md publie, et la seule adresse interrogée est le latest.json en
#      https des releases du dépôt (`repository` de Cargo.toml). Une clé ou une
#      adresse remplacée ferait accepter des mises à jour signées ou servies
#      par quelqu'un d'autre ;
#   2. profils de compilation livrés (espace de travail et processus RDP) :
#      `strip = true` et aucune information de mise au point en release ;
#   3. politique de cargo-deny (deux arbres) : sources inconnues refusées,
#      aucun dépôt git admis, jokers refusés, licences admises égales à la
#      liste ci-dessous (en ajouter une se décide ici, à la relecture) ;
#   4. emballage : le métainfo AppStream a l'entrée de la version du
#      workspace ; le PKGBUILD et son .SRCINFO disent la même version, que le
#      cask Homebrew dit aussi (les trois se posent ensemble à la publication),
#      et aucun ne dépasse la version de l'espace de travail.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import json
import re
import sys
import tomllib

LICENCES = {
    "AGPL-3.0-or-later", "MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause",
    "BSD-3-Clause", "ISC", "Unicode-3.0", "Zlib", "MPL-2.0", "CC0-1.0", "Unlicense", "BSL-1.0",
    "CDLA-Permissive-2.0",
}
echecs = []
racine = tomllib.load(open("Cargo.toml", "rb"))
version = racine["workspace"]["package"]["version"]
depot = racine["workspace"]["package"]["repository"].rstrip("/")

# 1. Mise à jour intégrée.
conf = json.load(open("crates/avash-ui/tauri.conf.json", encoding="utf-8"))
maj = conf.get("plugins", {}).get("updater", {})
release_md = open("RELEASE.md", encoding="utf-8").read()
m = re.search(r"Publique \(dans la config\) : `([A-Za-z0-9+/=]+)`", release_md)
if not m:
    echecs.append("RELEASE.md ne cite plus la clé publique de la mise à jour")
elif maj.get("pubkey") != m.group(1):
    echecs.append("tauri.conf.json : la clé publique de la mise à jour n'est pas celle que RELEASE.md publie")
attendue = f"{depot}/releases/latest/download/latest.json"
if maj.get("endpoints") != [attendue]:
    echecs.append(f"tauri.conf.json : adresses de mise à jour {maj.get('endpoints')}, attendue [{attendue}]")

# 2. Profils livrés.
for chemin in ("Cargo.toml", "rdp-sidecar/Cargo.toml", "shell/Cargo.toml"):
    profil = tomllib.load(open(chemin, "rb")).get("profile", {}).get("release", {})
    if profil.get("strip") is not True:
        echecs.append(f"{chemin} : [profile.release] sans `strip = true` (symboles livrés)")
    if profil.get("debug") not in (None, False, 0, "none"):
        echecs.append(f"{chemin} : [profile.release] porte `debug = {profil.get('debug')}`")

# 3. cargo-deny.
for chemin in ("deny.toml", "rdp-sidecar/deny.toml"):
    d = tomllib.load(open(chemin, "rb"))
    s = d.get("sources", {})
    if s.get("unknown-registry") != "deny" or s.get("unknown-git") != "deny" or s.get("allow-git", []) != []:
        echecs.append(f"{chemin} : [sources] admet un registre ou un dépôt git inconnu")
    if d.get("bans", {}).get("wildcards") != "deny":
        echecs.append(f"{chemin} : [bans] admet les dépendances en joker")
    admises = set(d.get("licenses", {}).get("allow", []))
    if admises != LICENCES:
        echecs.append(f"{chemin} : licences admises changées (en plus : {sorted(admises - LICENCES)}, en moins : {sorted(LICENCES - admises)})")

# 4. Emballage.
metainfo = open("packaging/dev.avash.app.metainfo.xml", encoding="utf-8").read()
if f'<release version="{version}"' not in metainfo:
    echecs.append(f"métainfo : aucune entrée <release version=\"{version}\">")
pkgbuild = open("packaging/aur/avash/PKGBUILD", encoding="utf-8").read()
srcinfo = open("packaging/aur/avash/.SRCINFO", encoding="utf-8").read()
cask = open("packaging/homebrew/avash.rb", encoding="utf-8").read()
v_pkg = re.search(r"^pkgver=(\S+)", pkgbuild, re.M)
v_src = re.search(r"^\s*pkgver = (\S+)", srcinfo, re.M)
v_cask = re.search(r'^\s*version "([^"]+)"', cask, re.M)
if not (v_pkg and v_src and v_cask):
    echecs.append("emballage : version illisible dans le PKGBUILD, le .SRCINFO ou le cask")
else:
    if v_pkg.group(1) != v_src.group(1):
        echecs.append(f"AUR : PKGBUILD en {v_pkg.group(1)}, .SRCINFO en {v_src.group(1)}")
    if v_cask.group(1) != v_pkg.group(1):
        echecs.append(f"cask Homebrew en {v_cask.group(1)}, PKGBUILD en {v_pkg.group(1)}")
    def cle(v):
        return tuple(int(x) for x in v.split("."))
    for nom, v in (("PKGBUILD", v_pkg.group(1)), ("cask", v_cask.group(1))):
        if cle(v) > cle(version):
            echecs.append(f"{nom} en {v}, au-delà de la version de l'espace de travail ({version})")

if echecs:
    for e in echecs:
        print(f"  ✗ {e}", file=sys.stderr)
    sys.exit(1)
print(f"  ✓ clé et adresse de mise à jour, profils livrés, politique cargo-deny et canaux d'emballage ({version}) concordent")
PY
