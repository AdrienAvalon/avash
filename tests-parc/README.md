# Parc RDP local

De vrais serveurs xrdp, en conteneur, pour éprouver le rendu et les entrées
contre autre chose qu'un simulacre.

## Pourquoi

Les trois défauts RDP corrigés en 0.3.3 ont tous été signalés par Adrien en
utilisant avash, et **aucun n'était visible depuis les tests** :

| Défaut | Ce que voyaient les tests |
|---|---|
| image cisaillée en diagonale sur xrdp | rien : aucun test ne regardait une image |
| clavier interprété en QWERTY | rien : aucun test n'envoyait de touche à un vrai serveur |
| connexion suspendue sans fin | rien : aucun test ne menait une séquence complète |
| SSH : compte de domaine impossible | rien : le simulacre PAM était le nôtre, pas un vrai sshd |

Les tests unitaires vérifiaient nos fonctions, la suite bout en bout vérifiait
l'interface, et entre les deux se trouvait le seul endroit où ces défauts
vivaient : le dialogue réel avec un serveur RDP.

## Usage

    scripts/parc-rdp.sh up tous        # XFCE (3390), GNOME (3391), sshd (2222), standard (3392 à 3394)
    scripts/conformite.sh tous         # tous les contrôles
    scripts/parc-rdp.sh down           # nettoie

Sur un poste, le parc publie ses ports sur `PARC_HOTE` (`127.0.0.1` par
défaut ; une autre adresse IPv4 sert aussi de liaison, un nom d'hôte fait
publier sur toutes les interfaces du démon). Quand les scripts tournent
eux-mêmes dans un conteneur qui pilote le démon de l'hôte par son socket,
comme sur GitLab, poser plutôt `PARC_RESEAU=<nom>` : les conteneurs du parc
tournent sur ce réseau Docker dédié sans publier de port, le script raccorde
le conteneur appelant à ce réseau et chaque contrôle joint les serveurs par
leur adresse interne (`scripts/parc-rdp.sh cible <nom>` la donne). Rien
n'écoute sur le réseau du poste. Depuis un conteneur, un port publié sur le
pont Docker de l'hôte ne répond pas : les règles de Docker ne traduisent pas
le trafic qui vient du pont lui-même.

Le contrôle de la disposition clavier vérifie que le processus RDP annonce
celle du poste. Sur une machine sans session ni `localectl` (un conteneur),
poser `XKB_DEFAULT_LAYOUT` (par exemple `fr`) et `DISPOSITION_ATTENDUE` (le
code RDP correspondant, `1036` pour `fr`) : le contrôle exige alors la valeur
exacte. C'est ce que font les deux chaînes d'intégration.

Ou intégré à la vérification complète :

    scripts/parc-rdp.sh up tous && CONFORMITE_RDP=1 PARC=tous ./check.sh

## Les serveurs

| Conteneur | Port | Ce qu'il joue |
|---|---|---|
| `xfce` | 3390 | xrdp + XFCE, refuse NLA — le cas SLED-15 |
| `gnome` | 3391 | xrdp + une vraie session GNOME (systemd, logind, gnome-shell sur Xorg), autre toolkit donc autre rendu |
| `ssh` | 2222 | sshd qui **refuse** `password` et n'accepte que `keyboard-interactive`, et sert aussi SFTP |
| `standard` | 3392 | xrdp en `negotiate` qui **ne peut pas lire sa clé privée** : il ne parle que l'ancienne sécurité RDP |
| `standard-rdp` | 3393 | le même, `security_layer=rdp` posé exprès |
| `standard-faible` | 3394 | le même, RC4 à 40 bits (`crypt_level=low`) : à refuser |

`up standard` et `conformite.sh standard` prennent les trois derniers
ensemble : une seule image (`Containerfile.standard`), deux réglages de
`xrdp.ini` posés au lancement.

## Le serveur qui ne parle que l'ancienne sécurité RDP

Signalé par Adrien le 2 décembre 2026 depuis Windows 11 (ticket #212) : un
xrdp de travail, impossible à reconfigurer, répondait « Ce serveur n'accepte
que l'ancienne sécurité RDP », sans issue. Sa configuration disait pourtant
`security_layer=negotiate`. L'hypothèse, vérifiée ici : c'est le montage du
paquet Debian. Le service tourne sous l'utilisateur `xrdp`,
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

Relevé le 3 décembre 2026 contre ces conteneurs, option
`--securite-rdp-standard` passée :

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

Le serveur SSH mérite un mot : c'est le comportement d'un hôte joint à un
annuaire, où SSSD répond par une conversation PAM. avash n'avait pas ce repli,
et un compte de domaine ne pouvait donc pas se connecter. Le défaut a été
signalé depuis Windows, par l'usage. Contrôle négatif fait : en débranchant le
repli, le test échoue avec le message exact que voyait l'utilisateur —
« Authentification échouée pour essai. Le serveur propose encore :
keyboard-interactive. »

## Les deux bureaux

XFCE et GNOME ne dessinent pas de la même façon : boîtes à outils, polices et
stratégies de rafraîchissement diffèrent, donc les tuiles envoyées diffèrent.
C'est cette diversité qui fait sortir les défauts de décodage — le cisaillement
n'apparaît que lorsque le serveur complète ses tuiles à un multiple de quatre.

## Les contrôles

1. **La connexion aboutit**, et on mesure en combien de temps. Une connexion qui
   n'aboutit jamais était le symptôme le plus coûteux : l'onglet restait noir,
   sans un mot.
2. **L'image n'est pas cisaillée**, via `detecteur-cisaillement.py`. Une image
   cisaillée reste « plausible » — bonnes couleurs, bonne disposition — donc
   aucune vérification grossière ne l'aurait vue.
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
   l'image change encore pendant vingt secondes. Ticket #213 : sur xrdp
   0.9.21, l'écran restait figé « sauf pour certains menus » dès que la
   fenêtre changeait de taille.
   Une première demande de taille part dès la mire de connexion
   (`--a-la-mire`), avant le mot de passe : xrdp y repeint sa mire sans
   attendre la fin de la renégociation, et la 0.18.3 fermait la session.
   L'interface envoyait cette demande d'elle-même quand un onglet SSH était
   actif à l'ouverture du bureau.
6. **Le repli SSH clavier-interactif aboutit**, contre un serveur qui refuse la
   méthode `password`.
7. **SFTP fait l'aller-retour à l'octet près** — dépôt, relecture, comparaison,
   effacement, puis vérification que le fichier effacé ne se télécharge plus.
   Les tests d'intégration parlent à un serveur monté en mémoire, c'est-à-dire à
   notre propre compréhension du protocole ; ici, c'est un vrai OpenSSH.

7. **La sécurité RDP standard** (`conformite.sh standard`, et deux contrôles
   de plus dans `xfce`) : refusée par défaut avec son explication, y compris
   sous `--sans-nla` ; parlée sur consentement contre le serveur du cas
   signalé, image saine ; **une vraie session ouverte** (`ouverture-session.py`
   tape le mot de passe à l'écran d'accueil, le journal de xrdp confirme la
   session et son serveur de canaux, le bureau XFCE se dessine à travers
   RC4) ; la clé RSA du serveur lue avant la question (taille et empreinte
   dans le marqueur), épinglée sous `rsa:`, et une clé
   différente refusée ; RC4 à 40 bits refusé même avec le consentement ; et,
   contre le xrdp qui sait faire TLS, le consentement ne change rien (la
   question « sans NLA » reste posée, la session reste en TLS). Depuis la
   relecture adverse du 3 décembre 2026 : le même serveur, donné pour connu
   en TLS dans le fichier de confiance, est refusé sans question, accord ou
   non ; et un accord mémorisé (`--securite-rdp-standard-memorisee`) est
   redemandé sans épingle `rsa:`, honoré avec elle.
8. **Les clés RC4 se renouvellent sans rupture** (`renouvellement-cles.py`).
   Chaque sens change de clé tous les 4096 paquets ; une erreur dans ce
   calcul ne se voit ni à la connexion ni sur une capture, seulement après
   quelques minutes d'usage. Le script tape dans l'écran d'accueil de xrdp
   jusqu'à ce que les deux sens aient changé de clé, puis exige que le
   serveur redessine encore. Une campagne plus longue, le 3 décembre 2026 :
   172 000 paquets dans un sens et 86 000 dans l'autre, soit 42 et 21
   renouvellements, sans rupture.
9. **Le rafraîchissement après un changement de taille, à travers RC4.**
   Le serveur signalé cumule les tickets #212 et #213 : le contrôle 5 joue
   donc aussi contre le conteneur `standard` (`rafraichissement.py --acces`,
   avec l'accord et la clé sur laquelle il porte). Le Deactivate All court de
   xrdp et la renégociation des capacités y traversent le déchiffrement.

## Ce détecteur est-il sérieux ?

Oui, et c'est vérifiable. En désactivant le correctif porté sur `ironrdp-session`
puis en relançant contre le conteneur XFCE :

    CISAILLÉE  décalage=-2 (96% des lignes)
    saine      décalage=+0 (100% des lignes)

Le parc reproduit donc le défaut réel, et le détecteur le distingue franchement.

## Le magnétoscope : rejouer un serveur disparu

`enregistrements/*.rec` contiennent le **dialogue authentique** de serveurs
réels — deux xrdp, un GNOME Remote Desktop et un Windows Server —, capturé une
fois puis figé. `avash-rdp --rejouer <fichier>` le repasse
dans le décodeur, sans réseau, sans TLS, sans NLA.

    scripts/parc-rdp.sh up xfce
    rdp-sidecar/target/release/avash-rdp --host 127.0.0.1 --port 3390 \
      -u essai -p essai-mot-de-passe --sans-nla --width 640 --height 480 \
      --enregistrer tests-parc/enregistrements/xfce.rec --shot /tmp/e.png

    rdp-sidecar/target/release/avash-rdp --rejouer tests-parc/enregistrements/xfce.rec

Trois usages, et le troisième est le plus important :

1. **Un serveur devient une fixture permanente.** Le comportement singulier
   d'une machine reste éprouvé même quand la machine a disparu.
2. **Les tests deviennent instantanés.** 5 millisecondes contre 5 secondes de
   connexion réelle — mille fois plus vite. Vérifié : en débranchant le
   correctif du remplissage des tuiles, l'empreinte du rendu passe de
   `df04a5d714c2a784` à `3a5ac9ea470a6a13`. Le rejeu voit donc le cisaillement,
   celui qu'il avait fallu un signalement d'utilisateur pour découvrir.
3. **Le fuzzing part de trafic réel.** Muter des octets au hasard ne franchit
   jamais les premières validations. Muter un enregistrement authentique atteint
   le décodeur d'images — et y a trouvé **quatre façons pour un serveur de faire
   tomber le client**, corrigées depuis (voir `rdp-sidecar/vendor/README.md`).
   Les deux dernières se trouvent sur le chemin graphique, dans la
   décompression ZGFX et la conversion des couleurs : c'est en étendant la
   campagne à l'enregistrement GNOME Remote Desktop qu'elles sont sorties.

Campagne longue à la demande :

    AVASH_FUZZ_TOURS=6000 cargo test un_serveur_hostile --manifest-path rdp-sidecar/Cargo.toml

## Ce que ce parc ne couvre PAS

Autant le dire que le découvrir plus tard.

- **Un Windows en sécurité RDP standard.** Les trois conteneurs `standard`
  sont des xrdp. Un serveur Windows réglé sur la « couche de sécurité RDP »
  diffère sur trois points que rien ici n'éprouve : il refuse la négociation
  par `SSL_NOT_ALLOWED_BY_SERVER` au lieu de répondre par une sélection vide,
  sa clé RSA ne fait que 512 bits, et s'il a un serveur de licences il envoie
  une chaîne X.509 au lieu du certificat propriétaire. Les trois chemins sont
  écrits d'après la spécification et testés hors ligne (la chaîne X.509 sur
  celle, authentique, des tests de licence d'ironrdp-pdu), pas contre une
  vraie machine.

- **GNOME Remote Desktop.** Le conteneur `gnome` est un *xrdp qui sert un bureau
  GNOME* — ce n'est pas la même chose. GNOME Remote Desktop est un serveur RDP à
  part entière : c'est lui qui exige EGFX et redirige vers la session de
  l'utilisateur, et c'est contre lui qu'avash a échoué le plus longtemps.
  Tentative faite, sans succès : son démon n'ouvre aucun port sans compositeur
  ni sortie virtuelle, donc sans session GNOME complète. Ce qui reste : le
  rejeu d'une session réelle enregistrée, qui couvre tout le décodage hors
  ligne, et le parc réel d'Adrien pour la vérification de bout en bout — TLS,
  redirection et RDSTLS compris, qu'un enregistrement ne rejoue pas.

  Une remarque de méthode, née d'une erreur : « le parc ne couvre pas X » et
  « X n'est pas vérifiable » sont deux affirmations différentes, et confondre
  la seconde avec la première a failli faire passer pour une limite de fond ce
  qui n'était qu'une limite du parc conteneurisé. Les machines réelles sont un
  moyen de vérification à part entière.
- **La lecture du flux RDP au fil.** `tcpdump` et `tshark` sont installés mais
  RDP est chiffré dès la négociation : ils ne montrent que du TLS. C'est le
  **magnétoscope** qui joue ce rôle — il capture au niveau des PDU décodés,
  après TLS, et rejoue hors ligne.
- **Windows.** Aucun serveur RDP Windows *conteneurisé*. La vérification passe
  par deux machines réelles — un contrôleur de domaine et un hôte RDP —, et une
  session de l'une d'elles est enregistrée dans
  `enregistrements/windows-egfx.rec`, rejouée à chaque `cargo test`. Le canal
  graphique reste néanmoins refusé par défaut aux serveurs qui dessinent par le
  chemin classique : ce chemin fonctionne et il est éprouvé de longue date.

## GNOME Remote Desktop : l'architecture, enfin comprise

Documentée par SUSE — l'éditeur de la SLED du parc réel — dans
[Headless remote sessions in GNOME][suse2]. Elle explique tout ce qu'on
observait sans le comprendre.

Le mode « headless » repose sur **deux démons** :

1. un **démon système** qui écoute sur le port RDP et ne montre aucun bureau ;
2. un **démon de transfert**, lancé par GDM dans une session d'écran de
   connexion, auquel le premier remet la connexion.

Et le transfert se fait précisément par le **PDU de redirection** que nous avons
décodé. Le client reçoit :

- un jeton de routage (`Cookie: msts=…`) ;
- des **identifiants à usage unique**, engendrés au hasard — ce qui explique le
  nom d'utilisateur incompréhensible qu'on avait lu (`69<;349v]V"0bW8<`) ;
- un certificat X.509 pour vérifier le serveur d'arrivée.

Le client doit alors **se déconnecter et se reconnecter** en présentant le jeton,
avec les identifiants à usage unique.

### Ce que cela impliquait pour avash — et qui est fait

Deux morceaux, dans cet ordre, tous deux en place depuis la 0.5.0 :

1. **Suivre la redirection** : rouvrir une connexion avec le jeton de routage
   dans la requête X.224 et les identifiants reçus, puis mener l'échange RDSTLS
   qui seul sait les consommer.
2. **EGFX**, sans quoi l'écran resterait vide même une fois redirigé — avec le
   codec RemoteFX Progressive, seul retenu par ces serveurs quand le client
   n'annonce pas H.264.

Une leçon de mise au point vaut d'être notée. Notre annonce de capacités
graphiques portait l'identifiant `0x0011` au lieu de `0x0012` : c'est celui de
`CacheImportReply`. Le message était donc parfaitement formé, et le serveur le
lisait sans broncher — il parlait simplement d'autre chose. Faute de recevoir
des capacités, GRD attendait dix secondes puis fermait la session sur
`BadCapabilities`, une erreur qui désignait la bonne famille de problème et la
mauvaise cause. Ce qui a tranché : capturer une session **FreeRDP** — le client
que Remmina emploie, et qui réussit — puis la déchiffrer et comparer nos octets
aux siens. La méthode vaut mieux que le correctif : quand un serveur reste muet
sans expliquer pourquoi, on met à côté un client qui, lui, obtient une réponse.

### Pourquoi le conteneur a échoué

J'essayais le mauvais mode. Le mode `--headless` d'un démon utilisateur ne sert
pas à cela : c'est le mode **système**, avec GDM, qui écoute et redirige. Sans
GDM, le démon annonce « RDP server started » et ne se lie à rien — ce qui est
exactement ce qu'on observait.

Un conteneur reproduisant cette architecture demanderait donc GDM, systemd et
une session complète. C'est possible, ce n'est pas petit.

[suse2]: https://www.suse.com/c/headless-remote-sessions-in-gnome-part-2/

## Chantier : GNOME Remote Desktop en conteneur

`Containerfile.grd` et `demarrer-grd.sh` sont **inachevés** : `parc-rdp.sh` ne
les démarre pas, et c'est voulu — ils ne font pas partie du parc. Ils visaient
le mode utilisateur, qui n'est pas le bon (voir ci-dessus) ; ils restent utiles
pour la partie compositeur.

Ce qui marche :

- `mutter --headless --virtual-monitor 1280x800` démarre et crée sa sortie
  (`Added virtual monitor Meta-0`). Il lui faut `/tmp/.X11-unix` inscriptible,
  faute de quoi il meurt sur Xwayland ;
- PipeWire et WirePlumber tournent ; `~/.local/state` doit exister et
  appartenir au compte ;
- le démon GRD démarre et annonce « RDP server started ».

Le message « RDP server certificate is invalid » était une **fausse piste** :
GRD calcule bien l'empreinte du certificat, l'erreur vient de la validation de
la paire tant que la clé n'est pas encore posée. Une fois les deux en place, le
message disparaît — et le serveur ne se lie toujours pas, parce que le mode
utilisateur n'est pas celui qui écoute.

Tant que ce point n'est pas levé, la vérification contre GNOME Remote Desktop
repose sur les machines réelles — mais plus seulement. Une session réelle est
**enregistrée au magnétoscope** dans `enregistrements/gnome-remote-desktop.rec`
et rejouée à chaque `cargo test` : le canal graphique s'ouvre, le flux
RemoteFX Progressive est décodé, et l'empreinte du rendu est figée. Une
régression du décodage se voit donc sans réseau ni serveur, comme pour `xfce` et
`gnome`. Le même enregistrement alimente le fuzzing par mutation, qui y a déjà
trouvé deux paniques déclenchables à distance.
