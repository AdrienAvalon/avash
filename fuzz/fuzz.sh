#!/usr/bin/env bash
# Joue chaque cible de fuzzing pendant DUREE secondes (60 par défaut), depuis
# les graines commises (`seeds/`) vers un corpus local (`corpus/`, ignoré par
# git). Joue TOUTES les cibles, puis sort en erreur s'il y a eu au moins un
# plantage : l'entrée fautive est dans `artifacts/<cible>/`, rejouable avec
# `cargo +nightly fuzz run <cible> <fichier>`.
#
# Usage : `fuzz/fuzz.sh` joue toutes les cibles ; `fuzz/fuzz.sh <cible>…` ne
# joue que celles-là (une cible neuve se secoue seule avant la campagne
# complète). Un nom inconnu est une erreur : une faute de frappe ne doit pas
# passer pour une campagne verte sur zéro cible.
#
# Un plantage n'arrête pas la campagne : elle dit l'état de toutes les cibles
# en une passe.
set -uo pipefail
cd "$(dirname "$0")"
DUREE="${DUREE:-60}"
# La chaîne nightly : `nightly` en local, une nightly datée dans les workflows
# (TOOLCHAIN_FUZZ), pour que la campagne qui conditionne une publication ne
# dépende pas de la nightly du jour.
TOOLCHAIN="${TOOLCHAIN_FUZZ:-nightly}"
# Les cibles se lisent dans les Cargo.toml, qui les déclarent : une liste en
# dur prendrait du retard et laisserait des cibles compilées mais jamais jouées.
#
# Deux crates : `fuzz/` (le cœur) et `fuzz/rdp/` (le processus RDP, par sa
# bibliothèque), car le cœur et IronRDP ne tiennent pas dans un même graphe de
# dépendances (voir rdp/Cargo.toml). Graines et corpus restent ici, par cible.
CRATES=(. rdp)
CIBLES=()
DOSSIERS=()
for crate in "${CRATES[@]}"; do
  mapfile -t lues < <(sed -n '/^\[\[bin\]\]/,/^$/ s/^name = "\(.*\)"/\1/p' "$crate/Cargo.toml")
  if [ "${#lues[@]}" -eq 0 ]; then
    echo "✗ fuzz : aucune cible lue dans fuzz/$crate/Cargo.toml" >&2
    exit 1
  fi
  for c in "${lues[@]}"; do
    CIBLES+=("$c")
    DOSSIERS+=("$crate")
  done
  # `cargo fuzz` (0.13) n'a pas d'option `--locked` : le verrou se vérifie
  # avant la campagne, sinon la première cible réécrirait en silence un
  # Cargo.lock périmé.
  if ! (cd "$crate" && cargo metadata --locked --format-version 1 >/dev/null); then
    echo "✗ fuzz : fuzz/$crate/Cargo.lock n'est plus à jour (cargo update -p avash ou -p avash-rdp)" >&2
    exit 1
  fi
done
if [ "$#" -gt 0 ]; then
  CHOISIES=()
  CHOISIS_DOSSIERS=()
  for demande in "$@"; do
    trouve=0
    for i in "${!CIBLES[@]}"; do
      if [ "${CIBLES[$i]}" = "$demande" ]; then
        CHOISIES+=("$demande")
        CHOISIS_DOSSIERS+=("${DOSSIERS[$i]}")
        trouve=1
      fi
    done
    if [ "$trouve" -eq 0 ]; then
      echo "✗ fuzz : cible « $demande » inconnue (voir les [[bin]] de fuzz/Cargo.toml et fuzz/rdp/Cargo.toml)" >&2
      exit 1
    fi
  done
  CIBLES=("${CHOISIES[@]}")
  DOSSIERS=("${CHOISIS_DOSSIERS[@]}")
fi
journal="$(mktemp)"
trap 'rm -f "$journal"' EXIT
echecs=()
for i in "${!CIBLES[@]}"; do
  c="${CIBLES[$i]}"
  # `--fuzz-dir` après les chemins : la cible reste le premier argument de
  # `fuzz run`, comme le lit la garde scripts/tests/fuzz-continue-toutes-cibles.sh.
  dossier=()
  [ "${DOSSIERS[$i]}" = "." ] || dossier=(--fuzz-dir "${DOSSIERS[$i]}")
  mkdir -p "corpus/$c"
  echo "▸ fuzz : $c (${DUREE}s)"
  # La sortie brute va dans un journal dont on n'affiche que l'essentiel. Sur
  # échec, sa fin est déversée (une erreur de compilation s'y lit), puis on
  # passe à la cible suivante.
  if ! cargo "+$TOOLCHAIN" fuzz run "$c" "corpus/$c" "seeds/$c" "${dossier[@]}" -- \
      -max_total_time="$DUREE" -timeout=10 -max_len=65536 -print_final_stats=1 \
      >"$journal" 2>&1; then
    grep -E "^(#[0-9]+.*(DONE|NEW|pulse)|==.*ERROR|.*panicked|SUMMARY|stat::|▸|Running|Failing|Output of)" \
      "$journal" | tail -12 || true
    echo "✗ fuzz : « $c » a échoué, fin du journal brut :" >&2
    tail -60 "$journal" >&2
    echecs+=("$c")
    continue
  fi
  grep -E "^(#[0-9]+.*(DONE|NEW|pulse)|SUMMARY|stat::)" "$journal" | tail -12 || true
done
if [ "${#echecs[@]}" -ne 0 ]; then
  echo "✗ fuzz : ${#echecs[@]} cible(s) sur ${#CIBLES[@]} en échec : ${echecs[*]}" >&2
  exit 1
fi
echo "✓ fuzz : ${#CIBLES[@]} cibles, aucune entrée fautive"
