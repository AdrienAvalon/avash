#!/usr/bin/env bash
# Palier rapide : ce qui se vérifie en une ou deux minutes, sur les seules
# zones touchées. À jouer entre deux modifications ; ce n'est pas la porte.
#
# Usage : scripts/verif-rapide.sh [--tout] [--depuis <réf>]
#   --tout          toutes les zones, quel que soit le changement ;
#   --depuis <réf>  compare à <réf> (par exemple origin/main) au lieu de HEAD :
#                   les zones touchées par la branche entière.
#
# Par défaut, les zones sont celles des fichiers modifiés depuis HEAD, suivis
# ou nouveaux. Par zone :
#   - espace de travail Rust, processus RDP, serveurs de test : format et
#     clippy en `-D warnings` (qui compile) ;
#   - front : typage, ESLint, stylelint, tests Vitest ;
#   - toujours : les gardes du dépôt (scripts/gardes.sh).
#
# Ce que ce palier ne joue pas : les tests Rust, clippy en profil release, les
# audits de dépendances, le build release. `./check.sh` reste la porte avant
# toute poussée ; ce script n'écrit pas le témoin du hook de pré-commit et ne
# dit jamais « Tout est vert ».
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TOUT=0
DEPUIS=HEAD
while [ $# -gt 0 ]; do
  case "$1" in
    --tout) TOUT=1 ;;
    --depuis) shift; DEPUIS="${1:?--depuis attend une référence}" ;;
    *) echo "usage : scripts/verif-rapide.sh [--tout] [--depuis <réf>]" >&2; exit 2 ;;
  esac
  shift
done
FAILED=()

ok()  { printf '  \033[32m✓\033[0m %s\033[2m%s\033[0m\n' "$1" "$2"; }
bad() { printf '  \033[31m✗\033[0m %s\033[2m%s\033[0m\n' "$1" "$2"; FAILED+=("$1"); }
run() { # run <libellé> <répertoire> <commande...>
  local label="$1" dir="$2" sortie code debut=$SECONDS; shift 2
  sortie="$(mktemp)"
  (cd "$dir" && "$@") >"$sortie" 2>&1
  code=$?
  if [ "$code" = 0 ]; then
    ok "$label" " ($((SECONDS - debut))s)"
  else
    bad "$label" " ($((SECONDS - debut))s)"
    tail -25 "$sortie" | sed 's/^/      /'
  fi
  rm -f "$sortie"
}

# Une référence qui ne se résout pas ne donne aucune liste de fichiers : sans
# ce contrôle, le palier dirait « rien à vérifier » sur une faute de frappe.
if ! git -C "$ROOT" rev-parse --verify --quiet "$DEPUIS^{commit}" >/dev/null; then
  echo "palier rapide : la référence « $DEPUIS » ne désigne aucun commit." >&2
  exit 2
fi

# Les fichiers changés : différences suivies contre la référence, plus les
# fichiers nouveaux hors .gitignore.
changes="$(cd "$ROOT" && { git diff --name-only "$DEPUIS" -- 2>/dev/null; git ls-files --others --exclude-standard; } | sort -u)"
touche() { # touche <expression régulière étendue>
  [ "$TOUT" = 1 ] || grep -q -E "$1" <<<"$changes"
}

if [ "$TOUT" = 0 ] && [ -z "$changes" ]; then
  echo "palier rapide : aucun fichier changé depuis $DEPUIS, rien à vérifier."
  exit 0
fi

if touche '^(crates/|Cargo\.(toml|lock)$|clippy\.toml$)'; then
  printf '\n\033[1;36m▸ Rust (espace de travail)\033[0m\n'
  # build.rs d'avash-ui exige web/dist et le sidecar déposé : une première
  # porte complète les fabrique (voir « Prérequis » de check.sh).
  if [ ! -d "$ROOT/web/dist" ] || ! ls "$ROOT"/crates/avash-ui/binaries/avash-rdp-* >/dev/null 2>&1; then
    bad "prérequis" " (web/dist ou le sidecar manquent : lancer ./check.sh --quick une fois)"
  else
    run "format" "$ROOT" cargo fmt --all --check
    run "clippy" "$ROOT" cargo clippy --locked --workspace --all-targets -- -D warnings
  fi
fi

if touche '^rdp-sidecar/'; then
  printf '\n\033[1;36m▸ Processus RDP\033[0m\n'
  run "format" "$ROOT/rdp-sidecar" cargo fmt --check
  run "clippy" "$ROOT/rdp-sidecar" cargo clippy --locked --all-targets -- -D warnings
fi

for serveur in test-rdp-server test-vnc-server; do
  if touche "^$serveur/"; then
    printf '\n\033[1;36m▸ Serveur de test (%s)\033[0m\n' "$serveur"
    run "format" "$ROOT/$serveur" cargo fmt --check
    run "clippy" "$ROOT/$serveur" cargo clippy --locked --all-targets -- -D warnings
  fi
done

if touche '^web/'; then
  printf '\n\033[1;36m▸ Front\033[0m\n'
  run "typage"   "$ROOT/web" npx --no-install tsc --noEmit
  run "lint"     "$ROOT/web" npx --no-install eslint .
  run "lint css" "$ROOT/web" npx --no-install stylelint index.html
  run "tests"    "$ROOT/web" npx --no-install vitest run
fi

printf '\n\033[1;36m▸ Gardes du dépôt\033[0m\n'
run "gardes" "$ROOT" ./scripts/gardes.sh

printf '\n\033[2mdurée : %d min %02d s\033[0m\n' $((SECONDS / 60)) $((SECONDS % 60))
if [ ${#FAILED[@]} -ne 0 ]; then
  printf '\033[1;31m✗ palier rapide : %d étape(s) en échec :\033[0m\n' "${#FAILED[@]}"
  printf '  - %s\n' "${FAILED[@]}"
  exit 1
fi
printf '\033[32m✓ palier rapide passé.\033[0m \033[2m./check.sh reste la porte avant de pousser.\033[0m\n'
