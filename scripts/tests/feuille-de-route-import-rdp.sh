#!/usr/bin/env bash
# Contrôle reproductible : la section « Import depuis PuTTY et MobaXterm » de
# docs/feuille-de-route.md
# décrit bien ce que le code reprend, en particulier les bureaux RDP MobaXterm.
#
# Le code lit les signets `#91` de MobaXterm (crates/avash/src/import.rs :
# `BureauImporte`, parse `#91#`) et les écrit dans le magasin rdphost
# (crates/avash-ui/src/commands/import.rs : `upsert_host_in(hosts_path(), …)`).
# Ce contrôle prend le code pour vérité : si les bureaux RDP y sont repris, la
# section ne doit pas les dire ignorés et doit les mentionner (`#91`). Elle se
# repère par son titre, pas par son numéro : réordonner les axes ne la perd pas.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

echecs=0
feuille="docs/feuille-de-route.md"
import_coeur="crates/avash/src/import.rs"

# Vérité : le cœur reprend-il les bureaux RDP MobaXterm ? (type dédié + parse #91)
if ! grep -q 'struct BureauImporte' "$import_coeur" || ! grep -q '#91#' "$import_coeur"; then
  echo "  ✓ $import_coeur ne reprend plus les bureaux RDP : rien à exiger de la feuille de route" >&2
  exit 0
fi

# Section « Import depuis PuTTY et MobaXterm » (numérotée ou non), arrêtée au
# titre suivant de même niveau ou de niveau supérieur. Un titre en double
# rendrait le contrôle ambigu : il est refusé.
titre='^### ([0-9]+[.][0-9]+ )?Import depuis PuTTY et MobaXterm'
occurrences="$(grep -cE "$titre" "$feuille" || true)"
if [[ "$occurrences" -ne 1 ]]; then
  echo "  ✗ $feuille : $occurrences titre(s) « Import depuis PuTTY et MobaXterm » (un seul attendu)" >&2
  exit 1
fi
section="$(awk -v titre="$titre" '
  $0 ~ titre { dans=1; next }
  dans && /^(#|##|###) / { exit }
  dans { print }
' "$feuille")"

if [[ -z "${section//[[:space:]]/}" ]]; then
  echo "  ✗ $feuille : section « Import depuis PuTTY et MobaXterm » vide" >&2
  exit 1
fi

# La formulation fautive « Seules les sessions SSH sont reprises » nie l'import RDP.
if grep -qi 'Seules les sessions SSH sont reprises' <<< "$section"; then
  echo "  ✗ $feuille (Import) : « Seules les sessions SSH sont reprises » alors que le code reprend les bureaux RDP MobaXterm" >&2
  echecs=1
fi

# La section doit citer les bureaux RDP et leur marqueur #91.
if ! grep -qi 'bureaux RDP' <<< "$section" || ! grep -q '#91' <<< "$section"; then
  echo "  ✗ $feuille (Import) : l'import des bureaux RDP MobaXterm (\`#91\`) n'est pas mentionné" >&2
  echecs=1
fi

if [[ "$echecs" -ne 0 ]]; then
  exit 1
fi

echo "  ✓ $feuille (Import) : import RDP MobaXterm décrit conformément au code"
