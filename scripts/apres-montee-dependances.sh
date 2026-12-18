#!/usr/bin/env bash
# Après une montée de dépendances : régénère ce qu'elle périme.
#
# Une version montée dans un manifeste ou un verrou (à la main, ou reprise
# d'une PR Dependabot, qui ne régénère rien) laisse en retard trois produits
# dérivés. La CI exige les deux premiers à jour, la publication le troisième :
#   1. THIRD_PARTY_LICENSES (scripts/avis-licences.py) : le script lit les
#      textes de licence hors ligne, dans le cache de cargo et dans
#      web/node_modules ; `cargo fetch` et `npm ci` passent donc d'abord ;
#   2. les verrous de fuzz/ et fuzz/rdp/, hors espace de travail
#      (scripts/tests/verrous-fuzz-a-jour.sh) : resynchronisés au plus juste,
#      sans monter ce que les manifestes ne demandent pas ;
#   3. les sources hors ligne du manifeste Flathub (scripts/flathub-sources.sh),
#      qui demandent Python 3 avec aiohttp et tomlkit. Leur garde ne fait
#      échouer la porte sur une source périmée qu'à la demande (STRICT=1).
#
# Usage : scripts/apres-montee-dependances.sh [--sans-flathub]
#   --sans-flathub  ne régénère pas les sources Flathub (à faire alors avant la
#                   prochaine version, comme le demande RELEASE.md).
#
# Ne commite rien : relire `git diff`, puis lancer ./check.sh.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

flathub=1
case "${1:-}" in
  "") ;;
  --sans-flathub) flathub=0 ;;
  *) echo "usage : scripts/apres-montee-dependances.sh [--sans-flathub]" >&2; exit 2 ;;
esac

etape() { printf '\n\033[1;36m▸ %s\033[0m\n' "$1"; }

# Avant tout, ce qui arrêterait la régénération en route : mieux vaut le dire
# ici qu'après avoir réécrit la moitié des fichiers.
if [ "$flathub" = 1 ] && ! python3 -c 'import aiohttp, tomlkit' 2>/dev/null; then
  echo "✗ aiohttp et tomlkit manquent à python3 : les installer (paquets de la" >&2
  echo "  distribution, ou un environnement virtuel placé en tête du PATH), ou" >&2
  echo "  relancer avec --sans-flathub." >&2
  exit 1
fi

etape "Cache de cargo (les trois cibles publiées)"
# --locked : un manifeste monté sans son verrou s'arrête ici, avec le message
# de cargo, plutôt que de voir le verrou réécrit en silence.
cargo fetch --locked
cargo fetch --locked --manifest-path rdp-sidecar/Cargo.toml

etape "Dépendances du front (web/node_modules au verrou)"
# L'avis de licences prend le numéro de version dans web/package-lock.json
# mais le texte dans web/node_modules : un dossier resté à l'ancienne version
# écrirait l'ancien texte sous le nouveau numéro, et le contrôle plus bas,
# qui relit le même dossier, ne le verrait pas. Sans scripts d'installation,
# comme partout dans la CI : seuls les fichiers des paquets servent ici.
(cd web && npm ci --ignore-scripts --no-audit --no-fund)

etape "Avis de licence des dépendances"
python3 scripts/avis-licences.py

etape "Verrous des cibles de fuzzing"
for manifeste in fuzz/Cargo.toml fuzz/rdp/Cargo.toml; do
  # Sans --locked, cargo ramène le verrou à ce que les manifestes demandent,
  # sans toucher aux paquets qui les satisfont déjà.
  cargo metadata --format-version 1 --manifest-path "$manifeste" >/dev/null
  echo "  ${manifeste%Cargo.toml}Cargo.lock"
done

if [ "$flathub" = 1 ]; then
  etape "Sources hors ligne du manifeste Flathub"
  scripts/flathub-sources.sh
fi

etape "Contrôles"
scripts/tests/avis-licences-a-jour.sh
scripts/tests/verrous-fuzz-a-jour.sh
if [ "$flathub" = 1 ]; then
  # STRICT=1 : une source en retard sur un verrou est ici une erreur, comme à
  # la publication.
  STRICT=1 scripts/tests/flathub-sources-coherentes-avec-les-verrous.sh
fi

etape "Fichiers régénérés"
git status --short -- THIRD_PARTY_LICENSES fuzz/Cargo.lock fuzz/rdp/Cargo.lock packaging/flathub || true
echo
echo "Relire le diff, puis ./check.sh : la porte recompile tout après une montée."
