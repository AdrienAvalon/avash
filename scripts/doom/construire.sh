#!/usr/bin/env bash
# Reconstruit les deux fichiers de web/doom/ : le moteur (doomgeneric, GPL-2,
# compilé en JavaScript pur par emscripten, sans WebAssembly ni eval, la CSP de
# l'application reste telle quelle) et les données (Freedoom phase 1, BSD,
# allégées par alleger-wad.py). Les sources sont épinglées par empreinte.
# Besoins : emscripten, git, curl, unzip, python3. Rien n'est lancé par la
# compilation d'Avash : les deux fichiers produits sont suivis par git.
#
# Usage : scripts/doom/construire.sh
set -euo pipefail
ici="$(cd "$(dirname "$0")" && pwd)"
sortie="$ici/../../web/doom"
travail="${XDG_CACHE_HOME:-$HOME/.cache}/avash-doom"
moteur_commit="e257a09"
freedoom_url="https://github.com/freedoom/freedoom/releases/download/v0.13.0/freedoom-0.13.0.zip"
freedoom_sha="3f9b264f3e3ce503b4fb7f6bdcb1f419d93c7b546f4df3e874dd878db9688f59"

command -v emcc >/dev/null || {
  echo "emcc introuvable : installer Emscripten (emsdk ou paquet de la distribution) et le mettre dans le PATH" >&2
  exit 1
}
export EM_CACHE="$travail/emcache"
mkdir -p "$travail" "$sortie"
cd "$travail"

[ -d doomgeneric ] || git clone -q https://github.com/ozkl/doomgeneric.git
git -C doomgeneric checkout -q "$moteur_commit"
[ -f freedoom.zip ] || curl -sfL -o freedoom.zip "$freedoom_url"
echo "$freedoom_sha  freedoom.zip" | sha256sum -c --quiet
unzip -oq freedoom.zip

sources="dummy am_map doomdef doomstat dstrings d_event d_items d_iwad d_loop
d_main d_mode d_net f_finale f_wipe g_game hu_lib hu_stuff info i_cdmus
i_endoom i_joystick i_scale i_sound i_system i_timer memio m_argv m_bbox
m_cheat m_config m_controls m_fixed m_menu m_misc m_random p_ceilng p_doors
p_enemy p_floor p_inter p_lights p_map p_maputl p_mobj p_plats p_pspr p_saveg
p_setup p_sight p_spec p_switch p_telept p_tick p_user r_bsp r_data r_draw
r_main r_plane r_segs r_sky r_things sha1 sounds statdump st_lib st_stuff
s_sound tables v_video wi_stuff w_checksum w_file w_main w_wad z_zone
w_file_stdc i_input i_video doomgeneric"
# Copie de travail : le message du menu pour les épisodes absents parle d'une
# version à commander, il est réécrit.
rm -rf src && cp -r doomgeneric/doomgeneric src
python3 - <<'PY'
import re
p = "src/d_englsh.h"
s = open(p, encoding="latin-1").read()
t, n = re.subn(r'#define SWSTRING\s*\\\n(?:"[^\n]*\\\n)*"[^\n]*PRESSKEY',
               lambda _: r'#define SWSTRING "only the first episode fits\n\nin this terminal.\n\n"PRESSKEY', s)
assert n == 1, "SWSTRING introuvable"
open(p, "w", encoding="latin-1").write(t)
PY
fichiers=()
for s in $sources; do fichiers+=("src/$s.c"); done

emcc -O2 -w -DDOOMGENERIC_RESX=320 -DDOOMGENERIC_RESY=200 \
  -Isrc "${fichiers[@]}" "$ici/plateforme.c" \
  -sWASM=0 -sENVIRONMENT=worker -sDYNAMIC_EXECUTION=0 -sMODULARIZE=1 \
  -sEXPORT_ES6=1 -sEXPORT_NAME=creerDoom -sINITIAL_MEMORY=67108864 \
  -sALLOW_MEMORY_GROWTH=0 -sEXPORTED_RUNTIME_METHODS=FS,HEAPU32 -sEXIT_RUNTIME=0 \
  -o "$sortie/moteur.js"
python3 "$ici/alleger-wad.py" freedoom-0.13.0/freedoom1.wad "$sortie/doom.wad"
cp doomgeneric/LICENSE "$sortie/LICENCE-moteur-GPL-2.txt"
cp freedoom-0.13.0/COPYING.txt "$sortie/LICENCE-freedoom-BSD.txt"
cp freedoom-0.13.0/CREDITS.txt "$sortie/CREDITS-freedoom.txt"
ls -l "$sortie"
