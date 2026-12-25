#!/usr/bin/env bash
# Essais Rust rejoués sur une machine saturée, pour voir ceux qui dépendent du
# hasard de l'ordonnanceur avant qu'ils ne rougissent un jour sans raison.
#
#   scripts/sous-charge.sh [passages]     (24 par défaut)
#
# Chaque binaire d'essai du cœur (unités, intégration) se joue d'abord seul :
# s'il échoue là, ce n'est pas la charge. Puis `passages` exemplaires entiers,
# un par cœur à la fois, chacun menant déjà ses essais en parallèle. Un essai
# tombé est nommé avec son nombre d'échecs ; un exemplaire sans verdict (délai,
# arrêt brutal) est compté aussi.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

passages="${1:-24}"
[[ "$passages" =~ ^[1-9][0-9]*$ ]] || { echo "usage : $0 [passages]" >&2; exit 2; }
DELAI="${SOUS_CHARGE_DELAI:-900}"
sortie="$(mktemp -d)"
trap 'rm -rf "$sortie"' EXIT

mapfile -t binaires < <(cargo test --locked -p avash --lib --test integration --no-run --message-format=json \
  | python3 -c '
import json, sys
for l in sys.stdin:
    m = json.loads(l)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"]:
        print(m["executable"])')
[ "${#binaires[@]}" -eq 2 ] || { echo "✗ ${#binaires[@]} binaire(s) d'essai trouvé(s), 2 attendus" >&2; exit 1; }

echecs=0
cd crates/avash
for binaire in "${binaires[@]}"; do
  nom="$(basename "$binaire")"; nom="${nom%-*}"
  if ! timeout "$DELAI" "$binaire" > "$sortie/seul.log" 2>&1; then
    echo "✗ $nom échoue déjà seul :" >&2; grep -E 'FAILED|panicked' "$sortie/seul.log" >&2 || tail -5 "$sortie/seul.log" >&2
    exit 1
  fi
  essais="$(sed -n 's/^test result: ok\. \([0-9]*\) passed.*/\1/p' "$sortie/seul.log")"
  [ "${essais:-0}" -gt 0 ] || { echo "✗ $nom ne joue aucun essai" >&2; exit 1; }
  rm -f "$sortie"/passage-*
  # shellcheck disable=SC2016  # $1 à $4 sont ceux du shell lancé par xargs
  seq "$passages" | xargs -P "$(nproc)" -I{} bash -c \
    'timeout "$3" "$1" > "$2/passage-$4.log" 2>&1 || touch "$2/passage-$4.ko"' _ "$binaire" "$sortie" "$DELAI" {}
  tombes="$(find "$sortie" -name 'passage-*.ko' | wc -l)"
  if [ "$tombes" -eq 0 ]; then
    echo "  ✓ $nom : $essais essais, $passages passages sous charge"
    continue
  fi
  echecs=1
  echo "  ✗ $nom : $tombes passage(s) sur $passages en échec" >&2
  { grep -hE '^test .* \.\.\. FAILED$' "$sortie"/passage-*.log || true; } | sort | uniq -c | sort -rn | sed 's/^/     /' >&2
  # Le lieu et la raison, sans le numéro de fil, qui change à chaque passage.
  awk '/panicked at/ { sub(/.*panicked at /, ""); lieu = $0; getline; print lieu " " substr($0, 1, 200) }' "$sortie"/passage-*.log \
    | sort | uniq -c | sort -rn | head -20 | sed 's/^/     /' >&2
  muets="$(grep -L '^test result' "$sortie"/passage-*.log | wc -l)" || true
  [ "${muets:-0}" -eq 0 ] || echo "     $muets passage(s) sans verdict (délai de $DELAI s ou arrêt brutal)" >&2
done
exit "$echecs"
