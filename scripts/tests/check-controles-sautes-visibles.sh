#!/usr/bin/env bash
# Contrôle reproductible : un contrôle qui n'a pas pu tourner ne passe jamais
# pour vert.
#
# Sans cargo-audit, cargo-deny, PyYAML ou gitleaks, des contrôles de la porte
# ne tournent pas. check.sh et scripts/gardes.sh les comptent « sautés » :
#   1. run() range une commande sortie en 77 parmi les sautés, et en fait un
#      échec sous --strict ;
#   2. quand rien n'échoue mais que des contrôles sont sautés, check.sh nomme
#      chacun, ne dit pas « Tout est vert » et n'écrit pas le témoin du hook ;
#      sans contrôle sauté, il écrit le témoin ;
#   3. les branches « outil absent » de check.sh passent par `saute`, et les
#      gardes qui exigent PyYAML par `run_yaml` ;
#   4. scripts/gardes.sh, joué avec un python3 sans PyYAML, finit vert en
#      nommant les gardes sautées, et rouge sous --strict ;
#   5. scripts/release.sh valide par `check.sh --strict`.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
bac="$(mktemp -d)"
trap 'rm -rf "$bac"' EXIT
echecs=()
check="$ROOT/check.sh"

# 1. Les fonctions de check.sh, de `step()` à la première étape.
awk '/^step\(\)/{f=1} /^step "/{exit} f{print}' "$check" > "$bac/fonctions.sh"
issue() { # <strict 0|1> <code de la commande> -> « échecs sautés »
  STRICT="$1" CODE="$2" bash -c '
    FAILED=(); SAUTES=()
    . "$0"
    run "essai" . bash -c "echo outil absent; exit $CODE" >/dev/null
    echo "${#FAILED[@]} ${#SAUTES[@]}"' "$bac/fonctions.sh"
}
[ "$(issue 0 77)" = "0 1" ] || echecs+=("check.sh : une commande sortie en 77 n'est pas comptée sautée ($(issue 0 77))")
[ "$(issue 1 77)" = "1 0" ] || echecs+=("check.sh --strict : une commande sautée n'est pas un échec ($(issue 1 77))")
[ "$(issue 0 1)" = "1 0" ]  || echecs+=("check.sh : une commande en échec n'est pas comptée en échec ($(issue 0 1))")
[ "$(issue 0 0)" = "0 0" ]  || echecs+=("check.sh : une commande verte n'est pas comptée verte ($(issue 0 0))")

# 2. Le verdict final, dans un dépôt jetable.
awk '/^printf .*durée totale/{f=1} f{print}' "$check" > "$bac/fin.sh"
verdict() { # <nombre de sautés> -> sortie ; pose $bac/code
  rm -rf "$bac/depot"; mkdir -p "$bac/depot/scripts"
  cp "$ROOT/scripts/temoin-arbre.sh" "$bac/depot/scripts/"
  git -C "$bac/depot" init -q
  git -C "$bac/depot" -c user.name=essai -c user.email=essai@essai.invalid commit -q --allow-empty -m base
  set +e
  N="$1" ROOT="$bac/depot" bash -c '
    FAILED=(); SAUTES=(); SECONDS=0
    for i in $(seq 1 "$N"); do SAUTES+=("controle-$i (outil absent)"); done
    cd /
    . "$0"' "$bac/fin.sh" > "$bac/sortie" 2>&1
  echo $? > "$bac/code"
  set -e
}
verdict 2
temoin="$bac/depot/.git/avash-temoin-check"
grep -q "Tout est vert" "$bac/sortie" && echecs+=("check.sh dit « Tout est vert » avec deux contrôles sautés")
grep -q "controle-2 (outil absent)" "$bac/sortie" || echecs+=("check.sh ne nomme pas les contrôles sautés")
[ -e "$temoin" ] && echecs+=("check.sh écrit le témoin du hook alors que des contrôles ont été sautés")
verdict 0
[ -s "$temoin" ] || echecs+=("check.sh vert, lancé hors de la racine, n'écrit pas le témoin du hook")
grep -q "Tout est vert" "$bac/sortie" || echecs+=("check.sh ne dit pas « Tout est vert » quand tout a tourné")

# 3. Les branches « outil absent ».
for outil in cargo-audit cargo-deny; do
  grep -qE "saute \"[^\"]*\" \"$outil absent" "$check" || echecs+=("check.sh : l'absence de $outil ne passe pas par saute")
done
grep -q 'python3 -c "import yaml"' "$check" && echecs+=("check.sh conditionne encore des contrôles à PyYAML sans les dire sautés")
python3 - "$ROOT" <<'PY' || echecs+=("scripts/gardes.sh : une garde qui exige PyYAML est lancée par run, pas run_yaml")
import re, sys, pathlib
racine = pathlib.Path(sys.argv[1])
ko = []
for ligne in (racine / "scripts/gardes.sh").read_text(encoding="utf-8").splitlines():
    m = re.match(r'\s*run "[^"]*" "\$ROOT" \./scripts/tests/(\S+)', ligne)
    if m and re.search(r"^import yaml", (racine / "scripts/tests" / m.group(1)).read_text(encoding="utf-8"), re.M):
        ko.append(m.group(1))
if ko:
    print("    " + ", ".join(ko))
    sys.exit(1)
PY

# 4. scripts/gardes.sh avec un python3 qui n'a pas PyYAML.
mkdir -p "$bac/bin"
vrai="$(command -v python3)"
printf '#!/usr/bin/env bash\nif [ "$*" = "-c import yaml" ]; then exit 1; fi\nexec %q "$@"\n' "$vrai" > "$bac/bin/python3"
chmod +x "$bac/bin/python3"
set +e
PATH="$bac/bin:$PATH" GARDES_IMBRIQUEES=1 "$ROOT/scripts/gardes.sh" --chaine > "$bac/g" 2>&1; code=$?
PATH="$bac/bin:$PATH" GARDES_IMBRIQUEES=1 "$ROOT/scripts/gardes.sh" --chaine --strict > "$bac/gs" 2>&1; code_strict=$?
set -e
[ "$code" = 0 ] || { echecs+=("gardes.sh sans PyYAML rougit au lieu de dire les gardes sautées (code $code)"); tail -5 "$bac/g" >&2; }
grep -q "PyYAML absent" "$bac/g" || echecs+=("gardes.sh sans PyYAML ne dit pas pourquoi il saute")
grep -q "SAUTÉE" "$bac/g" || echecs+=("gardes.sh sans PyYAML ne compte pas les gardes sautées")
grep -q "Toutes les gardes sont vertes" "$bac/g" && echecs+=("gardes.sh sans PyYAML se dit vert")
[ "$code_strict" != 0 ] || echecs+=("gardes.sh --strict sans PyYAML rend 0")

# 5. La publication locale est stricte.
grep -qE '"\$ROOT/check.sh" --strict' "$ROOT/scripts/release.sh" || echecs+=("scripts/release.sh ne lance pas check.sh --strict")

if [ "${#echecs[@]}" -ne 0 ]; then
  printf '  ✗ %s\n' "${echecs[@]}" >&2
  exit 1
fi
echo "  ✓ un contrôle sauté est nommé, n'écrit pas le témoin, et devient un échec sous --strict"
