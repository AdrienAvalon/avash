#!/usr/bin/env bash
# Contrôle reproductible : la ligne « Shell incorporé » du tableau des
# compteurs de docs/qualite.md dit vrai jusque dans son détail. Le total
# affiché et les deux sous-comptes cités entre parenthèses (essais du binaire,
# essais unitaires) s'accordent au décompte réel des `#[test]` de `shell/`.
# Le code fait foi : le contrôle rougit tant que la cellule ne le cite pas
# exactement.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# Vérité : un attribut de test par ligne, dans les sources et dans les essais
# du binaire.
reel_unitaires="$(cat shell/src/*.rs | grep -cE '^[[:space:]]*#\[test\]')"
reel_binaire="$(cat shell/tests/*.rs | grep -cE '^[[:space:]]*#\[test\]')"
reel_total=$((reel_unitaires + reel_binaire))
if [ "$reel_unitaires" -eq 0 ] || [ "$reel_binaire" -eq 0 ]; then
  echo "  ✗ shell/ : aucun essai trouvé (unitaires $reel_unitaires, binaire $reel_binaire), le contrôle ne lit plus le code" >&2
  exit 1
fi

# verifie <docs/qualite.md> : rend 1 au premier écart, en le nommant.
verifie() {
  local ligne total
  ligne="$(grep -E '^\| Shell incorporé \(`shell`\) \|' "$1" || true)"
  if [ -z "$ligne" ]; then
    echo "  ✗ $1 : ligne « Shell incorporé » introuvable dans le tableau des compteurs" >&2
    return 1
  fi
  total="$(printf '%s' "$ligne" | awk -F'|' '{gsub(/ /,"",$3); print $3}')"
  if [ "$total" != "$reel_total" ]; then
    echo "  ✗ $1 annonce $total essais du shell incorporé, shell/ en compte $reel_total" >&2
    return 1
  fi
  if ! printf '%s' "$ligne" | grep -qF "vrais scripts ($reel_binaire)" \
    || ! printf '%s' "$ligne" | grep -qF "essais unitaires ($reel_unitaires)"; then
    echo "  ✗ $1 : la ligne « Shell incorporé » doit citer « vrais scripts ($reel_binaire) » et « essais unitaires ($reel_unitaires) »" >&2
    return 1
  fi
}

echec=0
verifie docs/qualite.md || echec=1

# Contrôle négatif : une ligne en retard d'un essai doit rougir, sinon ce
# script ne prouve rien.
bac="$(mktemp -d)"
trap 'rm -rf "$bac"' EXIT
sed -E "s/^(\| Shell incorporé \(\`shell\`\) \|) [0-9]+ /\1 $((reel_total - 1)) /" docs/qualite.md > "$bac/qualite.md"
if verifie "$bac/qualite.md" 2>/dev/null; then
  echo "  ✗ contrôle négatif : une ligne « Shell incorporé » en retard est passée pour à jour" >&2
  echec=1
fi

if [ "$echec" -eq 0 ]; then
  echo "  ✓ docs/qualite.md : ligne « Shell incorporé » exacte ($reel_total = binaire $reel_binaire + unitaires $reel_unitaires)"
fi
exit "$echec"
