#!/usr/bin/env bash
# Developer Certificate of Origin : chaque commit d'une pull request porte
# « Signed-off-by: » au nom et à l'adresse de son auteur (CONTRIBUTING.md,
# « Format des commits »). Les commits des robots (Dependabot) en sont exemptés.
# Usage : scripts/verifier-dco.sh <base> <tête>
set -euo pipefail
base="${1:?usage : scripts/verifier-dco.sh <base> <tête>}"
tete="${2:?usage : scripts/verifier-dco.sh <base> <tête>}"

echecs=0
while read -r sha; do
  [ -n "$sha" ] || continue
  auteur="$(git log -1 --format='%an <%ae>' "$sha")"
  case "$auteur" in *'[bot]@users.noreply.github.com>') continue ;; esac
  if ! git log -1 --format='%(trailers:key=Signed-off-by,valueonly)' "$sha" \
      | grep -qxF "$auteur"; then
    echo "  ✗ $(git log -1 --format='%h %s' "$sha") : pas de « Signed-off-by: $auteur »" >&2
    echecs=1
  fi
done < <(git rev-list --no-merges "$base..$tete")

if [ "$echecs" -ne 0 ]; then
  echo "  signer chaque commit : git commit -s, puis git rebase --signoff pour les précédents" >&2
  exit 1
fi
echo "  ✓ DCO : chaque commit porte la signature de son auteur"
