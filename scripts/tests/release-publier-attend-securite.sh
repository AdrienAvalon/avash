#!/usr/bin/env bash
# Contrôle reproductible : dans .github/workflows/release.yml, le job `publier`
# doit attendre un job `securite` qui rejoue gitleaks et la campagne de fuzz.
# Le tag déclenche Release indépendamment du workflow Sécurité (qui suit la
# poussée sur main) : sans cette dépendance, une version pourrait être publiée
# pendant que le fuzzing ou gitleaks rougissent sur le même commit.
#
# La garde du job `publier` teste aussi l'événement, pas seulement la
# référence : le workflow accepte `workflow_dispatch`, et « Run workflow »
# laisse choisir un TAG comme référence ; un essai manuel sur un tag existant
# ne doit pas republier (artefacts, latest.json signé).
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

wf=".github/workflows/release.yml"
echecs=0

# Le job securite existe.
if ! grep -qE '^  securite:$' "$wf"; then
  echo "  ✗ $wf : job « securite » introuvable" >&2; echecs=1
fi

# Le bloc du job securite (jusqu'au prochain job de premier niveau) contient
# gitleaks et fuzz.sh.
bloc="$(awk '/^  securite:$/{f=1; next} f && /^  [a-z_-]+:$/{exit} f{print}' "$wf")"
if ! grep -q 'gitleaks/gitleaks-action@' <<<"$bloc"; then
  echo "  ✗ $wf : le job securite ne joue pas gitleaks" >&2; echecs=1
fi
if ! grep -q 'fuzz/fuzz.sh' <<<"$bloc"; then
  echo "  ✗ $wf : le job securite ne joue pas fuzz/fuzz.sh" >&2; echecs=1
fi

# publier dépend de build ET de securite.
needs="$(awk '/^  publier:$/{f=1; next} f && /^    needs:/{print; exit}' "$wf")"
for job in build securite; do
  if ! grep -qE "\b$job\b" <<<"$needs"; then
    echo "  ✗ $wf : publier n'attend pas « $job » (needs : ${needs:-absent})" >&2; echecs=1
  fi
done

# publier ne s'exécute que sur une VRAIE poussée de tag, jamais sur un
# déclenchement manuel, même lancé sur un tag.
garde="$(awk '/^  publier:$/{f=1; next} f && /^    if:/{print; exit}' "$wf")"
if ! grep -q "startsWith(github.ref, 'refs/tags/v')" <<<"$garde"; then
  echo "  ✗ $wf : publier ne vérifie plus que la référence est un tag (if : ${garde:-absent})" >&2; echecs=1
fi
if ! grep -qE "github\.event_name *== *'push'" <<<"$garde"; then
  echo "  ✗ $wf : publier ne vérifie pas l'événement ; un workflow_dispatch lancé sur un tag publierait pour de bon (if : ${garde:-absent})" >&2; echecs=1
fi

if [ "$echecs" -ne 0 ]; then
  echo "✗ release-publier-attend-securite : la publication n'attend pas la sécurité." >&2
  exit 1
fi
echo "✓ release-publier-attend-securite : publier attend build et securite (gitleaks + fuzz), et ne part que sur une poussée de tag"
