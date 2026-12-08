#!/usr/bin/env bash
# Contrôle reproductible : le nombre de scénarios bout en bout annoncé dans
# CONTRIBUTING.md et dans e2e/README.md égale le décompte réel des `it(` de
# e2e/specs, et le nombre de fichiers annoncé égale le nombre de fichiers de
# specs : deux nombres différents pour un même compteur laisseraient le
# lecteur sans savoir lequel croire.
#
# Ne sont gardés ici que ces deux fichiers. Les autres compteurs (README, docs,
# site) ont leur propre contrôle.
#
# La source de vérité est le décompte des `it(` : au prochain scénario ajouté,
# ce contrôle rougit tant que les deux fichiers ne citent pas le nouveau total.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# Décompte réel : une déclaration `it(` par ligne, en tête de ligne.
reel_scenarios="$(grep -hcE '^\s*it\(' e2e/specs/*.spec.js | paste -sd+ - | { read -r somme; echo $((somme)); })"
reel_fichiers="$(ls e2e/specs/*.spec.js | wc -l | tr -d ' ')"

echecs=0

# CONTRIBUTING.md : « … le détail des NN scénarios. »
contrib="$(grep -oE 'détail des [0-9]+ scénarios' CONTRIBUTING.md | grep -oE '[0-9]+' || true)"
if [[ "$contrib" != "$reel_scenarios" ]]; then
  echo "  ✗ CONTRIBUTING.md annonce ${contrib:-?} scénarios, la suite en compte $reel_scenarios" >&2
  echecs=1
fi

# e2e/README.md : « ## Couverture (NN scénarios, MM fichiers) »
readme_sc="$(grep -oE 'Couverture \([0-9]+ scénarios' e2e/README.md | grep -oE '[0-9]+' || true)"
readme_fi="$(grep -oE '[0-9]+ fichiers\)' e2e/README.md | grep -oE '[0-9]+' || true)"
if [[ "$readme_sc" != "$reel_scenarios" ]]; then
  echo "  ✗ e2e/README.md annonce ${readme_sc:-?} scénarios, la suite en compte $reel_scenarios" >&2
  echecs=1
fi
if [[ "$readme_fi" != "$reel_fichiers" ]]; then
  echo "  ✗ e2e/README.md annonce ${readme_fi:-?} fichiers, e2e/specs en compte $reel_fichiers" >&2
  echecs=1
fi

if [[ "$echecs" -ne 0 ]]; then
  echo "  → mettre CONTRIBUTING.md et e2e/README.md à $reel_scenarios scénarios ($reel_fichiers fichiers)" >&2
  exit 1
fi

echo "  ✓ CONTRIBUTING.md et e2e/README.md : $reel_scenarios scénarios, $reel_fichiers fichiers"
