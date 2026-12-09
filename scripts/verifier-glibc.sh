#!/usr/bin/env bash
# Vérifie qu'aucun binaire Linux livré n'exige une glibc plus récente que la
# base la plus ancienne annoncée (RELEASE.md : Debian 12, Ubuntu 22.04).
#
#   scripts/verifier-glibc.sh [--plafond X.Y] <binaire ou .deb>...
#
# Plafond par défaut : 2.35, la glibc d'Ubuntu 22.04 (Debian 12 a la 2.36).
#
# Pourquoi : un binaire construit sur une image plus récente lie les versions
# de symboles de SA glibc. L'interface peut n'exiger que GLIBC_2.34 et
# s'ouvrir, tandis que le processus RDP, qui compile du C sur les en-têtes de
# l'image (`strtol` et `sscanf` deviennent `__isoc23_*` en GLIBC_2.38), ne
# démarre pas : la fenêtre s'affiche, aucune connexion RDP ni VNC n'aboutit.
#
# Comment : on lit la table dynamique (`objdump -T`) et on retient les
# références FORTES seulement. Une référence faible (drapeau `w`, comme
# `pidfd_spawnp` que la bibliothèque standard de Rust sonde à l'exécution) ne
# bloque pas le chargement. Un .deb est extrait et chacun de ses ELF vérifié.
set -euo pipefail

PLAFOND="2.35"
if [ "${1:-}" = "--plafond" ]; then
  PLAFOND="${2:?--plafond exige une version}"
  shift 2
fi
[ $# -gt 0 ] || { echo "usage : $0 [--plafond X.Y] <binaire ou .deb>..." >&2; exit 2; }

# Vrai si la version $1 dépasse $2 (tri de versions).
depasse() {
  [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ]
}

echec=0
verifier_elf() {
  local f=$1 max
  # Colonnes de objdump -T : ... drapeaux ... (GLIBC_x.y) symbole. Les
  # références faibles portent « w » dans la colonne des drapeaux.
  max=$(objdump -T "$f" | awk '$0 ~ /\(GLIBC_[0-9.]+\)/ && $2 != "w" {
          if (match($0, /GLIBC_[0-9.]+/)) print substr($0, RSTART + 6, RLENGTH - 6)
        }' | sort -uV | tail -1)
  if [ -z "$max" ]; then
    echo "  $f : aucune référence à la glibc"
    return
  fi
  if depasse "$max" "$PLAFOND"; then
    echo "::error::$f exige GLIBC_$max, au-delà de GLIBC_$PLAFOND :"
    objdump -T "$f" | awk -v p="$PLAFOND" '$2 != "w" && match($0, /GLIBC_[0-9.]+/) {
        v = substr($0, RSTART + 6, RLENGTH - 6); print v " " $NF }' |
      while read -r v sym; do depasse "$v" "$PLAFOND" && echo "    GLIBC_$v $sym"; done
    echec=1
  else
    echo "  $f : GLIBC_$max au plus (plafond $PLAFOND)"
  fi
}

for cible in "$@"; do
  case "$cible" in
    *.deb)
      dossier=$(mktemp -d)
      trap 'rm -rf "$dossier"' EXIT
      dpkg-deb -x "$cible" "$dossier"
      trouve=0
      while IFS= read -r -d '' f; do
        if head -c 4 "$f" | grep -q $'\x7fELF'; then
          trouve=1
          verifier_elf "$f"
        fi
      done < <(find "$dossier" -type f -print0)
      [ "$trouve" = 1 ] || { echo "::error::$cible ne contient aucun binaire ELF"; echec=1; }
      ;;
    *)
      verifier_elf "$cible"
      ;;
  esac
done

exit "$echec"
