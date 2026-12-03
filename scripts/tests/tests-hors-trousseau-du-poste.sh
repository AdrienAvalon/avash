#!/usr/bin/env bash
# Garde : les deux portes locales (check.sh et le crochet pre-commit) détournent
# le bus de session AVANT leurs tests Rust, pour que ceux-ci n'atteignent pas le
# trousseau du poste. Le 3 décembre 2026, un commit lancé sans cette précaution
# a ouvert une demande de déverrouillage à l'écran et attendu 1 h 08.
set -euo pipefail
cd "$(dirname "$0")/../.."
rouge=0
for f in check.sh scripts/hooks/pre-commit; do
  detour=$(grep -n 'DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent-avash-tests' "$f" | head -1 | cut -d: -f1 || true)
  tests=$(grep -n 'cargo test --locked --workspace' "$f" | head -1 | cut -d: -f1 || true)
  if [ -z "$detour" ] || [ -z "$tests" ] || [ "$detour" -ge "$tests" ]; then
    echo "✗ $f : le bus de session n'est pas détourné avant les tests Rust"
    rouge=1
  fi
  grep -q 'AVASH_TESTS_TROUSSEAU_REEL' "$f" || { echo "✗ $f : la dérogation AVASH_TESTS_TROUSSEAU_REEL a disparu"; rouge=1; }
done
[ "$rouge" = 0 ] && echo "✓ les portes locales n'atteignent pas le trousseau du poste"
exit "$rouge"
