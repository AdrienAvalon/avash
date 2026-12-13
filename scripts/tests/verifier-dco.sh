#!/usr/bin/env bash
# Contrôle reproductible de scripts/verifier-dco.sh, sur un dépôt jetable :
# un commit signé par son auteur passe ; un commit sans signature, ou signé
# sous un autre nom, est refusé ; un commit de robot est exempté.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$PWD/scripts/verifier-dco.sh"
d="$(mktemp -d)"
trap 'rm -rf "$d"' EXIT
cd "$d"
git init -q
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git config user.name "Ada"
git config user.email "ada@example.invalid"
git commit -q --allow-empty -m base
base="$(git rev-parse HEAD)"

echecs=0
attendu() { # attendu <0|1> <libellé>
  if "$script" "$base" HEAD >/dev/null 2>&1; then r=0; else r=1; fi
  if [ "$r" != "$1" ]; then echo "  ✗ DCO : $2 (code $r, attendu $1)" >&2; echecs=1; fi
}

git commit -q --allow-empty -s -m "signé par son auteur"
attendu 0 "un commit signé par son auteur doit passer"

git commit -q --allow-empty -m "robot" --author "dependabot[bot] <49699333+dependabot[bot]@users.noreply.github.com>"
attendu 0 "un commit de robot doit être exempté"

git commit -q --allow-empty -m "signé par un autre" -m "Signed-off-by: Bob <bob@example.invalid>"
attendu 1 "un commit signé sous un autre nom doit être refusé"

git reset -q --hard HEAD~1
git commit -q --allow-empty -m "sans signature"
attendu 1 "un commit sans signature doit être refusé"

[ "$echecs" -eq 0 ] || exit 1
echo "  ✓ DCO : signature exigée, robots exemptés"
