#!/usr/bin/env bash
# Contrôle reproductible : la garde (scripts/guard.sh) doit proscrire, dans les
# sources Rust, les restes de mise au point et de contrôle négatif. Un
# contrôle négatif oublié (`break false, // CONTROLE NEGATIF` à la place de
# `break true`) passe le format, clippy et les tests unitaires du module ; le
# marqueur, lui, est trivial à repérer.
#
# On rejoue la VRAIE guard.sh dans un bac à sable qui imite la disposition du
# dépôt (web/ pour la partie front, et les répertoires Rust qu'elle scanne) avec
# une unique source Rust contenant le cas. Contre une garde qui ignorerait le
# Rust, tous les cas « doit rougir » resteraient verts : le test rougirait.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

guard="$PWD/scripts/guard.sh"
echec=0

joue_garde() { # contenu_de_la_source_rust
  local bac code
  bac="$(mktemp -d)"
  mkdir -p "$bac/scripts" "$bac/web" \
    "$bac/crates/avash/src" "$bac/crates/avash-ui/src" "$bac/rdp-sidecar/src" \
    "$bac/test-rdp-server/src" "$bac/test-vnc-server/src" "$bac/fuzz/fuzz_targets"
  cp "$guard" "$bac/scripts/guard.sh"
  # Partie front neutre : la garde doit y rester verte.
  : > "$bac/web/index.html"
  printf 'export const x = 1;\n' > "$bac/web/cas.ts"
  # `${2:-crates/avash/src}` : le même cas peut être posé dans n'importe quel
  # répertoire Rust surveillé, pour vérifier qu'aucun n'échappe à la garde.
  printf '%s\n' "$1" > "$bac/${2:-crates/avash/src}/cas.rs"
  ( cd "$bac" && bash scripts/guard.sh >/dev/null 2>&1 ) && code=0 || code=$?
  rm -rf "$bac"
  return "$code"
}

doit_rougir() { # description  contenu  [répertoire]
  if joue_garde "$2" "${3:-}"; then
    echo "  ✗ garde restée verte alors qu'elle devait proscrire : $1" >&2
    echo "      contenu : $2" >&2
    echec=1
  fi
}

doit_verdir() { # description  contenu  [répertoire]
  if ! joue_garde "$2" "${3:-}"; then
    echo "  ✗ garde a rougi sur un cas légitime : $1" >&2
    echo "      contenu : $2" >&2
    echec=1
  fi
}

# Le cas type, en fin de ligne de code.
doit_rougir "contrôle négatif en fin de ligne" 'Some(russh::ChannelMsg::Failure) => break false, // CONTROLE NEGATIF'
doit_rougir "contrôle négatif sur sa ligne"    '// CONTROLE NEGATIF : neutralisé'
doit_rougir "contrôle négatif accentué"        '// CONTRÔLE NÉGATIF'
doit_rougir "contrôle négatif avec tiret bas"  'let _ = x; // CONTROLE_NEGATIF'
doit_rougir "dbg! oublié"                      'let y = dbg!(x + 1);'
doit_rougir "todo! oublié"                     'fn f() { todo!() }'

# `fuzz/fuzz_targets/`, hors espace de travail, n'est relu ni par clippy ni
# par check.sh : un dbg!() laissé pendant le diagnostic d'un plantage
# cargo-fuzz y passerait inaperçu.
doit_rougir "dbg! dans une cible de fuzzing" 'let y = dbg!(donnee);' 'fuzz/fuzz_targets'
doit_rougir "contrôle négatif dans une cible de fuzzing" '// CONTROLE NEGATIF' 'fuzz/fuzz_targets'

doit_verdir "code ordinaire"                   'fn f(a: u32) -> u32 { a + 1 }'
doit_verdir "commentaire en prose (minuscules)" '// un contrôle négatif a été fait à la main, puis remis'
doit_verdir "commentaire qui nomme dbg!"       '// ne pas laisser de dbg!() ici'
doit_verdir "commentaire qui nomme todo!"      '/* pas de todo!() dans une source commitée */'

if [ "$echec" -ne 0 ]; then
  echo "✗ guard-marqueurs-rust : la garde ne couvre pas les restes Rust." >&2
  exit 1
fi
echo "✓ guard-marqueurs-rust : contrôle négatif, dbg! et todo! proscrits dans le Rust, prose et code sains épargnés"
