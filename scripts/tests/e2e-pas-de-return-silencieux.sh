#!/usr/bin/env bash
# Contrôle reproductible : aucun scénario de e2e/specs ne sort par `return`
# avant ses assertions selon la plateforme ou un état absent.
#
# Mocha compte un `it` qui rend la main sans rien affirmer comme réussi : sous
# Windows, « Ctrl+C sans sélection interrompt toujours la commande » passerait
# en vert sans avoir vérifié l'interruption. Un scénario qui ne peut pas
# conclure appelle `this.skip()` : le rapport le dit sauté. Sont refusés
# `if (EMBARQUE) return`, `if (WINDOWS) return`, `if (MACOS) return` et
# `if (… === null) return`.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fautes="$(grep -nE 'if \((!?(EMBARQUE|WINDOWS|MACOS)|[^)]*=== null)\)[[:space:]]*return[[:space:]]*;' e2e/specs/*.spec.js || true)"
if [ -n "$fautes" ]; then
  echo "  ✗ scénarios qui sortent sans rien affirmer (utiliser this.skip()) :" >&2
  sed 's/^/      /' <<<"$fautes" >&2
  exit 1
fi
echo "  ✓ aucun scénario ne sort en silence : ce qui ne peut pas conclure se dit sauté"
