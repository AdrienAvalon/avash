# Serveurs de conformité RDP et SSH en conteneurs

Des serveurs xrdp et un sshd en conteneur, pour éprouver le rendu, les entrées
et l'authentification contre de vraies implémentations plutôt que contre un
simulacre.

## Pourquoi

Les tests unitaires vérifient nos fonctions, la suite bout en bout vérifie
l'interface ; entre les deux se trouve le dialogue avec un serveur RDP ou SSH.
Certains défauts n'existent qu'à cet endroit :

| Défaut | Pourquoi seuls les tests unitaires ne le voient pas |
|---|---|
| image cisaillée en diagonale sur xrdp | il faut regarder une image rendue |
| clavier interprété en QWERTY | il faut envoyer une touche à un vrai serveur |
| connexion suspendue sans fin | il faut mener une séquence complète |
| SSH : authentification menée par PAM (`keyboard-interactive` seul) | il faut la conversation PAM d'un vrai sshd |

## Usage

    scripts/conformite-rdp.sh up tous        # XFCE (3390), GNOME (3391), sshd (2222), standard (3392 à 3394)
    scripts/conformite.sh tous         # tous les contrôles
    scripts/conformite-rdp.sh down           # nettoie
    scripts/conformite-sshd.sh               # SSH : cinq vrais serveurs, démarrés, éprouvés, arrêtés

`conformite-sshd.sh` donne à ses serveurs un espace réseau à eux (`ip netns`,
par sudo) : chacun y a son adresse et son port 22, et rien n'écoute sur la
machine. `CONFORMITE_SSHD_BUILD` passe des options à `podman build`.

Sur une machine de développement, les serveurs publient leurs ports sur `CONFORMITE_HOTE` (`127.0.0.1` par
défaut ; une autre adresse IPv4 sert aussi de liaison, un nom d'hôte fait
publier sur toutes les interfaces du démon). Quand les scripts tournent
eux-mêmes dans un conteneur qui pilote le démon de l'hôte par son socket,
poser plutôt `CONFORMITE_RESEAU=<nom>` : les
conteneurs de test tournent sur ce réseau Docker dédié sans publier de port, le script raccorde
le conteneur appelant à ce réseau et chaque contrôle joint les serveurs par
leur adresse interne (`scripts/conformite-rdp.sh cible <nom>` la donne). Rien
n'écoute sur le réseau de la machine hôte. Depuis un conteneur, un port publié sur le
pont Docker de l'hôte ne répond pas : les règles de Docker ne traduisent pas
le trafic qui vient du pont lui-même.

Le contrôle de la disposition clavier vérifie que le processus RDP annonce
celle de la machine locale. Sur une machine sans session ni `localectl` (un conteneur),
poser `XKB_DEFAULT_LAYOUT` (par exemple `fr`) et `DISPOSITION_ATTENDUE` (le
code RDP correspondant, `1036` pour `fr`) : le contrôle exige alors la valeur
exacte. C'est ce que fait la chaîne d'intégration.

Ou intégré à la vérification complète :

    scripts/conformite-rdp.sh up tous && CONFORMITE_RDP=1 CONFORMITE_SERVEURS=tous ./check.sh

## Les serveurs

| Conteneur | Port | Ce qu'il joue |
|---|---|---|
| `xfce` | 3390 | xrdp + XFCE, refuse NLA |
| `gnome` | 3391 | xrdp + une vraie session GNOME (systemd, logind, gnome-shell sur Xorg), autre toolkit donc autre rendu |
| `ssh` | 2222 | sshd qui **refuse** `password` et n'accepte que `keyboard-interactive`, et sert aussi SFTP |
| `standard` | 3392 | xrdp en `negotiate` qui **ne peut pas lire sa clé privée** : il ne parle que l'ancienne sécurité RDP |
| `standard-rdp` | 3393 | le même, `security_layer=rdp` posé exprès |
| `standard-faible` | 3394 | le même, RC4 à 40 bits (`crypt_level=low`) : à refuser |

`up standard` et `conformite.sh standard` prennent les trois derniers
ensemble : une seule image (`Containerfile.standard`), deux réglages de
`xrdp.ini` posés au lancement.

## Le serveur qui ne parle que l'ancienne sécurité RDP

Un xrdp installé par le paquet Debian peut ne parler que l'ancienne sécurité
RDP alors que sa configuration dit `security_layer=negotiate`. La cause est le
montage du paquet : le service tourne sous l'utilisateur `xrdp`,
`/etc/xrdp/key.pem` pointe vers la clé « snakeoil » du paquet `ssl-cert`,
lisible du seul groupe `ssl-cert`, et `xrdp` n'en est pas membre. Le journal
du conteneur le dit mot pour mot :

    [ERROR] Cannot read private key file /etc/xrdp/key.pem: Permission denied
    [WARN ] Cannot accept TLS connections because certificate or private key file is not readable.
    [INFO ] Security protocol: configured [RDP], requested [SSL|HYBRID|HYBRID_EX|RDP], selected [RDP]

« configured [RDP] » alors que le fichier dit `negotiate` : xrdp s'est
rabattu sans rien dire au client. `Containerfile.standard` reproduit ce
montage (Debian 12, xrdp 0.9.21.1) et le **vérifie à la construction** ; la
conformité relit cette ligne du journal avant de conclure. Le conteneur
`xfce`, lui, lance xrdp sous root, qui lit la clé : mêmes réglages, mais il
sait faire TLS, et sert de témoin pour le non-abaissement.

Comportement contre ces conteneurs, option `--securite-rdp-standard` passée :

| `crypt_level` de xrdp | Ce que xrdp impose | Ce que fait Avash |
|---|---|---|
| `high` | RC4 128 bits, deux sens | se connecte |
| `medium` | RC4 40 bits, deux sens | refuse (« RC4 à 40 bits ») |
| `low` | RC4 40 bits, client vers serveur seulement | refuse (« RC4 à 40 bits ») |
| `none` | aucun chiffrement | refuse (« ne chiffre pas la session ») |
| `fips` | 3DES | refuse (« variante FIPS ») |

xrdp ignore la méthode que le client annonce quand elle ne lui convient pas
(« Client and server do not both support the same encryption », puis il
garde la sienne) : c'est donc bien à nous de refuser. Sans l'option, chacun
de ces serveurs donne le même refus expliqué, marqueur
`[AVASH_RDP_SECURITE_STANDARD]`.

Le serveur SSH reproduit le comportement d'un hôte qui n'offre que
`keyboard-interactive` (PAM) : sans repli `keyboard-interactive`, un tel
compte ne peut pas se connecter. Contrôle négatif : en
débranchant le repli, le test échoue avec « Authentification échouée pour
essai. Le serveur propose encore : keyboard-interactive. »

## Les deux bureaux

XFCE et GNOME ne dessinent pas de la même façon : boîtes à outils, polices et
stratégies de rafraîchissement diffèrent, donc les tuiles envoyées diffèrent.
C'est cette diversité qui fait sortir les défauts de décodage : le cisaillement
n'apparaît que lorsque le serveur complète ses tuiles à un multiple de quatre.

## Les contrôles

1. **La connexion aboutit**, et on mesure en combien de temps. Une connexion
   qui n'aboutit jamais laisse un onglet noir, sans un mot.
2. **L'image n'est pas cisaillée**, via `detecteur-cisaillement.py`. Une image
   cisaillée reste « plausible » (bonnes couleurs, bonne disposition), donc
   aucune vérification grossière ne la verrait.
3. **La disposition clavier annoncée n'est pas zéro.** Annoncer zéro fait
   retomber xrdp sur un clavier américain.
4. **Les trames ne portent pas un plein écran pour deux poussières.** Le
   contrôle ne fixe pas de seuil en octets, qui serait fragile : il vérifie
   qu'une trame porte *plusieurs* rectangles. Un retour à l'union englobante
   donnerait exactement autant de rectangles que de trames.
5. **Le bureau se rafraîchit, y compris après un changement de taille**, via
   `rafraichissement.py`. Le contrôle ouvre la session (les autres s'arrêtent
   à la mire de connexion de xrdp), fait écrire l'heure dans un terminal,
   demande une autre taille comme le fait l'interface, puis exige que la
   nouvelle taille soit annoncée, que le bureau soit repeint en entier et que
   l'image change encore pendant vingt secondes : sur xrdp 0.9.21, un écran
   peut sinon rester figé après un changement de taille.
   Une première demande de taille part dès la mire de connexion
   (`--a-la-mire`), avant le mot de passe : xrdp y repeint sa mire sans
   attendre la fin de la renégociation, et la session doit y survivre.
6. **Le repli SSH clavier-interactif aboutit**, contre un serveur qui refuse la
   méthode `password`.
7. **SFTP fait l'aller-retour à l'octet près** : dépôt, relecture, comparaison,
   effacement, puis vérification que le fichier effacé ne se télécharge plus.
   Les tests d'intégration parlent à un serveur monté en mémoire, c'est-à-dire à
   notre propre compréhension du protocole ; ici, c'est un vrai OpenSSH.
8. **La sécurité RDP standard** (`conformite.sh standard`, et deux contrôles
   de plus dans `xfce`) : refusée par défaut avec son explication, y compris
   sous `--sans-nla` ; parlée sur consentement contre le conteneur `standard`,
   image saine ; **une vraie session ouverte** (`ouverture-session.py`
   tape le mot de passe à l'écran d'accueil, le journal de xrdp confirme la
   session et son serveur de canaux, le bureau XFCE se dessine à travers
   RC4) ; la clé RSA du serveur lue avant la question (taille et empreinte
   dans le marqueur), épinglée sous `rsa:`, et une clé
   différente refusée ; RC4 à 40 bits refusé même avec le consentement ;
   contre le xrdp qui sait faire TLS, le consentement ne change rien (la
   question « sans NLA » reste posée, la session reste en TLS) ; le même
   serveur, donné pour connu en TLS dans le fichier de confiance, est refusé
   sans question, accord ou non ; et un accord mémorisé
   (`--securite-rdp-standard-memorisee`) est redemandé sans épingle `rsa:`,
   honoré avec elle.
9. **Les clés RC4 se renouvellent sans rupture** (`renouvellement-cles.py`).
   Chaque sens change de clé tous les 4096 paquets ; une erreur dans ce
   calcul ne se voit ni à la connexion ni sur une capture, seulement après
   quelques minutes d'usage. Le script tape dans l'écran d'accueil de xrdp
   jusqu'à ce que les deux sens aient changé de clé, puis exige que le
   serveur redessine encore. Une campagne longue (172 000 paquets dans un
   sens et 86 000 dans l'autre, soit 42 et 21 renouvellements) passe sans
   rupture.
10. **Le rafraîchissement après un changement de taille, à travers RC4.**
    Le contrôle 5 joue aussi contre le conteneur `standard`
    (`rafraichissement.py --acces`, avec l'accord et la clé sur laquelle il
    porte) : le Deactivate All court de xrdp et la renégociation des capacités
    y traversent le déchiffrement.

## Le détecteur de cisaillement

Il est vérifiable. En désactivant le correctif de la copie vendorisée d'`ironrdp-session`
puis en relançant contre le conteneur XFCE :

    CISAILLÉE  décalage=-2 (96% des lignes)
    saine      décalage=+0 (100% des lignes)

Le conteneur reproduit donc le défaut, et le détecteur le distingue franchement.

## Le magnétoscope : rejouer une session

`enregistrements/xfce.rec` et `enregistrements/gnome.rec` contiennent le
dialogue des conteneurs `xfce` et `gnome`, capturé une fois puis figé.
`avash-rdp --rejouer <fichier>` le repasse dans le décodeur, sans réseau, sans
TLS, sans NLA. Les autres données de test du processus RDP (certificats,
graines de fuzzing de la sécurité RDP standard et du canal graphique) sont
générées par ses tests ou fabriquées d'après la spécification.

    scripts/conformite-rdp.sh up xfce
    printf '%s\n' essai-mot-de-passe | rdp-sidecar/target/release/avash-rdp \
      --host 127.0.0.1 --port 3390 -u essai --sans-nla --width 640 --height 480 \
      --enregistrer conformite/enregistrements/xfce.rec --shot /tmp/e.png

    rdp-sidecar/target/release/avash-rdp --rejouer conformite/enregistrements/xfce.rec

Trois usages :

1. **Un serveur devient une fixture permanente**, éprouvée à chaque
   `cargo test` sans conteneur.
2. **Les tests deviennent instantanés.** 5 millisecondes contre 5 secondes de
   connexion. En débranchant le correctif du remplissage des tuiles,
   l'empreinte du rendu passe de `df04a5d714c2a784` à `3a5ac9ea470a6a13` : le
   rejeu voit le cisaillement.
3. **Le fuzzing part d'un trafic authentique.** Muter des octets au hasard ne
   franchit pas les premières validations. Muter un enregistrement atteint le
   décodeur d'images ; les défauts qu'il trouve sont corrigés (voir
   `rdp-sidecar/vendor/README.md`).

Campagne longue à la demande :

    AVASH_FUZZ_TOURS=6000 cargo test un_serveur_hostile --manifest-path rdp-sidecar/Cargo.toml

## Ce que ces serveurs ne couvrent pas

- **Un Windows en sécurité RDP standard.** Les trois conteneurs `standard`
  sont des xrdp. Un serveur Windows réglé sur la « couche de sécurité RDP »
  diffère sur trois points : il refuse la négociation par
  `SSL_NOT_ALLOWED_BY_SERVER` au lieu de répondre par une sélection vide, sa
  clé RSA ne fait que 512 bits, et s'il gère des licences RDS il envoie une
  chaîne X.509 au lieu du certificat propriétaire. Les trois chemins sont
  écrits d'après la spécification et testés hors ligne (la chaîne X.509 sur
  une chaîne fabriquée à la forme de celle d'un serveur Windows).
- **GNOME Remote Desktop.** Le conteneur `gnome` est un *xrdp qui sert un
  bureau GNOME* : ce n'est pas la même chose. GNOME Remote Desktop est un
  serveur RDP à part entière, qui exige EGFX et redirige vers la session de
  l'utilisateur. Son démon n'ouvre aucun port sans compositeur ni sortie
  virtuelle, donc sans session GNOME complète (voir plus bas). Le canal
  graphique (RemoteFX Progressive, ClearCodec, cache de surfaces) est éprouvé
  par des tests synthétiques et par la cible `egfx_progressif` de `fuzz/` ;
  TLS, redirection et RDSTLS restent à vérifier contre une session GNOME
  Remote Desktop complète, hors chaîne d'intégration.

  « Les conteneurs ne couvrent pas X » et « X n'est pas vérifiable » sont deux
  affirmations différentes : la première n'est qu'une limite des serveurs
  conteneurisés.
- **La lecture du flux RDP au fil.** `tcpdump` et `tshark` sont installés mais
  RDP est chiffré dès la négociation : ils ne montrent que du TLS. C'est le
  **magnétoscope** qui joue ce rôle : il capture au niveau des PDU décodés,
  après TLS, et rejoue hors ligne. `scripts/tracer-rdp.sh` déchiffre aussi le
  flux par `SSLKEYLOGFILE` (voir `CONTRIBUTING.md`).
- **Windows.** Aucun serveur RDP Windows *conteneurisé*. Le canal graphique
  reste refusé par défaut aux serveurs qui dessinent par le chemin classique,
  qui est celui qu'éprouvent les conteneurs.

## GNOME Remote Desktop : l'architecture

Documentée par SUSE dans [Headless remote sessions in GNOME][suse2].

Le mode « headless » repose sur **deux démons** :

1. un **démon système** qui écoute sur le port RDP et ne montre aucun bureau ;
2. un **démon de transfert**, lancé par GDM dans une session d'écran de
   connexion, auquel le premier remet la connexion.

Le transfert se fait par le **PDU de redirection**. Le client reçoit :

- un jeton de routage (`Cookie: msts=…`) ;
- des **identifiants à usage unique**, engendrés au hasard ;
- un certificat X.509 pour vérifier le serveur d'arrivée.

Le client doit alors **se déconnecter et se reconnecter** en présentant le jeton,
avec les identifiants à usage unique. Avash le fait en deux morceaux :

1. **Suivre la redirection** : rouvrir une connexion avec le jeton de routage
   dans la requête X.224 et les identifiants reçus, puis mener l'échange RDSTLS
   qui seul sait les consommer.
2. **EGFX**, sans quoi l'écran resterait vide même une fois redirigé, avec le
   codec RemoteFX Progressive, seul retenu par ces serveurs quand le client
   n'annonce pas H.264.

Méthode utile face à un serveur qui ferme sans expliquer (GRD répond
`BadCapabilities` à une annonce de capacités mal identifiée) : capturer la
session d'un client qui réussit, comme FreeRDP, la déchiffrer et comparer nos
octets aux siens.

[suse2]: https://www.suse.com/c/headless-remote-sessions-in-gnome-part-2/

## GNOME Remote Desktop en conteneur : limites actuelles

`Containerfile.grd` et `demarrer-grd.sh` ne font pas partie des serveurs de
conformité : `conformite-rdp.sh` ne les démarre pas. Ils visent le mode
utilisateur (`--headless` d'un démon utilisateur), qui n'écoute pas : c'est le
mode **système**, avec GDM, qui écoute et redirige. Sans GDM, le démon annonce
« RDP server started » et ne se lie à rien. Un conteneur fidèle demande donc
GDM, systemd et une session complète.

Ce que le conteneur sait faire :

- `mutter --headless --virtual-monitor 1280x800` démarre et crée sa sortie
  (`Added virtual monitor Meta-0`). Il lui faut `/tmp/.X11-unix` inscriptible,
  faute de quoi il meurt sur Xwayland ;
- PipeWire et WirePlumber tournent ; `~/.local/state` doit exister et
  appartenir au compte ;
- le démon GRD démarre et annonce « RDP server started ».

Le message « RDP server certificate is invalid » vient de la validation de la
paire tant que la clé n'est pas encore posée ; il disparaît une fois les deux
en place.
