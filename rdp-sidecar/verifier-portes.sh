#!/usr/bin/env bash
# Compte les tests réellement exécutés par les paquets IronRDP portés.
#
# Le dépôt amont déclare « test = false » : une vérification qui réussit sans
# rien lancer laisserait les tests de nos correctifs muets.
#
# Chaque paquet est éprouvé depuis SON répertoire, et non par `cargo test -p`
# depuis le processus RDP : `ironrdp-pdu` a des dépendances de développement et
# n'appartient pas à cet espace de travail, ce que cargo refuse en silence
# quand la commande vient de l'extérieur.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/vendor"
# Un seul répertoire de construction pour les huit paquets, sous celui du
# processus RDP : il est mis en cache et balayé avec le reste
# (scripts/balayer-cibles.sh).
export CARGO_TARGET_DIR="$(cd .. && pwd)/target/portes"
for p in ironrdp-session ironrdp-connector ironrdp-pdu ironrdp-graphics ironrdp-rdpdr ironrdp-svc ironrdp-dvc vnc-rs; do
  # Exécution et comptage séparés : compté dans le tube, un échec arrêterait le
  # script (pipefail, set -e) sans afficher quel paquet ni quel test échoue.
  if ! sortie=$(cd "$p" && cargo test --locked 2>&1); then
    printf '%s\n' "$sortie" | tail -60 >&2
    echo "échec des tests de $p" >&2
    exit 1
  fi
  n=$(printf '%s\n' "$sortie" | grep -oP '^test result: ok\. \K\d+' \
      | awk '{s+=$1} END {print s+0}')
  [ "$n" -ge 1 ] || { echo "aucun test exécuté pour $p" >&2; exit 1; }
  echo "  $p : $n tests"
done
