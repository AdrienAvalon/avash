#!/usr/bin/env bash
# Conformité SSH contre de vrais serveurs, un par conteneur : OpenSSH de
# plusieurs âges et distributions, et Dropbear.
#
#   scripts/conformite-sshd.sh          démarre, éprouve, arrête
#   scripts/conformite-sshd.sh up       démarre et rend la liste des serveurs
#   scripts/conformite-sshd.sh down     arrête et efface l'espace réseau
#
# Les essais en mémoire parlent à notre propre serveur, donc à notre propre
# compréhension du protocole : une copie directe qu'aucun vrai sshd n'acceptait
# y passait. Ici, chaque serveur est celui d'une distribution, et le client
# `ssh` du poste sert d'arbitre pour relire ce qu'Avash a écrit.
#
# Tous vivent dans un espace réseau à eux (`ip netns`, par sudo), chacun à son
# adresse et au port 22 : la source d'une copie directe joint sa cible à la même
# adresse que le poste, et rien n'écoute sur le réseau de la machine.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

ESPACE=avash-sshd
MOTEUR="${MOTEUR:-podman}"
# nom | image de base | serveur | adresse
SERVEURS="
debian13|docker.io/library/debian:13-slim|openssh|10.77.0.11
ubuntu2204|docker.io/library/ubuntu:22.04|openssh|10.77.0.12
rocky8|docker.io/rockylinux/rockylinux:8|openssh|10.77.0.13
alpine|docker.io/library/alpine:3.23|openssh|10.77.0.14
dropbear|docker.io/library/alpine:3.23|dropbear|10.77.0.15
"
ETAT="${CONFORMITE_SSHD_ETAT:-${TMPDIR:-/tmp}/avash-conformite-sshd}"

lignes() { printf '%s\n' "$SERVEURS" | sed '/^$/d'; }
# Dans l'espace réseau, sous le compte de l'appelant. Seules ces variables
# passent, par leur nom : la ligne de commande se lit dans `ps` et sudo la
# journalise, un jeton de l'environnement n'a rien à y faire.
TRANSMISES="PATH HOME USER LANG TMPDIR XDG_RUNTIME_DIR CARGO_HOME RUSTUP_HOME CARGO_TERM_COLOR
  SSH_AUTH_SOCK CONTAINERS_CONF_OVERRIDE CONFORMITE_SSHD_SERVEURS CONFORMITE_SSHD_CLE"
dedans() {
  local v environnement=()
  for v in $TRANSMISES; do
    [ -z "${!v:-}" ] || environnement+=("$v=${!v}")
  done
  sudo ip netns exec "$ESPACE" sudo -u "$(id -un)" env -i "${environnement[@]}" "$@"
}

arreter() {
  while IFS='|' read -r nom _; do
    "$MOTEUR" rm -f -t 1 "avash-sshd-$nom" >/dev/null 2>&1 || true
  done < <(lignes)
  sudo ip netns del "$ESPACE" 2>/dev/null || true
}

demarrer() {
  command -v "$MOTEUR" >/dev/null || { echo "$MOTEUR absent" >&2; exit 1; }
  arreter
  mkdir -p "$ETAT"; chmod 700 "$ETAT"
  rm -f "$ETAT/cle" "$ETAT/cle.pub"
  ssh-keygen -q -t ed25519 -N '' -C essai -f "$ETAT/cle"
  sudo ip netns add "$ESPACE"
  sudo ip -n "$ESPACE" link set lo up
  # Le port 22, sans privilège, dans ce seul espace.
  sudo ip netns exec "$ESPACE" sysctl -qw net.ipv4.ip_unprivileged_port_start=0
  # `interne-<nom>` ne se résout que dans les conteneurs : un hôte joint par
  # rebond sous ce nom ne peut pas l'avoir été en direct.
  local internes=()
  while IFS='|' read -r nom _ _ adresse; do
    internes+=(--add-host "interne-$nom:$adresse")
  done < <(lignes)
  while IFS='|' read -r nom base serveur adresse; do
    sudo ip -n "$ESPACE" addr add "$adresse/32" dev lo
    # shellcheck disable=SC2086  # plusieurs options possibles, à découper
    "$MOTEUR" build -q --build-arg "BASE=$base" --build-arg "SERVEUR=$serveur" ${CONFORMITE_SSHD_BUILD:-} \
      -t "localhost/avash-sshd-$nom" -f conformite/Containerfile.sshd conformite >/dev/null
    dedans "$MOTEUR" run -d --name "avash-sshd-$nom" --network host "${internes[@]}" \
      -e "ADRESSE=$adresse" -e "CLE_AUTORISEE=$(cat "$ETAT/cle.pub")" "localhost/avash-sshd-$nom" >/dev/null
  done < <(lignes)
  while IFS='|' read -r nom _ _ adresse; do
    for essai in $(seq 1 30); do
      version="$(dedans ssh -F /dev/null -i "$ETAT/cle" -o BatchMode=yes -o ConnectTimeout=2 -o LogLevel=ERROR \
        -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "essai@$adresse" 'ssh -V 2>&1 | head -1' </dev/null 2>/dev/null)" && break
      [ "$essai" -lt 30 ] || { echo "✗ $nom ne répond pas ; son journal :" >&2; "$MOTEUR" logs "avash-sshd-$nom" >&2; exit 1; }
      sleep 1
    done
    echo "  $nom ($adresse) : $version"
  done < <(lignes)
}

case "${1:-tout}" in
  up) demarrer ;;
  down) arreter ;;
  tout)
    # La copie directe prête l'agent du poste : un agent neuf, avec la seule clé
    # d'essai, jamais celui de qui lance le script. Oublié avant le `trap`, qui
    # arrêterait sinon l'agent de l'appelant quand le démarrage échoue.
    unset SSH_AGENT_PID SSH_AUTH_SOCK
    trap 'arreter; [ -z "${SSH_AGENT_PID:-}" ] || ssh-agent -k >/dev/null' EXIT
    demarrer
    eval "$(ssh-agent -s)" >/dev/null
    ssh-add -q "$ETAT/cle"
    CONFORMITE_SSHD_SERVEURS="$(lignes | cut -d'|' -f1,4 | paste -sd' ')"
    export CONFORMITE_SSHD_SERVEURS CONFORMITE_SSHD_CLE="$ETAT/cle"
    cargo test --locked -p avash-ui --lib --no-run
    dedans "$(command -v cargo)" test --locked -p avash-ui --lib -- --ignored --nocapture --test-threads=1 conformite_sshd | tee "$ETAT/essais.log"
    # Un filtre qui ne désigne plus rien rend 0 lui aussi.
    grep -q '^test result: ok\. 2 passed' "$ETAT/essais.log" || { echo "✗ deux essais attendus" >&2; exit 1; }
    ;;
  *) echo "usage : $0 [up|down]" >&2; exit 2 ;;
esac
