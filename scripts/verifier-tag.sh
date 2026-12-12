#!/usr/bin/env bash
# Vérifie qu'un tag de publication s'accorde avec le dépôt qu'il désigne :
#
#   scripts/verifier-tag.sh vX.Y.Z [<branche>]
#
#   1. le tag a la forme d'une version finale (vX.Y.Z) ;
#   2. les emplacements de version du dépôt (espace de travail, processus RDP,
#      tauri.conf.json, web/package.json) disent tous X.Y.Z : sinon les
#      paquets porteraient une autre version que celle que latest.json
#      annonce, et chaque installation se verrait proposer une mise à jour
#      introuvable ;
#   3. le métainfo AppStream a son entrée `<release version="X.Y.Z">` ;
#   4. avec <branche> (`origin/main` dans le workflow Release), le commit
#      courant en fait partie : on ne publie pas un commit resté hors de la
#      branche protégée.
#
# Joué par le job `securite` de .github/workflows/release.yml, avant toute
# signature ; garde : scripts/tests/release-tag-accorde-aux-versions.sh.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

tag="${1:?usage : scripts/verifier-tag.sh vX.Y.Z [<branche>]}"
branche="${2:-}"
echecs=0
ko() { echo "::error::$*" >&2; echecs=1; }

if ! [[ "$tag" =~ ^v([0-9]+\.[0-9]+\.[0-9]+)$ ]]; then
  echo "::error::« $tag » n'est pas un tag de version finale (vX.Y.Z)." >&2
  exit 1
fi
version="${BASH_REMATCH[1]}"

if ! scripts/tests/version-heritee-et-coherente.sh; then
  ko "les emplacements de version du dépôt ne s'accordent pas entre eux"
fi

version_ws="$(awk '
  /^\[workspace\.package\]/ { dans = 1; next }
  /^\[/ { dans = 0 }
  dans && /^version[[:space:]]*=/ {
    gsub(/[" ]/, "", $0); split($0, a, "="); print a[2]; exit
  }' Cargo.toml)"
version_tauri="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["version"])' crates/avash-ui/tauri.conf.json)"
for couple in "Cargo.toml:$version_ws" "crates/avash-ui/tauri.conf.json:$version_tauri"; do
  if [ "${couple#*:}" != "$version" ]; then
    ko "${couple%%:*} annonce ${couple#*:}, le tag $tag annonce $version"
  fi
done

if ! grep -qF "<release version=\"$version\"" packaging/dev.avash.app.metainfo.xml; then
  ko "packaging/dev.avash.app.metainfo.xml n'a pas d'entrée <release version=\"$version\">"
fi

if [ -n "$branche" ]; then
  if ! git rev-parse --verify --quiet "$branche^{commit}" >/dev/null; then
    ko "branche « $branche » introuvable : impossible de vérifier que le commit du tag en fait partie"
  elif ! git merge-base --is-ancestor HEAD "$branche"; then
    ko "le commit du tag ($(git rev-parse --short HEAD)) ne fait pas partie de $branche"
  fi
fi

if [ "$echecs" -ne 0 ]; then
  exit 1
fi
echo "✓ $tag : versions du dépôt et métainfo accordés${branche:+, commit contenu dans $branche}"
