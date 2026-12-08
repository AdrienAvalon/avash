#!/usr/bin/env bash
# Contrôle reproductible : un argument de conteneur inconnu ne doit PAS rendre
# un verdict vert, ni dans conformite.sh, ni dans conformite-rdp.sh.
#
# Une faute de frappe (« xcfe », « tout » au lieu de « tous », « ssh-only »…)
# qui ne déclenche aucun contrôle laisserait `echecs` à 0 : conformite.sh
# imprimerait « tout est vert » et conformite-rdp.sh « serveurs de conformité prêts » sans rien avoir
# éprouvé. check.sh transmet `${CONFORMITE_SERVEURS:-xfce}` tel quel.
#
# Ce test rejoue les deux vrais scripts avec un argument inconnu et exige un
# code non nul et un message d'usage, jamais un verdict vert. Il rejoue aussi la
# garde de non-vacuité de conformite.sh (compteur de contrôles) en neutralisant
# l'aiguillage sur une copie du script, pour prouver qu'un aiguillage cassé
# (argument valide mais aucun contrôle joué) rougit au lieu d'imprimer
# « tout est vert ».
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

echec=0

# 1. conformite.sh avec un argument inconnu : le `case` sort AVANT tout contrôle
#    (aucun conteneur ni cargo requis), avec un code non nul et l'usage.
sortie="$(bash scripts/conformite.sh xcfe 2>&1)" && code=0 || code=$?
if [ "$code" -eq 0 ]; then
  echo "  ✗ conformite.sh xcfe a rendu le code 0 (argument inconnu accepté)" >&2
  echo "      sortie : ${sortie:-<vide>}" >&2
  echec=1
fi
if printf '%s' "$sortie" | grep -q "tout est vert"; then
  echo "  ✗ conformite.sh xcfe imprime « tout est vert » sans rien éprouver" >&2
  echec=1
fi
if ! printf '%s' "$sortie" | grep -q "usage"; then
  echo "  ✗ conformite.sh xcfe n'imprime pas de message d'usage" >&2
  echo "      sortie : ${sortie:-<vide>}" >&2
  echec=1
fi

# 2. conformite-rdp.sh up avec un argument inconnu : le `case` sort AVANT `lancer`
#    (aucun moteur de conteneur requis), avec un code non nul et l'usage.
sortie="$(bash scripts/conformite-rdp.sh up xcfe 2>&1)" && code=0 || code=$?
if [ "$code" -eq 0 ]; then
  echo "  ✗ conformite-rdp.sh up xcfe a rendu le code 0 (argument inconnu accepté)" >&2
  echo "      sortie : ${sortie:-<vide>}" >&2
  echec=1
fi
if printf '%s' "$sortie" | grep -q "serveurs de conformité prêts"; then
  echo "  ✗ conformite-rdp.sh up xcfe imprime « serveurs de conformité prêts » sans démarrer de conteneur" >&2
  echec=1
fi
if ! printf '%s' "$sortie" | grep -q "usage"; then
  echo "  ✗ conformite-rdp.sh up xcfe n'imprime pas de message d'usage" >&2
  echo "      sortie : ${sortie:-<vide>}" >&2
  echec=1
fi

# 3. Garde de non-vacuité de conformite.sh : sur une copie dont l'aiguillage est
#    neutralisé (régression future simulée), un argument VALIDE ne joue aucun
#    contrôle ; la garde du compteur doit rougir au lieu d'imprimer « tout est
#    vert ». On ne touche qu'aux lignes d'aiguillage `[ "$quoi" … ] && eprouver…`.
banc="$(mktemp -d)"
trap 'rm -rf "$banc"' EXIT
sed -E '/^\[ "\$quoi"/ s/&& eprouver[a-z_]*.*/\&\& true/' scripts/conformite.sh >"$banc/conformite.sh"
if ! grep -q "controles" "$banc/conformite.sh"; then
  echo "  ✗ la garde de non-vacuité (compteur « controles ») est absente de conformite.sh" >&2
  echec=1
fi
sortie="$(bash "$banc/conformite.sh" tous 2>&1)" && code=0 || code=$?
if [ "$code" -eq 0 ]; then
  echo "  ✗ conformite.sh sans aucun contrôle joué rend le code 0 (garde absente)" >&2
  echo "      sortie : ${sortie:-<vide>}" >&2
  echec=1
fi
if printf '%s' "$sortie" | grep -q "tout est vert"; then
  echo "  ✗ conformite.sh imprime « tout est vert » alors qu'aucun contrôle n'a été joué" >&2
  echec=1
fi

if [ "$echec" -ne 0 ]; then
  echo "  → valider l'argument (case xfce|gnome|ssh|tous) et garder le compteur de contrôles" >&2
  exit 1
fi

echo "  ✓ argument inconnu refusé (conformite.sh, conformite-rdp.sh) et verdict vert exigeant un contrôle joué"
