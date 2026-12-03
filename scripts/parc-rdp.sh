#!/usr/bin/env bash
# Parc RDP local : de vrais serveurs xrdp, en conteneur, pour éprouver le
# rendu et les entrées contre autre chose que des simulacres.
#
# Les trois défauts RDP de la version 0.3.3 — image cisaillée, clavier en
# QWERTY, connexion suspendue — ont tous été trouvés contre de vraies machines
# et AUCUN n'aurait été vu par les tests d'alors. Ce parc existe pour que la
# prochaine fois, ce soit la machine qui le dise, pas l'utilisateur.
#
#   scripts/parc-rdp.sh up [xfce|gnome|ssh|standard|tous]   démarre
#   scripts/parc-rdp.sh down                   arrête et nettoie
#   scripts/parc-rdp.sh status                 état et ports
#   scripts/parc-rdp.sh cible <nom>            « hôte port » à joindre
#   scripts/parc-rdp.sh animer <nom>           commande qui anime le bureau
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# Nom et ports surchargeables : deux parcs peuvent ainsi tourner côte à côte
# sur un même poste (deux arbres de travail, deux essais en parallèle) sans
# s'arrêter ni se reconstruire l'un l'autre. Besoin né du ticket #213.
PARC_NOM="${PARC_NOM:-avash-parc}"
PORT_XFCE="${PARC_PORT_XFCE:-3390}"
PORT_GNOME="${PARC_PORT_GNOME:-3391}"
PORT_SSH="${PARC_PORT_SSH:-2222}"
# Les trois xrdp qui ne parlent que l'ancienne sécurité RDP (ticket #212), une
# même image réglée au lancement : voir tests-parc/Containerfile.standard.
PORT_STANDARD="${PARC_PORT_STANDARD:-3392}"
PORT_STANDARD_RDP="${PARC_PORT_STANDARD_RDP:-3393}"
PORT_STANDARD_FAIBLE="${PARC_PORT_STANDARD_FAIBLE:-3394}"
STANDARDS="standard standard-rdp standard-faible"
# podman en local, docker sur les serveurs d'intégration : on prend ce qui est là
# plutôt que d'imposer l'un des deux.
MOTEUR="${MOTEUR:-$(command -v podman >/dev/null 2>&1 && echo podman || echo docker)}"
# Où joindre le parc. Sur un poste, le démon est local et les conteneurs
# publient sur la boucle locale. Sur GitLab, le job tourne dans un conteneur
# et pilote le démon de l'hôte par son socket : les conteneurs publient sur
# l'adresse du pont Docker (172.17.0.1), que le job joint et qui n'est pas
# exposée sur le réseau — le premier passage réel attendait 127.0.0.1:3390
# et n'y trouvait rien. Une adresse IPv4 sert donc aussi de liaison ; un nom
# d'hôte (démon distant, docker-in-docker) impose de publier sur toutes les
# interfaces de ce démon. Les contrôles de conformite.sh lisent la même
# variable.
PARC_HOTE="${PARC_HOTE:-127.0.0.1}"
case "$PARC_HOTE" in
  *[!0-9.]*) LIAISON="0.0.0.0" ;;
  *) LIAISON="$PARC_HOTE" ;;
esac
# Mode réseau : PARC_RESEAU nomme un réseau Docker dédié. Les conteneurs du parc
# y tournent sans publier de port, et l'appelant, s'il est lui-même un
# conteneur (le job GitLab, qui pilote le démon de l'hôte par son socket), s'y
# raccorde pour les joindre par leur adresse sur ce réseau. Pourquoi pas
# publier sur le pont de l'hôte : depuis un conteneur, un port publié sur
# 172.17.0.1 ne répond pas — les règles de Docker ne traduisent pas le trafic
# qui vient du pont lui-même — vu en répétition. Et rien n'est exposé sur le
# réseau du poste. `cible <nom>` rend « hôte port » dans l'un ou l'autre mode :
# c'est ce que conformite.sh interroge.
PARC_RESEAU="${PARC_RESEAU:-}"

adresse() { # nom → adresse du conteneur sur PARC_RESEAU
  $MOTEUR inspect -f "{{(index .NetworkSettings.Networks \"$PARC_RESEAU\").IPAddress}}" "$PARC_NOM-$1"
}

# Options de lancement propres à un conteneur. Celui de GNOME fait tourner
# systemd en PID 1 (GNOME exige logind, voir tests-parc/Containerfile.gnome) :
# podman sait le faire seul (`--systemd=always` monte /run, /tmp et la
# hiérarchie de cgroups qu'il faut) ; docker demande qu'on les lui donne.
# PARC_OPTIONS_GNOME remplace le tout, pour un moteur ou un hôte qui en veut
# d'autres. La variante docker n'a pas pu être éprouvée sur le poste
# (3 décembre 2026, démon absent) : c'est la chaîne d'intégration qui la juge.
options_de() { # nom
  [ "$1" = "gnome" ] || return 0
  if [ -n "${PARC_OPTIONS_GNOME:-}" ]; then
    echo "$PARC_OPTIONS_GNOME"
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
image_de() { case "$1" in standard*) echo "$PARC_NOM-standard" ;; *) echo "$PARC_NOM-$1" ;; esac; }
reglages_de() { # nom → options « -e » du lancement
  case "$1" in
    # Le cas d'Adrien : `negotiate`, mais TLS ne démarre pas (clé illisible).
    standard) echo "-e XRDP_COUCHE=negotiate -e XRDP_NIVEAU=high" ;;
    # La sécurité RDP posée exprès, au même niveau de chiffrement.
    standard-rdp) echo "-e XRDP_COUCHE=rdp -e XRDP_NIVEAU=high" ;;
    # RC4 à 40 bits : celui-là doit être REFUSÉ, même avec le consentement.
    standard-faible) echo "-e XRDP_COUCHE=rdp -e XRDP_NIVEAU=low" ;;
  esac
}

demarrer() { # nom
  local nom="$PARC_NOM-$1" interne image cf reglages empreinte
  image="$(image_de "$1")"
  cf="tests-parc/Containerfile.${image#"$PARC_NOM"-}"
  reglages="$(reglages_de "$1")"
  interne="$(port_interne "$1")"
  # L'image porte l'empreinte du Containerfile qui l'a construite. Sans elle,
  # une image déjà là n'était jamais reconstruite : sur le poste comme sur
  # l'exécuteur GitLab, qui garde ses images, un Containerfile corrigé restait
  # lettre morte (ticket #213 : l'image GNOME du poste avait trois mois).
  empreinte="$(sha256sum "$cf" | cut -d' ' -f1)"
  if [ "$($MOTEUR image inspect -f '{{index .Config.Labels "avash.containerfile"}}' "$image" 2>/dev/null)" = "$empreinte" ]; then
    echo "  image $image déjà construite"
  else
    echo "  construction de $image (long la première fois)…"
    $MOTEUR build -q -t "$image" --label "avash.containerfile=$empreinte" -f "$cf" tests-parc >/dev/null
  fi
  $MOTEUR rm -f "$nom" >/dev/null 2>&1 || true
  # shellcheck disable=SC2086  # $reglages porte plusieurs options, à découper
  if [ -n "$PARC_RESEAU" ]; then
    $MOTEUR network inspect "$PARC_RESEAU" >/dev/null 2>&1 || $MOTEUR network create "$PARC_RESEAU" >/dev/null
    # shellcheck disable=SC2046 # découpage voulu : une liste d'options
    $MOTEUR run -d --name "$nom" $(options_de "$1") --network "$PARC_RESEAU" $reglages "$image" >/dev/null
    echo "  $nom écoute sur $(adresse "$1"):$interne (réseau $PARC_RESEAU)"
  else
    # shellcheck disable=SC2046 # découpage voulu : une liste d'options
    $MOTEUR run -d --name "$nom" $(options_de "$1") -p "$LIAISON:$(port_publie "$1"):$interne" $reglages "$image" >/dev/null
    echo "  $nom écoute sur $PARC_HOTE:$(port_publie "$1")"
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
  # L'identifiant du conteneur, pas son nom d'hôte : l'exécuteur GitLab donne
  # aux siens un nom d'hôte qui n'est pas leur identifiant, et ni « network
  # connect » ni « network disconnect » ne le connaissent — l'échec, avalé,
  # laissait l'attente pendre une heure sur une adresse injoignable (job 31269).
  # Le montage de /etc/hostname porte l'identifiant.
  local moi
  # Trouvé par l'audit du 8 septembre 2026 : sous `set -euo pipefail`, grep sort
  # non nul quand mountinfo ne porte pas l'identifiant (runtime/data-root
  # atypique) ou est illisible (code 2), et l'affectation nue prend ce code —
  # errexit tuait le script AVANT le repli, arrêt muet code 1. Le `|| true`
  # rend la main pour que le repli hostname joue.
  moi=$(grep -o -m1 'containers/[0-9a-f]\{64\}' /proc/self/mountinfo 2>/dev/null | cut -d/ -f2 || true)
  [ -n "$moi" ] || moi="$(hostname)"
  printf '%s\n' "$moi"
}

raccorder() { # l'appelant est un conteneur : le raccorder au réseau du parc
  [ -n "$PARC_RESEAU" ] && [ -f /.dockerenv ] || return 0
  local moi
  moi="$(identifiant_conteneur)"
  if $MOTEUR network inspect "$PARC_RESEAU" --format '{{range .Containers}}{{.Name}} {{end}}' 2>/dev/null | grep -q "$moi"; then
    return 0
  fi
  $MOTEUR network connect "$PARC_RESEAU" "$moi" >/dev/null 2>&1 \
    || echo "  ✗ raccordement de ce conteneur ($moi) au réseau $PARC_RESEAU impossible" >&2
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
  if [ -n "$PARC_RESEAU" ]; then echo "$(adresse "$1") $(port_interne "$1")"; else echo "$PARC_HOTE $(port_publie "$1")"; fi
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
    # Trouvé par l'audit du 8 septembre 2026 : un argument inconnu (« xcfe »,
    # singulier « tout ») ne démarrait aucun conteneur et le script imprimait
    # quand même « parc prêt », code 0 ; conformite.sh trouvait alors le vide.
    # On valide l'argument avant d'agir (même liste que conformite.sh).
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
    echo "✓ parc prêt (compte « essai », mot de passe « essai-mot-de-passe »)"
    ;;
  down)
    for n in xfce gnome ssh $STANDARDS; do $MOTEUR rm -f "$PARC_NOM-$n" >/dev/null 2>&1 || true; done
    if [ -n "$PARC_RESEAU" ]; then
      # Trouvé par l'audit du 8 septembre 2026 : `down` détachait par `$(hostname)`
      # alors que raccorder documente que ce n'est pas l'identifiant du conteneur
      # sur l'exécuteur GitLab — le disconnect échouait (avalé), l'endpoint du job
      # restait attaché, et `network rm avash-parc` échouait à son tour (« has
      # active endpoints »), si bien que le réseau fuyait après chaque pipeline.
      # On détache par le même identifiant que raccorder a utilisé pour rejoindre.
      [ -f /.dockerenv ] && $MOTEUR network disconnect "$PARC_RESEAU" "$(identifiant_conteneur)" >/dev/null 2>&1 || true
      $MOTEUR network rm "$PARC_RESEAU" >/dev/null 2>&1 || true
    fi
    echo "✓ parc arrêté"
    ;;
  status)
    $MOTEUR ps --filter "name=$PARC_NOM" --format "  {{.Names}}\t{{.Status}}\t{{.Ports}}" 2>/dev/null || true
    ;;
  cible)
    case "${2:-}" in
      xfce|gnome|ssh|standard|standard-rdp|standard-faible) cible "$2" ;;
      *) echo "usage : $0 cible {xfce|gnome|ssh|standard|standard-rdp|standard-faible}" >&2; exit 2 ;;
    esac
    ;;
  animer)
    # La commande, à lancer depuis le poste, qui anime le bureau d'une session
    # ouverte : un terminal qui écrit l'heure deux fois par seconde. Le
    # premier bureau ouvert par xrdp est toujours l'écran :10. Rendue en une
    # ligne que `shlex` sait découper (voir tests-parc/rafraichissement.py).
    case "${2:-}" in
      xfce|gnome|standard|standard-rdp) echo "$MOTEUR exec -d -u essai $PARC_NOM-$2 env DISPLAY=:10 xterm -geometry 60x12+40+60 -e sh -c 'while :; do date +%T.%N; sleep 0.5; done'" ;;
      *) echo "usage : $0 animer {xfce|gnome|standard|standard-rdp}" >&2; exit 2 ;;
    esac
    ;;
  journal)
    # Les journaux de xrdp et de son gestionnaire de sessions : la conformité
    # y lit la raison pour laquelle le serveur s'en tient à l'ancienne sécurité
    # RDP, et qu'une session s'est réellement ouverte.
    case "${2:-}" in
      xfce|gnome|standard|standard-rdp|standard-faible)
        $MOTEUR exec "$PARC_NOM-$2" sh -c 'cat /var/log/xrdp.log; cat /var/log/xrdp-sesman.log 2>/dev/null || true' ;;
      *) echo "usage : $0 journal {xfce|gnome|standard|standard-rdp|standard-faible}" >&2; exit 2 ;;
    esac
    ;;
  *) echo "usage : $0 {up [xfce|gnome|ssh|standard|tous]|down|status|cible <nom>|animer <nom>|journal <nom>}" >&2; exit 2 ;;
esac
