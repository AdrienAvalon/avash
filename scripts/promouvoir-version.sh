#!/usr/bin/env bash
# Rend publique une version essayée : la préversion que release.yml a publiée
# devient la dernière version (« latest »), celle que lisent la mise à jour
# intégrée et le site. Rien n'est reconstruit : ce sont les fichiers essayés.
#
#   scripts/promouvoir-version.sh vX.Y.Z
#
# Refuse : une étiquette qui n'est pas une version finale ; un brouillon, une
# version déjà publique ; moins de JOURS_ESSAI jours d'essai, sauf URGENCE=true
# (correctif de sécurité) ; une version remplacée par une suivante de la même
# série ; un fichier inconnu, ou dont l'empreinte ou la provenance ne tient
# plus ; un latest.json qui annonce autre chose que cette version.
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

# Une 1.2.3 abandonnée pour la 1.2.4 ne se promeut plus. La 1.3.0 à l'essai, elle,
# n'arrête pas un correctif de la 1.2.
serie="${version%.*}."
while IFS= read -r autre; do
  autre="${autre#v}"
  [[ "$autre" == "$serie"* && "$autre" != "$version" ]] || continue
  [ "$(printf '%s\n' "$autre" "$version" | sort -V | tail -n 1)" = "$version" ] \
    || arreter "$tag est remplacée par v$autre : c'est elle qu'il faut promouvoir."
done <<< "$(gh api --paginate "repos/$depot/releases" --jq '.[] | select(.draft | not) | .tag_name')"

# Les fichiers d'une release se remplacent après coup : ils se revérifient tous.
# Ceux que SHA256SUMS nomme, par leur empreinte, et SHA256SUMS par sa provenance ;
# les autres sont en liste fermée, et chaque signature se compare à latest.json.
provenance() {
  gh attestation verify "$1" --repo "$depot" \
    --signer-workflow "$depot/.github/workflows/release.yml" \
    --source-ref "refs/tags/$tag" --deny-self-hosted-runners > /dev/null \
    || arreter "provenance refusée : ${1##*/}"
}
dossier="$(mktemp -d)"
trap 'rm -rf "$dossier"' EXIT
gh release download "$tag" --repo "$depot" --dir "$dossier"
provenance "$dossier/SHA256SUMS"
(cd "$dossier" && sha256sum --strict -c SHA256SUMS) || arreter "un fichier de $tag ne correspond plus à SHA256SUMS."
paquets=0
while IFS= read -r -d '' f; do
  nom="${f##*/}"
  case "$nom" in
    SHA256SUMS | latest.json | "avash-$tag.intoto.jsonl" | *.AppImage.sig | *-setup.exe.sig | *.app.tar.gz.sig) continue ;;
  esac
  cut -c67- "$dossier/SHA256SUMS" | grep -qxF -- "$nom" || arreter "fichier étranger à la version : $nom"
  case "$nom" in
    *.AppImage | *.deb | *.rpm | *.exe | *.zip | *.dmg | *.app.tar.gz)
      provenance "$f"
      paquets=$((paquets + 1))
      ;;
  esac
done < <(find "$dossier" -type f -print0)
[ "$paquets" -eq 7 ] || arreter "$paquets paquet(s) dans $tag, 7 attendus."

python3 - "$dossier" "$version" "https://github.com/$depot/releases/download/$tag/" <<'PY'
import json, os, sys
dossier, version, base = sys.argv[1:]
manifeste = json.load(open(os.path.join(dossier, "latest.json"), encoding="utf-8"))
if manifeste["version"] != version:
    sys.exit(f"::error::latest.json annonce {manifeste['version']}, pas {version}")
attendues = {"linux-x86_64": ".AppImage", "windows-x86_64": "-setup.exe", "darwin-aarch64": ".app.tar.gz"}
if set(manifeste["platforms"]) != set(attendues):
    sys.exit(f"::error::latest.json sert {sorted(manifeste['platforms'])}")
for nom, p in manifeste["platforms"].items():
    fichier = p["url"].removeprefix(base)
    if not p["url"].startswith(base) or not fichier.endswith(attendues[nom]) or not os.path.isfile(os.path.join(dossier, fichier)):
        sys.exit(f"::error::{nom} : {p['url']} n'est pas un fichier de cette version")
    if open(os.path.join(dossier, fichier + ".sig"), encoding="utf-8").read().strip() != p["signature"].strip():
        sys.exit(f"::error::{nom} : la signature de latest.json n'est pas celle du fichier")
if {f for f in os.listdir(dossier) if f.endswith(".sig")} != {p["url"].removeprefix(base) + ".sig" for p in manifeste["platforms"].values()}:
    sys.exit("::error::une signature n'est celle d'aucun fichier servi")
PY

# Un correctif d'une version ancienne ne passe pas devant la dernière. Une
# lecture en échec arrête tout plutôt que de deviner.
derniere="$(gh api "repos/$depot/releases/latest" --jq .tag_name)"
latest=true
[ "$(printf '%s\n' "${derniere#v}" "$version" | sort -V | tail -n 1)" = "$version" ] || latest=false
gh release edit "$tag" --repo "$depot" --prerelease=false --latest="$latest"
echo "✓ $tag est publique (dernière version : $latest), $paquets paquets revérifiés, $jours jour(s) d'essai."
