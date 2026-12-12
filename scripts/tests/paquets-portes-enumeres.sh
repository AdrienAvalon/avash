#!/usr/bin/env bash
# Contrôle reproductible : chaque paquet porté du processus RDP
# (rdp-sidecar/vendor/<paquet>/Cargo.toml) figure dans toutes les listes qui
# les énumèrent à la main.
#
# - rdp-sidecar/verifier-portes.sh : un paquet absent n'y voit jamais ses tests
#   joués, alors que l'amont déclare `test = false` ;
# - scripts/balayer-cibles.sh : un paquet absent voit son répertoire de
#   construction balayé à chaque passage, puis tout recompilé au suivant ;
# - THIRD_PARTY_NOTICES.md : la copie modifiée d'un paquet IronRDP s'y nomme,
#   avec sa licence.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# Les noms de la boucle `for p in … ; do` d'un script.
boucle() {
  grep -m1 -oP '^\s*for p in \K[^;]+' "$1" | tr ' ' '\n' | sed '/^$/d'
}

echecs=()
paquets=()
for manifeste in rdp-sidecar/vendor/*/Cargo.toml; do
  paquets+=("$(basename "$(dirname "$manifeste")")")
done
[ "${#paquets[@]}" -ge 1 ] || { echo "aucun paquet porté trouvé" >&2; exit 1; }

for liste in rdp-sidecar/verifier-portes.sh scripts/balayer-cibles.sh; do
  noms=$(boucle "$liste")
  [ -n "$noms" ] || { echecs+=("$liste : boucle « for p in » introuvable"); continue; }
  for p in "${paquets[@]}"; do
    grep -qx "$p" <<<"$noms" || echecs+=("$liste : le paquet porté $p manque à la liste")
  done
  while read -r n; do
    [ -d "rdp-sidecar/vendor/$n" ] || echecs+=("$liste : $n n'est pas un paquet porté")
  done <<<"$noms"
done

for p in "${paquets[@]}"; do
  grep -q "\`$p\`\|$p, copie modifiée" THIRD_PARTY_NOTICES.md \
    || echecs+=("THIRD_PARTY_NOTICES.md : la copie modifiée $p n'est pas nommée")
done

if [ "${#echecs[@]}" -gt 0 ]; then
  printf '  ✗ %s\n' "${echecs[@]}" >&2
  exit 1
fi
echo "  ✓ ${#paquets[@]} paquets portés, nommés dans chaque liste"
