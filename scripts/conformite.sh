#!/usr/bin/env bash
# Conformité contre de VRAIS serveurs (parc local en conteneur).
#
# Chacun de ces contrôles correspond à un défaut réellement rencontré, signalé
# par l'usage et non par les tests. Ils existent pour que ce ne soit plus le cas.
#
# RDP :
#   1. la connexion aboutit          — elle restait suspendue sans fin (autodetect)
#   2. l'image n'est pas cisaillée   — le décodage glissait d'une ligne à l'autre
#   3. le clavier annoncé est le bon — xrdp retombait sur du QWERTY
#   4. le bureau se rafraîchit       : il restait figé après un changement de taille (#213)
# SSH :
#   5. le repli clavier-interactif   — un compte de domaine ne pouvait pas se
#      connecter, faute de ce repli ; signalé depuis Windows, pas par les tests
#   6. SFTP de bout en bout        — dépôt, relecture à l'octet près, effacement
#
# Usage : scripts/conformite.sh [xfce|gnome|ssh|tous]
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

RDP="rdp-sidecar/target/release/avash-rdp"
COMPTE="essai"; MDP="essai-mot-de-passe"
DELAI=45
# Où joindre chaque serveur : parc-rdp.sh le sait (« cible <nom> » rend
# « hôte port »), qu'il publie sur la boucle locale du poste ou, sur GitLab,
# qu'il tourne sur un réseau Docker dédié auquel le job s'est raccordé. L'hôte
# est passé au mesureur de trames (Python) et aux deux exemples Rust par
# PARC_HOTE, qu'ils lisent eux-mêmes.
cible() { scripts/parc-rdp.sh cible "$1"; }
SORTIE="$(mktemp -d)"; trap 'rm -rf "$SORTIE"' EXIT
echecs=0
# Nombre de contrôles réellement joués : un verdict vert n'a de sens que si
# quelque chose a été éprouvé (voir la garde de non-vacuité en fin de script).
controles=0

vert()  { printf '  \033[32m✓\033[0m %s\n' "$1"; }
rouge() { printf '  \033[31m✗\033[0m %s\n' "$1"; echecs=$((echecs+1)); }

eprouver() { # nom
  controles=$((controles+1))
  local nom="$1" hote port img="$SORTIE/$1.png" journal="$SORTIE/$1.log"
  read -r hote port <<<"$(cible "$nom")"
  export PARC_HOTE="$hote"
  echo "▸ $nom ($hote:$port)"

  # 0. Sans `--sans-nla`, un serveur qui ne sait pas faire NLA doit faire
  # poser la question à l'interface (marqueur [AVASH_RDP_SANS_NLA]), jamais
  # remonter un code brut. Bogue du 2 décembre 2026 : un xrdp en
  # `security_layer=negotiate` retenait l'ancienne sécurité RDP, et la
  # question ne venait pas. Seul le bureau XFCE (xrdp) est concerné.
  if [ "$nom" = "xfce" ]; then
    local refus="$SORTIE/$nom-sans-option.log"
    printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
      --width 1024 --height 768 --shot "$SORTIE/$nom-refus.png" >"$refus" 2>&1 || true
    if grep -q "\[AVASH_RDP_SANS_NLA\]" "$refus"; then
      vert "sans option, la connexion sans NLA est proposée"
    else
      rouge "sans option, pas de proposition de connexion sans NLA (voir $refus)"
      sed -n '$p' "$refus" | sed 's/^/      /'
    fi
  fi

  # 1. La connexion aboutit, et on mesure en combien de temps.
  local t0 t1
  t0=$(date +%s%N)
  # Audit du 12 septembre 2026 (C-secrets-3) : le sidecar ne lit plus le mot
  # de passe en argument (visible dans /proc/<pid>/cmdline), seulement sur
  # l'entrée standard, première ligne.
  if printf '%s\n' "$MDP" | AVASH_RDP_TRACE=ironrdp_connector=debug timeout "$DELAI" "$RDP" \
       --host "$hote" --port "$port" -u "$COMPTE" --sans-nla \
       --width 1024 --height 768 --shot "$img" >"$journal" 2>&1; then
    t1=$(date +%s%N)
    vert "connexion aboutie en $(( (t1 - t0) / 1000000 )) ms"
  else
    rouge "connexion échouée ou expirée (voir $journal)"
    sed -n '$p' "$journal" | sed 's/^/      /'
    return
  fi

  # 2. L'image rendue n'est pas cisaillée.
  if python3 tests-parc/detecteur-cisaillement.py "$img" >"$SORTIE/$1.detect" 2>&1; then
    vert "image saine $(sed 's/.*décalage/(décalage/;s/ .*png//' "$SORTIE/$1.detect" | tr -d '\n'))"
  else
    rouge "image cisaillée"
    sed 's/^/      /' "$SORTIE/$1.detect"
  fi

  # 3. La disposition clavier annoncée est celle du poste, pas 0.
  # 4. Le trafic de trames : les zones modifiées doivent rester séparées.
  #
  # Le processus n'accumulait qu'une union englobante — deux poussières aux
  # coins opposés donnaient un plein écran, soit le double d'octets mesuré sur
  # le fil. Le contrôle ne fixe pas de seuil en octets, qui serait fragile : il
  # vérifie qu'une trame porte PLUSIEURS rectangles. Un retour à l'union
  # englobante donnerait exactement autant de rectangles que de trames.
  if python3 -c "import websockets" 2>/dev/null; then
    local mesure t_ r_ o_
    if mesure=$(python3 tests-parc/mesure-trames.py "$port" 12 2>/dev/null); then
      read -r t_ r_ o_ <<<"$mesure"
      if [ "$r_" -gt "$t_" ]; then
        vert "trames : $t_ pour $r_ rectangles, $(( o_ / 1000 )) Ko ($(( o_ / t_ / 1000 )) Ko/trame)"
      else
        rouge "chaque trame ne porte qu'un rectangle ($t_ trames, $r_ rectangles) : retour à l'union englobante ?"
      fi
    else
      rouge "mesure de trames impossible"
    fi
  else
    printf '  \033[33m~\033[0m %s\n' "trafic de trames (python-websockets absent)"
  fi

  # 5. Le bureau se rafraîchit, y compris après un changement de taille.
  #
  # Ticket #213 (3 décembre 2026) : sur un xrdp 0.9.21, l'écran restait figé
  # « sauf pour certains menus » dès que la fenêtre changeait de taille. Les
  # contrôles ci-dessus ne voient que la mire de connexion de xrdp : aucun
  # n'ouvrait de session, aucun ne regardait une seconde image. Celui-ci ouvre
  # le bureau, y fait écrire l'heure dans un terminal, redimensionne, et exige
  # que l'image reçue suive (voir tests-parc/rafraichissement.py).
  if python3 -c "import websockets" 2>/dev/null; then
    local rafr av_ de_ ap_ co_
    if rafr=$(CONFORMITE_MDP="$MDP" python3 tests-parc/rafraichissement.py "$port" \
                --animer "$(scripts/parc-rdp.sh animer "$nom")" 2>"$SORTIE/$nom.rafr"); then
      read -r av_ de_ ap_ co_ <<<"$rafr"
      vert "rafraîchissement : $av_ s animées, nouvelle taille en $de_ s, puis $ap_ s animées (bureau repeint à $co_)"
    else
      rouge "le bureau ne se rafraîchit pas"
      sed 's/^/      /' "$SORTIE/$nom.rafr"
    fi
  else
    printf '  \033[33m~\033[0m %s\n' "rafraîchissement (python-websockets absent)"
  fi

  # Viser la ligne « Send ConnectInitial » : c'est CELLE qu'on envoie. Les
  # capacités échangées ensuite contiennent d'autres champs du même nom, à zéro,
  # qui feraient conclure à tort.
  # Les traces ne vont plus sur stderr (elles portent le mot de passe en clair)
  # mais dans un fichier 0600 dont le processus n'annonce que le chemin.
  local trace annoncee
  trace=$(sed -n 's/.*traces actives, écrites dans \(.*\) (0600).*/\1/p' "$journal" | head -1)
  annoncee=$(grep "Send ConnectInitial" "${trace:-$journal}" 2>/dev/null | grep -oE "keyboard_layout: [0-9]+" | head -1 | cut -d' ' -f2)
  [ -n "$trace" ] && rm -f "$trace"
  # DISPOSITION_ATTENDUE : sur les chaînes d'intégration, la disposition du
  # « poste » est posée par XKB_DEFAULT_LAYOUT (fr → 1036) et l'on exige la
  # valeur exacte, pas seulement autre chose que 0 : c'est la preuve que la
  # disposition traverse jusqu'au ConnectInitial. Sans cette variable, on ne
  # sait pas ce que le poste devrait annoncer, seulement que ce n'est pas 0.
  if [ -z "$annoncee" ]; then
    rouge "disposition clavier introuvable dans la trace"
  elif [ "$annoncee" = "0" ]; then
    rouge "disposition clavier annoncée = 0 (le serveur retombera sur QWERTY)"
  elif [ -n "${DISPOSITION_ATTENDUE:-}" ] && [ "$annoncee" != "$DISPOSITION_ATTENDUE" ]; then
    rouge "disposition clavier annoncée : $annoncee, attendue : $DISPOSITION_ATTENDUE"
  else
    vert "disposition clavier annoncée : $annoncee"
  fi
}

eprouver_ssh() {
  controles=$((controles+1))
  local hote port
  read -r hote port <<<"$(cible ssh)"
  export PARC_HOTE="$hote"
  echo "▸ ssh ($hote:$port)"
  # Ce serveur REFUSE la méthode « password » : seul le repli peut aboutir.
  cargo run --locked -q -p avash --example ssh_conformite -- "$port" essai 'essai-mot-de-passe' \
    || echecs=$((echecs+1))
  # SFTP contre un VRAI OpenSSH : les tests d'intégration parlent à un serveur
  # monté en mémoire, c'est-à-dire à notre propre compréhension du protocole.
  cargo run --locked -q -p avash --example sftp_conformite -- "$port" essai 'essai-mot-de-passe' \
    || echecs=$((echecs+1))
}

quoi="${1:-xfce}"
# Trouvé par l'audit du 8 septembre 2026 : un argument inconnu (faute de frappe
# « xcfe », singulier « tout » au lieu de « tous », « ssh-only »…) ne déclenchait
# aucun contrôle, si bien qu'echecs restait à 0 et que le script imprimait « tout
# est vert », code 0, sans rien avoir éprouvé. On valide donc l'argument avant
# d'agir plutôt que de le laisser filer à travers les trois aiguillages.
case "$quoi" in
  xfce|gnome|ssh|tous) ;;
  *) echo "usage : $0 [xfce|gnome|ssh|tous]" >&2; exit 2 ;;
esac
[ "$quoi" = "xfce"  ] || [ "$quoi" = "tous" ] && eprouver xfce
[ "$quoi" = "gnome" ] || [ "$quoi" = "tous" ] && eprouver gnome
[ "$quoi" = "ssh"   ] || [ "$quoi" = "tous" ] && eprouver_ssh

echo
# Garde de non-vacuité : si aucun contrôle n'a été joué (aiguillage cassé par une
# régression future, malgré la validation de l'argument ci-dessus), ne pas rendre
# un verdict vert — un « tout est vert » qui n'a rien éprouvé est un faux positif.
if [ "$controles" -eq 0 ]; then
  printf '\033[1;31m✗ Conformité : aucun contrôle joué (aiguillage cassé ?).\033[0m\n' >&2
  exit 2
fi
if [ "$echecs" -eq 0 ]; then
  printf '\033[1;32m✓ Conformité : tout est vert.\033[0m\n'
else
  printf '\033[1;31m✗ Conformité : %d contrôle(s) en échec.\033[0m\n' "$echecs"; exit 1
fi
