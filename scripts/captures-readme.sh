#!/usr/bin/env bash
# Régénère les captures d'écran du README (docs/captures/) sur la vraie
# application, avec le harnais de la suite bout en bout (bac à sable semé),
# dans un environnement neutre : un sshd de démonstration (compte « alice »,
# machine « app ») et un bureau XFCE servi par xrdp (compte « demo »), chacun
# dans un conteneur construit depuis e2e/captures/. Rien de la machine qui
# lance le script n'entre dans les images. Deux jeux : français et anglais.
#
# Usage : scripts/captures-readme.sh
#   Par défaut, le script construit et démarre les deux conteneurs (podman,
#   sinon docker), puis les arrête. Pour viser d'autres serveurs :
#   CAPTURES_SSH_HOTE, CAPTURES_SSH_PORT, CAPTURES_SSH_UTILISATEUR et
#   CAPTURES_SSH_CLE (clé privée autorisée sur ce serveur) ;
#   CAPTURES_RDP_HOTE, CAPTURES_RDP_PORT, CAPTURES_RDP_UTILISATEUR et
#   CAPTURES_RDP_MDP (une machine de test au mot de passe public).
#   CAPTURES_SSH_PORT (défaut 2224) et CAPTURES_RDP_PORT (défaut 3395) sont
#   aussi les ports publiés des conteneurs, sur 127.0.0.1.
#
# À lancer après un build release : le binaire embarque le front et la
# version affichée dans la barre latérale est celle de ce binaire.
#   (cd web && npx vite build) && cargo build --release -p avash-ui
set -euo pipefail
cd "$(dirname "$0")/.."
[ -x target/release/avash-ui ] || {
  echo "target/release/avash-ui absent : ./scripts/release.sh ou cargo build --release -p avash-ui d'abord" >&2
  exit 1
}
MOTEUR="${MOTEUR:-$(command -v podman || command -v docker || true)}"
travail="$(mktemp -d)"
conteneurs=()
conteneurs_bacs=()
nettoyer() {
  for c in "${conteneurs[@]}"; do "$MOTEUR" rm -f "$c" >/dev/null 2>&1 || true; done
  for b in "${conteneurs_bacs[@]}"; do rm -rf -- "$b"; done
  rm -rf -- "$travail"
}
trap nettoyer EXIT

attendre() { # hôte port
  for _ in $(seq 1 60); do
    timeout 2 bash -c "exec 3<>/dev/tcp/$1/$2" 2>/dev/null && return 0
    sleep 1
  done
  echo "rien n'écoute sur $1:$2" >&2; return 1
}

demarrer() { # image nom-de-machine port-publié port-interne [options…]
  local image="$1" machine="$2" publie="$3" interne="$4"; shift 4
  [ -n "$MOTEUR" ] || { echo "ni podman ni docker : impossible de démarrer $image" >&2; exit 1; }
  "$MOTEUR" build -q -t "localhost/$image" -f "e2e/captures/Containerfile.${image#avash-captures-}" e2e/captures >/dev/null
  "$MOTEUR" rm -f "$image" >/dev/null 2>&1 || true
  conteneurs+=("$image")
  "$MOTEUR" run -d --rm --name "$image" --hostname "$machine" \
    -p "127.0.0.1:$publie:$interne" "$@" "localhost/$image" >/dev/null
  attendre 127.0.0.1 "$publie"
}

export CAPTURES_SSH_PORT="${CAPTURES_SSH_PORT:-2224}"
export CAPTURES_RDP_PORT="${CAPTURES_RDP_PORT:-3395}"
if [ -z "${CAPTURES_SSH_HOTE:-}" ]; then
  ssh-keygen -t ed25519 -f "$travail/cle" -N "" -q -C captures
  demarrer avash-captures-ssh app "$CAPTURES_SSH_PORT" 22 -e "CLE_AUTORISEE=$(cat "$travail/cle.pub")"
  export CAPTURES_SSH_HOTE=127.0.0.1 CAPTURES_SSH_UTILISATEUR=alice CAPTURES_SSH_CLE="$travail/cle"
fi
[ -n "${CAPTURES_SSH_CLE:-}" ] || { echo "CAPTURES_SSH_CLE : clé privée autorisée sur $CAPTURES_SSH_HOTE" >&2; exit 1; }
export CAPTURES_SSH_UTILISATEUR="${CAPTURES_SSH_UTILISATEUR:-alice}"
if [ -z "${CAPTURES_RDP_HOTE:-}" ]; then
  demarrer avash-captures-bureau bureau "$CAPTURES_RDP_PORT" 3389
  export CAPTURES_RDP_HOTE=127.0.0.1 CAPTURES_RDP_UTILISATEUR=demo CAPTURES_RDP_MDP=demo-mot-de-passe
fi
[ -n "${CAPTURES_RDP_MDP:-}" ] || { echo "CAPTURES_RDP_MDP : mot de passe du bureau $CAPTURES_RDP_HOTE" >&2; exit 1; }
export CAPTURES_RDP_UTILISATEUR="${CAPTURES_RDP_UTILISATEUR:-demo}"

# Un jeu par langue : le français dans docs/captures (README.md, site), l'anglais
# dans docs/captures/en (README.en.md, site/en).
capturer() { # langue dossier
  local langue="$1" dossier="$2" cadres bac
  mkdir -p "$dossier"
  cadres="$dossier/cadres"
  rm -rf "$cadres"; mkdir -p "$cadres"
  # Le bac à sable sert de dossier personnel à l'application : son chemin
  # paraît dans la file des transferts SFTP, il ne dit rien du harnais.
  bac="$(mktemp -d "${TMPDIR:-/tmp}/alice.XXXXXX")"
  conteneurs_bacs+=("$bac")
  # Pas de sshd local du harnais : la session vient du conteneur. Jamais le
  # bureau Wayland (WebKitWebDriver n'y simule pas la souris). Sans le rendu
  # DMABUF de WebKitGTK : le rendu logiciel donne la même image sur toute
  # machine.
  (
    cd e2e
    unset WAYLAND_DISPLAY
    CAPTURES_DOSSIER="$dossier" CAPTURES_CADRES="$cadres" CAPTURES_LANGUE="$langue" \
      AVASH_E2E_SANDBOX="$bac" E2E_NO_RDP=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 \
      xvfb-run -a -s "-screen 0 1440x900x24" npx wdio run wdio.captures.conf.js
  )
  # Une capture d'une seule couleur est une capture ratée : mieux vaut s'arrêter
  # que de la publier.
  for f in "$dossier"/*.png; do
    [ "$(magick "$f" -format '%k' info:)" -gt 16 ] || { echo "capture vide (une seule teinte) : $f" >&2; exit 1; }
  done
  # Les PNG perdent leurs métadonnées (dates, logiciel) : rien d'autre que l'image.
  for f in "$dossier"/*.png; do magick "$f" -strip "$f"; done
  # La démonstration : les cadres pris aux moments clés, deux et demi par
  # seconde, en WebP animé (que GitHub affiche, cinq fois plus
  # léger qu'un GIF). Un cadre répété tient une vue à l'écran.
  if ls "$cadres"/*.png >/dev/null 2>&1; then
    ffmpeg -y -hide_banner -loglevel error -framerate 2.5 -pattern_type glob -i "$cadres/*.png" \
      -vf "scale=960:-1:flags=lanczos" -loop 0 -c:v libwebp_anim -quality 72 -compression_level 6 \
      -map_metadata -1 "$dossier/demo.webp"
  fi
  rm -rf "$cadres"
  ls -la "$dossier"
}
capturer fr "$PWD/docs/captures"
capturer en "$PWD/docs/captures/en"
# L'image de partage social (og:image du site), dans les deux langues.
scripts/apercu-social.sh

