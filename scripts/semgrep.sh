#!/bin/sh
# Analyse statique par Semgrep, telle que la CI la lance (securite.yml).
#
# Les règles viennent du registre public de Semgrep et évoluent : un constat
# nouveau peut paraître sans que le code ait changé. Seuls les niveaux
# WARNING et ERROR comptent ; un faux positif se justifie sur place par un
# commentaire `nosemgrep: <règle> -- <raison>`. Aucune mesure d'usage n'est
# envoyée.
set -eu
cd "$(dirname "$0")/.."
exec semgrep scan --metrics=off --error --quiet \
  --severity WARNING --severity ERROR \
  --config p/rust --config p/typescript --config p/javascript \
  --config p/security-audit --config p/github-actions \
  .
