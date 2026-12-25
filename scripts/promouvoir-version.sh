#!/usr/bin/env bash
# Rend publique une version essayée : la préversion que release.yml a publiée
# devient la dernière version (« latest »), celle que lisent la mise à jour
# intégrée et le site. Rien n'est reconstruit : ce sont les fichiers essayés.
#
#   scripts/promouvoir-version.sh vX.Y.Z
#
# Refuse : une étiquette qui n'est pas une version finale ; un brouillon, une
# version déjà publique ; moins de JOURS_ESSAI jours d'essai, sauf URGENCE=true
# (correctif de sécurité) ; un fichier dont l'empreinte ou la provenance ne
# tient plus ; un latest.json qui annonce autre chose que cette version.
#
# Joué par .github/workflows/promouvoir.yml ; garde :
# scripts/tests/promotion-apres-essai.sh.
set -euo pipefail

JOURS_ESSAI=5
tag="${1:?usage : scripts/promouvoir-version.sh vX.Y.Z}"
depot="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY attendu (propriétaire/dépôt)}"
arreter() { echo "::error::$*" >&2; exit 1; }

[[ "$tag" =~ ^v([0-9]+\.[0-9]+\.[0-9]+)$ ]] || arreter "« $tag » n'est pas une étiquette de version finale (vX.Y.Z)."
version="${BASH_REMATCH[1]}"

etat="$(gh api "repos/$depot/releases/tags/$tag" --jq '[.draft, .prerelease, .published_at] | @tsv')"
IFS=$'\t' read -r brouillon preversion publiee <<< "$etat"
[ "$brouillon" = false ] || arreter "$tag est un brouillon."
[ "$preversion" = true ] || arreter "$tag est déjà publique."

debut="$(date -u -d "$publiee" +%s)"
jours=$(( ($(date -u +%s) - debut) / 86400 ))
if [ "$jours" -lt "$JOURS_ESSAI" ]; then
  [ "${URGENCE:-false}" = true ] || arreter "$tag n'est à l'essai que depuis $jours jour(s), $JOURS_ESSAI attendus. Une urgence de sécurité se dit au lancement."
  echo "::warning::$tag promue après $jours jour(s) d'essai, en urgence."
fi

# Les fichiers d'une release se remplacent après coup : ils se revérifient tous.
dossier="$(mktemp -d)"
trap 'rm -rf "$dossier"' EXIT
gh release download "$tag" --repo "$depot" --dir "$dossier"
(cd "$dossier" && sha256sum --strict -c SHA256SUMS) || arreter "un fichier de $tag ne correspond plus à SHA256SUMS."
paquets=0
while IFS= read -r -d '' f; do
  gh attestation verify "$f" --repo "$depot" \
    --signer-workflow "$depot/.github/workflows/release.yml" \
    --source-ref "refs/tags/$tag" --deny-self-hosted-runners > /dev/null \
    || arreter "provenance refusée : ${f##*/}"
  paquets=$((paquets + 1))
done < <(find "$dossier" -type f \( -name '*.AppImage' -o -name '*.deb' -o -name '*.rpm' -o -name '*.exe' -o -name '*.zip' -o -name '*.dmg' -o -name '*.app.tar.gz' \) -print0)
[ "$paquets" -ge 7 ] || arreter "$paquets paquet(s) dans $tag, 7 attendus."

python3 - "$dossier" "$version" "https://github.com/$depot/releases/download/$tag/" <<'PY'
import json, os, sys
dossier, version, base = sys.argv[1:]
manifeste = json.load(open(os.path.join(dossier, "latest.json"), encoding="utf-8"))
if manifeste["version"] != version:
    sys.exit(f"::error::latest.json annonce {manifeste['version']}, pas {version}")
attendues = {"linux-x86_64", "windows-x86_64", "darwin-aarch64"}
if set(manifeste["platforms"]) != attendues:
    sys.exit(f"::error::latest.json sert {sorted(manifeste['platforms'])}")
for nom, p in manifeste["platforms"].items():
    fichier = p["url"].removeprefix(base)
    if not p["url"].startswith(base) or not os.path.isfile(os.path.join(dossier, fichier)):
        sys.exit(f"::error::{nom} : {p['url']} n'est pas un fichier de cette version")
    if open(os.path.join(dossier, fichier + ".sig"), encoding="utf-8").read().strip() != p["signature"].strip():
        sys.exit(f"::error::{nom} : la signature de latest.json n'est pas celle du fichier")
PY

# Un correctif d'une version ancienne ne passe pas devant la dernière. Une
# lecture en échec arrête tout plutôt que de deviner.
derniere="$(gh api "repos/$depot/releases/latest" --jq .tag_name)"
latest=true
[ "$(printf '%s\n' "${derniere#v}" "$version" | sort -V | tail -n 1)" = "$version" ] || latest=false
gh release edit "$tag" --repo "$depot" --prerelease=false --latest="$latest"
echo "✓ $tag est publique (dernière version : $latest), $paquets paquets revérifiés, $jours jour(s) d'essai."
