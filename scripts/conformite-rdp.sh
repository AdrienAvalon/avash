#!/usr/bin/env bash
# Serveurs de conformité locaux : des serveurs xrdp en conteneur, pour éprouver le rendu et
# les entrées contre de vrais serveurs plutôt que des simulacres. Image
# cisaillée, clavier mal transposé ou connexion suspendue ne se voient que là.
#
#   scripts/conformite-rdp.sh up [xfce|gnome|ssh|standard|tous]   démarre
#   scripts/conformite-rdp.sh down                   arrête et nettoie
#   scripts/conformite-rdp.sh status                 état et ports
#   scripts/conformite-rdp.sh cible <nom>            « hôte port » à joindre
#   scripts/conformite-rdp.sh animer <nom>           commande qui anime le bureau
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# Nom et ports surchargeables : deux jeux de serveurs peuvent tourner côte à côte sur une
# même machine (deux arbres de travail, deux essais en parallèle) sans
# s'arrêter ni se reconstruire l'un l'autre.
CONFORMITE_NOM="${CONFORMITE_NOM:-avash-conformite}"
PORT_XFCE="${CONFORMITE_PORT_XFCE:-3390}"
PORT_GNOME="${CONFORMITE_PORT_GNOME:-3391}"
PORT_SSH="${CONFORMITE_PORT_SSH:-2222}"
# Les trois xrdp qui ne parlent que l'ancienne sécurité RDP, une même image
# réglée au lancement : voir conformite/Containerfile.standard.
PORT_STANDARD="${CONFORMITE_PORT_STANDARD:-3392}"
PORT_STANDARD_RDP="${CONFORMITE_PORT_STANDARD_RDP:-3393}"
PORT_STANDARD_FAIBLE="${CONFORMITE_PORT_STANDARD_FAIBLE:-3394}"
STANDARDS="standard standard-rdp standard-faible"
# podman ou docker, selon ce qui est installé.
MOTEUR="${MOTEUR:-$(command -v podman >/dev/null 2>&1 && echo podman || echo docker)}"
# Où joindre les conteneurs. En local, le démon publie sur la boucle locale.
# Dans un job de CI conteneurisé, le job pilote le démon de l'hôte par son
# socket : les conteneurs publient sur l'adresse du pont Docker (172.17.0.1),
# que le job joint et qui n'est pas exposée sur le réseau. Une adresse IPv4
# sert donc aussi de liaison ; un nom d'hôte (démon distant, docker-in-docker)
# impose de publier sur toutes les interfaces de ce démon. Les contrôles de
# conformite.sh lisent la même variable.
CONFORMITE_HOTE="${CONFORMITE_HOTE:-127.0.0.1}"
case "$CONFORMITE_HOTE" in
  *[!0-9.]*) LIAISON="0.0.0.0" ;;
  *) LIAISON="$CONFORMITE_HOTE" ;;
esac
# Mode réseau : CONFORMITE_RESEAU nomme un réseau Docker dédié. Les conteneurs de
# test y tournent sans publier de port, et l'appelant, s'il est lui-même un
# conteneur (un job de CI qui pilote le démon de l'hôte par son socket), s'y
# raccorde pour les joindre par leur adresse sur ce réseau. Depuis un
# conteneur, un port publié sur 172.17.0.1 ne répond pas : les règles de
# Docker ne traduisent pas le trafic qui vient du pont lui-même. Et rien n'est
# exposé sur le réseau de l'hôte. `cible <nom>` rend « hôte port » dans l'un ou
# l'autre mode : c'est ce que conformite.sh interroge.
CONFORMITE_RESEAU="${CONFORMITE_RESEAU:-}"

adresse() { # nom → adresse du conteneur sur CONFORMITE_RESEAU
  $MOTEUR inspect -f "{{(index .NetworkSettings.Networks \"$CONFORMITE_RESEAU\").IPAddress}}" "$CONFORMITE_NOM-$1"
}

# Options de lancement propres à un conteneur. Celui de GNOME fait tourner
# systemd en PID 1 (GNOME exige logind, voir conformite/Containerfile.gnome) :
# podman sait le faire seul (`--systemd=always` monte /run, /tmp et la
# hiérarchie de cgroups qu'il faut) ; docker demande qu'on les lui donne.
# CONFORMITE_OPTIONS_GNOME remplace le tout, pour un moteur ou un hôte qui en veut
# d'autres. La variante docker est éprouvée par la chaîne d'intégration.
options_de() { # nom
  [ "$1" = "gnome" ] || return 0
  if [ -n "${CONFORMITE_OPTIONS_GNOME:-}" ]; then
    echo "$CONFORMITE_OPTIONS_GNOME"
  elif [ "$(basename "$MOTEUR")" = "podman" ]; then
    echo "--systemd=always"
  else
    echo "--cgroupns=host --cap-add SYS_ADMIN --tmpfs /run --tmpfs /run/lock --tmpfs /tmp -v /sys/fs/cgroup:/sys/fs/cgroup:rw"
  fi
}

port_interne() { case "$1" in ssh) echo 22 ;; *) echo 3389 ;; esac; }
port_publie()  {
  case "$1" in
    xfce) echo "$PORT_XFCE" ;; gnome) echo "$PORT_GNOME" ;; ssh) echo "$PORT_SSH" ;;
    standard) echo "$PORT_STANDARD" ;; standard-rdp) echo "$PORT_STANDARD_RDP" ;;
    standard-faible) echo "$PORT_STANDARD_FAIBLE" ;;
  esac
}

# Image d'un conteneur : la sienne, sauf les trois « standard » qui partagent
# la même et ne diffèrent que par deux réglages de xrdp.ini, posés au lancement.
image_de() { case "$1" in standard*) echo "$CONFORMITE_NOM-standard" ;; *) echo "$CONFORMITE_NOM-$1" ;; esac; }
reglages_de() { # nom → options « -e » du lancement
  case "$1" in
    # Configuration testée : `negotiate`, mais TLS ne démarre pas (clé illisible).
    standard) echo "-e XRDP_COUCHE=negotiate -e XRDP_NIVEAU=high" ;;
    # La sécurité RDP posée exprès, au même niveau de chiffrement.
    standard-rdp) echo "-e XRDP_COUCHE=rdp -e XRDP_NIVEAU=high" ;;
    # RC4 à 40 bits : celui-là doit être REFUSÉ, même avec le consentement.
    standard-faible) echo "-e XRDP_COUCHE=rdp -e XRDP_NIVEAU=low" ;;
  esac
}

demarrer() { # nom
  local nom="$CONFORMITE_NOM-$1" interne image cf reglages empreinte
  image="$(image_de "$1")"
  cf="conformite/Containerfile.${image#"$CONFORMITE_NOM"-}"
  reglages="$(reglages_de "$1")"
  interne="$(port_interne "$1")"
  # L'image porte l'empreinte du Containerfile qui l'a construite : sans elle,
  # une image déjà présente ne serait jamais reconstruite et un Containerfile
  # corrigé resterait lettre morte.
  empreinte="$(sha256sum "$cf" | cut -d' ' -f1)"
  if [ "$($MOTEUR image inspect -f '{{index .Config.Labels "avash.containerfile"}}' "$image" 2>/dev/null)" = "$empreinte" ]; then
    echo "  image $image déjà construite"
  else
    echo "  construction de $image (long la première fois)…"
    $MOTEUR build -q -t "$image" --label "avash.containerfile=$empreinte" -f "$cf" conformite >/dev/null
  fi
  $MOTEUR rm -f "$nom" >/dev/null 2>&1 || true
  # shellcheck disable=SC2086  # $reglages porte plusieurs options, à découper
  if [ -n "$CONFORMITE_RESEAU" ]; then
    $MOTEUR network inspect "$CONFORMITE_RESEAU" >/dev/null 2>&1 || $MOTEUR network create "$CONFORMITE_RESEAU" >/dev/null
    # shellcheck disable=SC2046 # découpage voulu : une liste d'options
    $MOTEUR run -d --name "$nom" $(options_de "$1") --network "$CONFORMITE_RESEAU" $reglages "$image" >/dev/null
    echo "  $nom écoute sur $(adresse "$1"):$interne (réseau $CONFORMITE_RESEAU)"
  else
    # shellcheck disable=SC2046 # découpage voulu : une liste d'options
    $MOTEUR run -d --name "$nom" $(options_de "$1") -p "$LIAISON:$(port_publie "$1"):$interne" $reglages "$image" >/dev/null
    echo "  $nom écoute sur $CONFORMITE_HOTE:$(port_publie "$1")"
  fi
  # Sous systemd, xrdp ne démarre qu'une fois le conteneur amorcé, alors que
  # le port publié, lui, accepte déjà : `attendre` verrait un serveur qui
  # n'en est pas encore un.
  if [ "$1" = "gnome" ]; then
    for _ in $(seq 1 30); do
      $MOTEUR exec "$nom" systemctl is-active --quiet xrdp 2>/dev/null && break
      sleep 1
    done
  fi
}

identifiant_conteneur() { # → identifiant du conteneur courant (repli sur le nom d'hôte)
  # L'identifiant du conteneur, pas son nom d'hôte : un exécuteur de CI peut
  # donner aux siens un nom d'hôte qui n'est pas leur identifiant, et ni
  # « network connect » ni « network disconnect » ne le connaissent ; l'échec,
  # avalé, laisserait l'attente pendre sur une adresse injoignable.
  # Le montage de /etc/hostname porte l'identifiant.
  local moi
  # Sous `set -euo pipefail`, grep sort non nul quand mountinfo ne porte pas
  # l'identifiant (runtime atypique) ou est illisible (code 2), et l'affectation
  # nue prendrait ce code : le `|| true` laisse jouer le repli hostname.
  moi=$(grep -o -m1 'containers/[0-9a-f]\{64\}' /proc/self/mountinfo 2>/dev/null | cut -d/ -f2 || true)
  [ -n "$moi" ] || moi="$(hostname)"
  printf '%s\n' "$moi"
}

raccorder() { # l'appelant est un conteneur : le raccorder au réseau des conteneurs de test
  [ -n "$CONFORMITE_RESEAU" ] && [ -f /.dockerenv ] || return 0
  local moi
  moi="$(identifiant_conteneur)"
  if $MOTEUR network inspect "$CONFORMITE_RESEAU" --format '{{range .Containers}}{{.Name}} {{end}}' 2>/dev/null | grep -q "$moi"; then
    return 0
  fi
  $MOTEUR network connect "$CONFORMITE_RESEAU" "$moi" >/dev/null 2>&1 \
    || echo "  ✗ raccordement de ce conteneur ($moi) au réseau $CONFORMITE_RESEAU impossible" >&2
}

attendre() { # hôte port
  # Deux secondes par essai : une adresse injoignable ne doit pas faire
  # attendre le délai de connexion TCP (des minutes) à chaque tour.
  for _ in $(seq 1 30); do
    timeout 2 bash -c "exec 3<>/dev/tcp/$1/$2" 2>/dev/null && return 0
    sleep 1
  done
  echo "  ✗ rien n'écoute sur $1:$2" >&2; return 1
}

cible() { # nom → « hôte port » que les contrôles doivent joindre
  if [ -n "$CONFORMITE_RESEAU" ]; then echo "$(adresse "$1") $(port_interne "$1")"; else echo "$CONFORMITE_HOTE $(port_publie "$1")"; fi
}

lancer() { # nom
  demarrer "$1"
  raccorder
  # shellcheck disable=SC2046
  attendre $(cible "$1")
}

case "${1:-status}" in
  up)
    quoi="${2:-xfce}"
    # Un argument inconnu (« xcfe », « tout ») ne démarrerait aucun conteneur et
    # rendrait pourtant un succès : on valide l'argument avant d'agir (même liste
    # que conformite.sh).
    case "$quoi" in
      xfce|gnome|ssh|standard|tous) ;;
      *) echo "usage : $0 up [xfce|gnome|ssh|standard|tous]" >&2; exit 2 ;;
    esac
    [ "$quoi" = "xfce"  ] || [ "$quoi" = "tous" ] && lancer xfce
    [ "$quoi" = "gnome" ] || [ "$quoi" = "tous" ] && lancer gnome
    [ "$quoi" = "ssh"   ] || [ "$quoi" = "tous" ] && lancer ssh
    if [ "$quoi" = "standard" ] || [ "$quoi" = "tous" ]; then
      for s in $STANDARDS; do lancer "$s"; done
    fi
    echo "✓ serveurs de conformité prêts (compte « essai », mot de passe « essai-mot-de-passe »)"
    ;;
  down)
    for n in xfce gnome ssh $STANDARDS; do $MOTEUR rm -f "$CONFORMITE_NOM-$n" >/dev/null 2>&1 || true; done
    if [ -n "$CONFORMITE_RESEAU" ]; then
      # On détache par le même identifiant que raccorder a utilisé pour rejoindre :
      # `$(hostname)` n'est pas l'identifiant du conteneur dans un job conteneurisé,
      # l'endpoint resterait attaché et `network rm` échouerait.
      [ -f /.dockerenv ] && $MOTEUR network disconnect "$CONFORMITE_RESEAU" "$(identifiant_conteneur)" >/dev/null 2>&1 || true
      $MOTEUR network rm "$CONFORMITE_RESEAU" >/dev/null 2>&1 || true
    fi
    echo "✓ serveurs de conformité arrêtés"
    ;;
  status)
    $MOTEUR ps --filter "name=$CONFORMITE_NOM" --format "  {{.Names}}\t{{.Status}}\t{{.Ports}}" 2>/dev/null || true
    ;;
  cible)
    case "${2:-}" in
      xfce|gnome|ssh|standard|standard-rdp|standard-faible) cible "$2" ;;
      *) echo "usage : $0 cible {xfce|gnome|ssh|standard|standard-rdp|standard-faible}" >&2; exit 2 ;;
    esac
    ;;
  animer)
    # La commande, à lancer depuis l'hôte, qui anime le bureau d'une session
    # ouverte : un terminal qui écrit l'heure deux fois par seconde. Le
    # premier bureau ouvert par xrdp est toujours l'écran :10. Rendue en une
    # ligne que `shlex` sait découper (voir conformite/rafraichissement.py).
    case "${2:-}" in
      xfce|gnome|standard|standard-rdp) echo "$MOTEUR exec -d -u essai $CONFORMITE_NOM-$2 env DISPLAY=:10 xterm -geometry 60x12+40+60 -e sh -c 'while :; do date +%T.%N; sleep 0.5; done'" ;;
      *) echo "usage : $0 animer {xfce|gnome|standard|standard-rdp}" >&2; exit 2 ;;
    esac
    ;;
  journal)
    # Les journaux de xrdp et de son gestionnaire de sessions : la conformité
    # y lit la raison pour laquelle le serveur s'en tient à l'ancienne sécurité
    # RDP, et qu'une session s'est réellement ouverte.
    case "${2:-}" in
      xfce|gnome|standard|standard-rdp|standard-faible)
        $MOTEUR exec "$CONFORMITE_NOM-$2" sh -c 'cat /var/log/xrdp.log; cat /var/log/xrdp-sesman.log 2>/dev/null || true' ;;
      *) echo "usage : $0 journal {xfce|gnome|standard|standard-rdp|standard-faible}" >&2; exit 2 ;;
    esac
    ;;
  *) echo "usage : $0 {up [xfce|gnome|ssh|standard|tous]|down|status|cible <nom>|animer <nom>|journal <nom>}" >&2; exit 2 ;;
esac
