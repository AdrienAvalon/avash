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
#   + sécurité RDP standard (ticket #212) : refusée par défaut avec une
#     explication, parlée sur consentement contre un xrdp qui ne sait rien
#     d'autre, jamais contre un serveur qui sait faire TLS, RC4 à 40 bits
#     refusé même avec le consentement, clés renouvelées sans rupture
# SSH :
#   5. le repli clavier-interactif   — un compte de domaine ne pouvait pas se
#      connecter, faute de ce repli ; signalé depuis Windows, pas par les tests
#   6. SFTP de bout en bout        — dépôt, relecture à l'octet près, effacement
#
# Usage : scripts/conformite.sh [xfce|gnome|ssh|standard|tous]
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
    # 0 bis. Ce xrdp sait faire TLS : le consentement à la sécurité RDP
    # standard (ticket #212) ne doit RIEN y changer. Seul, il laisse la
    # question « sans NLA » ; joint à `--sans-nla`, la session se monte en
    # TLS et ne s'annonce pas en RC4. C'est le garde-fou contre
    # l'abaissement d'un serveur capable de mieux.
    local abaisse="$SORTIE/$nom-jamais-abaisse.log"
    printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
      --securite-rdp-standard --width 1024 --height 768 --shot "$SORTIE/$nom-abaisse.png" >"$abaisse" 2>&1 || true
    if grep -q "\[AVASH_RDP_SANS_NLA\]" "$abaisse" && ! grep -q "sécurité RDP standard : session" "$abaisse"; then
      vert "consentement RC4 seul : le serveur capable de TLS n'est pas abaissé"
    else
      rouge "consentement RC4 seul : le serveur capable de TLS a été abaissé, ou la question NLA a disparu (voir $abaisse)"
      sed -n '$p' "$abaisse" | sed 's/^/      /'
    fi
    if printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
         --securite-rdp-standard --sans-nla --width 1024 --height 768 --shot "$SORTIE/$nom-abaisse.png" >"$abaisse" 2>&1 \
       && ! grep -q "sécurité RDP standard : session" "$abaisse"; then
      vert "consentement RC4 et sans NLA : la session reste en TLS"
    else
      rouge "consentement RC4 et sans NLA : la session n'est pas restée en TLS (voir $abaisse)"
      sed -n '$p' "$abaisse" | sed 's/^/      /'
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
  #
  # `--a-la-mire` : une première demande de taille part avant le mot de passe.
  # Suite du même ticket : l'interface en envoyait une d'elle-même 130 ms après
  # la connexion quand un onglet SSH était actif, donc à la mire, où xrdp
  # repeint sans attendre la fin de la renégociation. La 0.18.3 y fermait la
  # session (« réactivation : unexpected server message »).
  if python3 -c "import websockets" 2>/dev/null; then
    local rafr av_ de_ ap_ co_
    if rafr=$(CONFORMITE_MDP="$MDP" python3 tests-parc/rafraichissement.py "$port" --a-la-mire \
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

# Sécurité RDP standard (ticket #212), contre trois xrdp qui ne parlent
# qu'elle. Signalé par Adrien le 2 décembre 2026 depuis Windows 11 : « Ce
# serveur n'accepte que l'ancienne sécurité RDP », sans issue, contre un
# serveur qu'il ne peut pas reconfigurer.
#   standard         le sien : `negotiate`, mais TLS ne démarre pas
#   standard-rdp     `security_layer=rdp` posé exprès
#   standard-faible  RC4 à 40 bits : refusé même avec le consentement
eprouver_standard() { # nom
  controles=$((controles+1))
  local nom="$1" hote port img="$SORTIE/$1.png" journal="$SORTIE/$1.log" refus="$SORTIE/$1-refus.log"
  read -r hote port <<<"$(cible "$nom")"
  export PARC_HOTE="$hote"
  # Fichier de confiance à part : la clé RSA du conteneur change à chaque
  # reconstruction de l'image, et l'épinglage se vérifie mieux à blanc.
  export AVASH_HOME="$SORTIE/confiance-$nom"
  mkdir -p "$AVASH_HOME"
  local confiance="$AVASH_HOME/.config/avash/rdp_known_hosts"
  echo "▸ $nom ($hote:$port)"

  # a. Par défaut, refus : le marqueur que l'interface reconnaît, l'explication
  # et le vrai remède. Avec `--sans-nla` seul aussi : aucun consentement n'en
  # vaut un autre, et rien ne doit s'être connecté.
  # Et avec `--securite-rdp-standard` seul : un accord qui ne porte sur aucune
  # clé montrée n'autorise aucun premier contact (relecture du 3 décembre
  # 2026, N5).
  local options attendu cle_srv
  for options in "" "--sans-nla" "--securite-rdp-standard"; do
    # shellcheck disable=SC2086  # $options est vide ou porte une option
    printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" $options \
      --width 1024 --height 768 --shot "$SORTIE/$nom-refus.png" >"$refus" 2>&1 || true
    # La clé du serveur est lue avant la question (taille, empreinte) ; un
    # serveur à 40 bits, lui, est refusé là, sans question du tout.
    if [ "$nom" = "standard-faible" ]; then
      attendu="RC4 à 40 bits"
    else
      attendu="\[AVASH_RDP_SECURITE_STANDARD\] cle=2048 empreinte=rsa:[0-9a-f]\{64\} .*adduser xrdp ssl-cert"
    fi
    if grep -q "$attendu" "$refus" \
       && ! grep -q "^connecté" "$refus" && [ ! -e "$confiance" ]; then
      vert "sans accord sur une clé${options:+ ($options seul)}, refus expliqué et rien n'est épinglé"
    else
      rouge "sans accord sur une clé${options:+ ($options seul)}, pas le refus attendu (voir $refus)"
      sed -n '$p' "$refus" | cut -c1-300 | sed 's/^/      /'
    fi
  done

  # b. Le conteneur « standard » est bien dans le cas d'Adrien : xrdp le dit
  # lui-même dans son journal. Sans cela on éprouverait autre chose.
  if [ "$nom" = "standard" ]; then
    # Dans un fichier, pas dans un tube : `grep -q` sort au premier résultat,
    # et sous pipefail le tube rompu faisait passer un journal qui dit bien
    # ce qu'on y cherche pour un échec (vu le 3 décembre 2026).
    scripts/parc-rdp.sh journal "$nom" >"$SORTIE/$nom-serveur.log" 2>/dev/null || true
    if grep -q "Cannot read private key file /etc/xrdp/key.pem: Permission denied" "$SORTIE/$nom-serveur.log"; then
      vert "le serveur est en « negotiate » et ne peut pas lire sa clé privée (cas signalé)"
    else
      rouge "le journal de xrdp ne dit pas que la clé privée est illisible : le conteneur n'est plus le cas signalé"
    fi
  fi

  # c. RC4 à 40 bits : refusé même avec le consentement, et le message le dit.
  if [ "$nom" = "standard-faible" ]; then
    printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
      --securite-rdp-standard --width 1024 --height 768 --shot "$img" >"$journal" 2>&1 || true
    if grep -q "RC4 à 40 bits" "$journal" && grep -q "crypt_level=high" "$journal" \
       && ! grep -q "^connecté" "$journal" && [ ! -e "$img" ] && [ ! -e "$confiance" ]; then
      vert "avec consentement, RC4 à 40 bits refusé et le réglage à changer est nommé"
    else
      rouge "avec consentement, RC4 à 40 bits n'a pas été refusé comme attendu (voir $journal)"
      sed -n '$p' "$journal" | cut -c1-300 | sed 's/^/      /'
    fi
    unset AVASH_HOME
    return
  fi

  # d. Avec le consentement, donné sur la clé que le refus a montrée, la
  # connexion aboutit et la session s'annonce pour ce qu'elle est.
  cle_srv="$(grep -o 'empreinte=rsa:[0-9a-f]\{64\}' "$refus" | head -1 | cut -d= -f2)"
  local t0 t1
  t0=$(date +%s%N)
  if printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
       --securite-rdp-standard --cle-rdp-standard "$cle_srv" \
       --width 1024 --height 768 --shot "$img" >"$journal" 2>&1 \
     && grep -q "sécurité RDP standard : session chiffrée en RC4" "$journal"; then
    t1=$(date +%s%N)
    vert "avec consentement, connexion aboutie en $(( (t1 - t0) / 1000000 )) ms (RC4 128 bits)"
  else
    rouge "avec consentement, connexion échouée ou expirée (voir $journal)"
    sed -n '$p' "$journal" | cut -c1-300 | sed 's/^/      /'
    unset AVASH_HOME
    return
  fi

  # e. L'image rendue est saine : tout l'écran a traversé le déchiffrement.
  if python3 tests-parc/detecteur-cisaillement.py "$img" >"$SORTIE/$nom.detect" 2>&1; then
    vert "image saine $(sed 's/.*décalage/(décalage/;s/ .*png//' "$SORTIE/$nom.detect" | tr -d '\n'))"
  else
    rouge "image cisaillée ou illisible"
    sed 's/^/      /' "$SORTIE/$nom.detect"
  fi

  # f. La clé RSA du serveur est épinglée au premier contact, sous « rsa: »,
  # reconnue ensuite, et une clé différente est refusée sans rien réécrire,
  # que l'accord soit donné à l'instant ou mémorisé. C'est le seul obstacle
  # à un imposteur arrivé après la première connexion.
  local zeros=0000000000000000000000000000000000000000000000000000000000000000
  if [ "$(grep -c "^$hote:$port rsa:" "$confiance" 2>/dev/null)" = "1" ]; then
    local epingle faux accord ok=1
    epingle="$(cat "$confiance")"
    faux="$hote:$port rsa:$zeros"
    for accord in --securite-rdp-standard --securite-rdp-standard-memorisee; do
      printf '%s\n' "$faux" >"$confiance"
      printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
        "$accord" --width 1024 --height 768 --shot "$SORTIE/$nom-imposteur.png" >"$refus" 2>&1 || true
      grep -q "La clé RSA de $hote:$port a changé" "$refus" && ! grep -q "^connecté" "$refus" \
        && [ "$(cat "$confiance")" = "$faux" ] || ok=0
    done
    if [ "$ok" = 1 ]; then
      vert "clé du serveur épinglée sous « rsa: » ; une clé différente est refusée"
    else
      rouge "une clé de serveur différente n'a pas été refusée (voir $refus)"
    fi

    # f bis. Relecture adverse du 3 décembre 2026 (I1). Le même serveur, mais
    # qu'Avash connaîtrait en TLS (empreinte de certificat, sans préfixe) :
    # c'est la signature d'un abaissement par interception. Refus d'emblée,
    # sans marqueur (aucune question à l'interface), accord ou non.
    faux="$hote:$port $zeros"
    ok=1
    for accord in "" --securite-rdp-standard --securite-rdp-standard-memorisee; do
      printf '%s\n' "$faux" >"$confiance"
      # shellcheck disable=SC2086  # $accord est vide ou porte une option
      printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
        $accord --width 1024 --height 768 --shot "$SORTIE/$nom-abaisse.png" >"$refus" 2>&1 || true
      grep -q "avec un certificat TLS" "$refus" && grep -q "ne proposera pas de continuer" "$refus" \
        && ! grep -q "\[AVASH_RDP_" "$refus" && ! grep -q "^connecté" "$refus" \
        && [ "$(cat "$confiance")" = "$faux" ] || ok=0
    done
    if [ "$ok" = 1 ]; then
      vert "hôte connu en TLS qui se dit « standard » : refusé sans question, accord ou non"
    else
      rouge "un hôte connu en TLS a reçu la question ou la connexion en RC4 (voir $refus)"
      sed -n '$p' "$refus" | cut -c1-300 | sed 's/^/      /'
    fi

    # f ter. Un accord mémorisé ne vaut que sous l'épingle RSA : sans elle, la
    # question est reposée et rien n'est épinglé ; avec elle, la connexion se
    # fait sans question.
    rm -f "$confiance"
    printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
      --securite-rdp-standard-memorisee --width 1024 --height 768 --shot "$SORTIE/$nom-memorise.png" >"$refus" 2>&1 || true
    printf '%s\n' "$epingle" >"$confiance.attendu"
    if grep -q "\[AVASH_RDP_SECURITE_STANDARD\]" "$refus" && ! grep -q "^connecté" "$refus" && [ ! -e "$confiance" ] \
       && printf '%s\n' "$epingle" >"$confiance" \
       && printf '%s\n' "$MDP" | timeout "$DELAI" "$RDP" --host "$hote" --port "$port" -u "$COMPTE" \
            --securite-rdp-standard-memorisee --width 1024 --height 768 --shot "$SORTIE/$nom-memorise.png" >"$refus" 2>&1 \
       && grep -q "sécurité RDP standard : session chiffrée en RC4" "$refus" \
       && cmp -s "$confiance" "$confiance.attendu"; then
      vert "accord mémorisé : redemandé sans épingle RSA, honoré avec elle"
    else
      rouge "l'accord mémorisé n'est pas lié à l'épingle RSA (voir $refus)"
      sed -n '$p' "$refus" | cut -c1-300 | sed 's/^/      /'
    fi
    printf '%s\n' "$epingle" >"$confiance"
  else
    rouge "la clé du serveur n'a pas été épinglée sous « rsa: » dans $confiance"
  fi

  # g. Trafic de trames et renouvellement des clés : le conteneur du cas
  # signalé suffit, l'autre ne diffère que par la négociation.
  if [ "$nom" = "standard" ]; then
    if python3 -c "import websockets" 2>/dev/null; then
      local mesure t_ r_ o_
      if mesure=$(python3 tests-parc/mesure-trames.py "$port" 12 --securite-rdp-standard 2>/dev/null); then
        read -r t_ r_ o_ <<<"$mesure"
        vert "trames : $t_ pour $r_ rectangles, $(( o_ / 1000 )) Ko"
      else
        rouge "mesure de trames impossible"
      fi
      # Une vraie session : le mot de passe tapé à l'écran d'accueil arrive
      # intact, xrdp ouvre la session et son serveur de canaux, le bureau se
      # dessine. Le journal du serveur fait foi, pas notre seul décompte.
      # Compté avant et après : une session ouverte (premier passage) ou
      # rejointe (passages suivants sur le même conteneur) ajoute une ligne.
      local sessions='Session started successfully for user essai|reconnected session: username essai' avant apres
      scripts/parc-rdp.sh journal "$nom" >"$SORTIE/$nom-serveur.log" 2>/dev/null || true
      avant=$(grep -cE "$sessions" "$SORTIE/$nom-serveur.log" || true)
      mesure=$(python3 tests-parc/ouverture-session.py "$port" 2>"$SORTIE/$nom-session.log") || mesure=""
      scripts/parc-rdp.sh journal "$nom" >"$SORTIE/$nom-serveur.log" 2>/dev/null || true
      apres=$(grep -cE "$sessions" "$SORTIE/$nom-serveur.log" || true)
      if [ -n "$mesure" ] && [ "$apres" -gt "$avant" ]; then
        vert "session ouverte à travers RC4, bureau dessiné ($mesure)"
      else
        rouge "la session ne s'est pas ouverte à travers RC4"
        sed 's/^/      /' "$SORTIE/$nom-session.log" | tail -5
      fi
      # Les deux sens changent de clé tous les 4096 paquets (MS-RDPBCGR
      # §5.3.7.1) : la session doit y survivre, ce qu'aucune capture ne montre.
      if mesure=$(python3 tests-parc/renouvellement-cles.py "$port" 120 2>"$SORTIE/$nom-cles.log"); then
        vert "clés RC4 renouvelées dans les deux sens, la session continue ($mesure)"
      else
        rouge "la session n'a pas survécu au renouvellement des clés RC4"
        sed 's/^/      /' "$SORTIE/$nom-cles.log" | tail -5
      fi
      # Le bureau se rafraîchit, y compris après un changement de taille
      # (ticket #213). Le serveur signalé cumule les deux : xrdp 0.9.21 et
      # sécurité standard. Le Deactivate All court et la renégociation des
      # capacités traversent ici le déchiffrement RC4 ; le build annoncé est
      # celui de la connexion ordinaire, sans quoi xrdp ne renégocierait pas.
      # Maison jetable dans le contrôle : l'accord porte sur la clé lue plus
      # haut, comme au premier contact.
      local rafr av_ de_ ap_ co_
      if rafr=$(CONFORMITE_MDP="$MDP" python3 tests-parc/rafraichissement.py "$port" \
                  --acces "--securite-rdp-standard --cle-rdp-standard $cle_srv" \
                  --animer "$(scripts/parc-rdp.sh animer "$nom")" 2>"$SORTIE/$nom.rafr"); then
        read -r av_ de_ ap_ co_ <<<"$rafr"
        vert "rafraîchissement à travers RC4 : $av_ s animées, nouvelle taille en $de_ s, puis $ap_ s animées (bureau repeint à $co_)"
      else
        rouge "le bureau ne se rafraîchit pas à travers RC4"
        sed 's/^/      /' "$SORTIE/$nom.rafr"
      fi
    else
      printf '  \033[33m~\033[0m %s\n' "trames, session, renouvellement des clés et rafraîchissement (python-websockets absent)"
    fi
  fi
  unset AVASH_HOME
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
  xfce|gnome|ssh|standard|tous) ;;
  *) echo "usage : $0 [xfce|gnome|ssh|standard|tous]" >&2; exit 2 ;;
esac
[ "$quoi" = "xfce"  ] || [ "$quoi" = "tous" ] && eprouver xfce
[ "$quoi" = "gnome" ] || [ "$quoi" = "tous" ] && eprouver gnome
[ "$quoi" = "ssh"   ] || [ "$quoi" = "tous" ] && eprouver_ssh
if [ "$quoi" = "standard" ] || [ "$quoi" = "tous" ]; then
  eprouver_standard standard
  eprouver_standard standard-rdp
  eprouver_standard standard-faible
fi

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
