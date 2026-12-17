#!/usr/bin/env bash
# Contrôle reproductible : scripts/portes-amont.sh ne conclut pas « tous à la
# version amont courante » quand il n'a pas pu lire l'amont.
#
# Le relevé hebdomadaire est le seul à dire qu'un correctif amont (IronRDP,
# vnc-rs) attend d'être fusionné sur les copies portées, que Dependabot ne voit
# pas. Joué avec un faux `cargo` :
#   1. `cargo info` en échec (registre injoignable) : code non nul, aucun « ✓ »,
#      et l'erreur de cargo est dite ;
#   2. `cargo info` qui répond la version portée de chaque paquet : code 0,
#      y compris quand cargo colore sa sortie faute de `--color never` ;
#   3. une version amont plus récente : code non nul.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
bac="$(mktemp -d)"
trap 'rm -rf "$bac"' EXIT
mkdir -p "$bac/bin"
echec=0

# Faux cargo : MODE=panne sort en erreur ; MODE=egal répond la version portée
# (lue dans le manifeste vendorisé du même nom) ; MODE=retard ajoute 1 au
# correctif.
cat > "$bac/bin/cargo" <<'FAUX'
#!/usr/bin/env bash
[ "$1" = info ] || exit 99
shift
# Comme cargo sous CARGO_TERM_COLOR=always : sans `--color never`, la sortie
# est colorée, et « version: » ne commence plus sa ligne.
titre="\033[1m\033[92mversion:\033[0m"
if [ "${1:-}" = --color ] && [ "${2:-}" = never ]; then titre="version:"; shift 2; fi
set -- info "$@"
[ "$MODE" = panne ] && { echo "error: failed to query registry" >&2; exit 101; }
for m in "$RACINE"/rdp-sidecar/vendor/*/Cargo.toml "$RACINE"/test-rdp-server/vendor/*/Cargo.toml; do
  if [ "$(sed -n 's/^name *= *"\([^"]*\)".*/\1/p' "$m" | head -1)" = "$2" ]; then
    v="$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$m" | head -1)"
    [ "$MODE" = retard ] && v="${v%.*}.$(( ${v##*.} + 1 ))"
    printf "$titre %s\n" "$v"
    exit 0
  fi
done
exit 101
FAUX
chmod +x "$bac/bin/cargo"
joue() { MODE="$1" RACINE="$ROOT" PATH="$bac/bin:$PATH" "$ROOT/scripts/portes-amont.sh" >"$bac/sortie" 2>&1; }

if joue panne; then
  echo "  ✗ portes-amont.sh rend 0 sans avoir pu lire crates.io" >&2; echec=1
fi
if grep -q '✓ paquets portés' "$bac/sortie"; then
  echo "  ✗ portes-amont.sh annonce « tous à la version amont » sans avoir rien comparé" >&2; echec=1
fi
if ! grep -q 'failed to query registry' "$bac/sortie"; then
  echo "  ✗ portes-amont.sh tait l'erreur de cargo quand il ne peut pas lire crates.io" >&2; echec=1
fi
if ! joue egal; then
  echo "  ✗ portes-amont.sh rougit alors que chaque paquet est à la version amont :" >&2
  sed 's/^/      /' "$bac/sortie" >&2; echec=1
fi
if joue retard; then
  echo "  ✗ portes-amont.sh ne voit pas un amont plus récent" >&2; echec=1
fi
[ "$echec" = 0 ] && echo "  ✓ portes-amont.sh ne conclut qu'après avoir comparé chaque paquet porté"
exit "$echec"
