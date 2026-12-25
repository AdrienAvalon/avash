#!/usr/bin/env bash
# Le robot : des gestes au hasard dans l'application réelle, comparés après
# chacun à un modèle et à ce que lit `ssh -G` (e2e/robot/robot.spec.js).
#
#   scripts/robot.sh [gestes] [graine]     (200 gestes, graine du moment)
#
# Demande l'application construite (`cargo build --release -p avash-ui`), les
# dépendances de e2e/ et un écran (Xvfb sinon). Un échec donne sa graine : la
# même la rejoue.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/e2e"
export ROBOT_GESTES="${1:-200}"
export ROBOT_GRAINE="${2:-$((RANDOM * 32768 + RANDOM))}"
nombre='^[0-9]+$'
# Zéro geste réussirait toujours.
if ! [[ "$ROBOT_GESTES" =~ ^[1-9][0-9]*$ && "$ROBOT_GRAINE" =~ $nombre ]]; then
  echo "usage : $0 [gestes] [graine]" >&2
  exit 2
fi
# Aucun serveur de test : le robot n'ouvre pas de session.
export E2E_NO_RDP=1
unset WAYLAND_DISPLAY
exec xvfb-run -a -s "-screen 0 1700x1100x24" npx --no-install wdio run wdio.robot.conf.js
