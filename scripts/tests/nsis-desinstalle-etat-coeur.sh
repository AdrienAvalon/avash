#!/usr/bin/env bash
# Contrôle reproductible du désinstalleur Windows : avec la case « Supprimer
# les données de l'application », il doit effacer l'état du cœur, pas
# seulement les dossiers de la webview Tauri.
#
# Le gabarit NSIS de Tauri n'efface sous cette case que $APPDATA\<identifiant>
# et $LOCALAPPDATA\<identifiant> (dev.avash.app). Le cœur range sa
# configuration sous `dirs::config_dir()/avash` (%APPDATA%\avash) et ses
# données locales, journal des commandes et enregistrements compris, sous
# %LOCALAPPDATA%\avash (crates/avash/src/donnees_locales.rs). Le crochet
# NSIS_HOOK_POSTUNINSTALL de crates/avash-ui/windows/hooks.nsh les retire,
# sous les mêmes conditions que le gabarit : case cochée, hors mise à jour
# (une mise à jour désinstalle l'ancienne version avant d'installer la
# nouvelle, et ne doit rien effacer). Jumelle de homebrew-zap-etat-coeur.sh.
#
# shellcheck disable=SC2016 # les $ des lignes NSIS attendues sont littéraux
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

CONF="crates/avash-ui/tauri.conf.json"
HOOKS_REL="windows/hooks.nsh"
HOOKS="crates/avash-ui/${HOOKS_REL}"

# Nom du sous-dossier d'état, lu dans le code du cœur (source de vérité).
if ! grep -q 'join("avash")' crates/avash/src/rdphost.rs \
   || ! grep -q 'join("avash")' crates/avash/src/donnees_locales.rs; then
  echo "  ✗ le cœur ne range plus son état sous « avash » : adapter ce contrôle au nouveau nom" >&2
  exit 1
fi

echecs=()

declare_hooks=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["bundle"]["windows"]["nsis"].get("installerHooks", ""))' "$CONF")
if [ "$declare_hooks" != "$HOOKS_REL" ]; then
  echecs+=("$CONF ne déclare pas bundle.windows.nsis.installerHooks = \"$HOOKS_REL\" (trouvé : « $declare_hooks »)")
fi

if [ ! -f "$HOOKS" ]; then
  echecs+=("$HOOKS absent")
else
  # Le corps de la macro, commentaires retirés.
  macro=$(sed -n '/^!macro NSIS_HOOK_POSTUNINSTALL/,/^!macroend/p' "$HOOKS" | sed 's/;.*//')
  [ -n "$macro" ] || echecs+=("$HOOKS ne définit pas NSIS_HOOK_POSTUNINSTALL")
  for attendu in \
    '${If} $DeleteAppDataCheckboxState = 1' \
    '${AndIf} $UpdateMode <> 1' \
    'SetShellVarContext current' \
    'RmDir /r "$APPDATA\avash"' \
    'RmDir /r "$LOCALAPPDATA\avash"'; do
    grep -qF -- "$attendu" <<<"$macro" || echecs+=("NSIS_HOOK_POSTUNINSTALL ne contient pas : $attendu")
  done
  # Rien d'autre n'est effacé : surtout pas ~/.ssh, qui appartient à l'utilisateur.
  autres=$(grep -E '^\s*(RmDir|Delete)\b' <<<"$macro" | grep -vF -e 'RmDir /r "$APPDATA\avash"' -e 'RmDir /r "$LOCALAPPDATA\avash"' || true)
  [ -z "$autres" ] || echecs+=("NSIS_HOOK_POSTUNINSTALL efface autre chose que l'état du cœur : $autres")
fi

if ((${#echecs[@]})); then
  for e in "${echecs[@]}"; do
    echo "  ✗ $e" >&2
  done
  exit 1
fi

printf '  ✓ %s\n' 'le désinstalleur Windows efface l'"'"'état du cœur (%APPDATA%\avash, %LOCALAPPDATA%\avash) sous la case et hors mise à jour'
