# Politique de sécurité

## Signaler une vulnérabilité

Si tu découvres une vulnérabilité dans Avash, **ne l'ouvre pas dans une issue
publique**. Signale-la en privé via les **GitHub Security Advisories** du dépôt :

> Onglet **Security** → **Report a vulnerability**

À défaut, écris directement à **adrien.cros@outlook.com**.

Ce canal permet une divulgation coordonnée : le détail reste confidentiel
jusqu'à ce qu'un correctif soit disponible.

Merci d'inclure, dans la mesure du possible :

- une description du problème et de son impact ;
- les étapes de reproduction ;
- la version d'Avash et le système concerné.

### Délai de réponse

Il s'agit d'un projet à maintenance bénévole. Nous visons un **premier accusé
de réception sous 72 heures** et une évaluation initiale sous une semaine. Les
correctifs de sécurité sont priorisés par rapport aux autres travaux.

## Versions supportées

| Version                  | Supportée |
|--------------------------|-----------|
| Dernière version publiée | Oui       |
| Versions antérieures     | Non       |

Les correctifs de sécurité sont publiés pour la **dernière version publiée** sur
la [page des releases](https://github.com/AdrienAvalon/avash/releases) ; toute
version antérieure se met à jour par la mise à jour automatique ou depuis cette
page. La politique ne cite volontairement aucun numéro : elle suit la dernière
release et n'a donc pas à être retouchée à chaque publication.

> **La 0.3.0 a corrigé plusieurs défauts sérieux des séries antérieures** — clé
> d'hôte SSH insuffisamment vérifiée, certificat RDP pas vérifié du tout, repli
> de NLA vers TLS accepté — la 0.6.1 durcit le collage, la webview et le
> processus RDP, et la 0.6.2 cesse de garder le mot de passe en mémoire une
> fois la session établie. La **0.10.0** ferme plusieurs défauts trouvés par un
> audit : l'épinglage TLS du VNC (VeNCrypt) contournable, une clé d'hôte SSH
> révoquée réapprise sur un port non standard, une traversée de chemin par le
> lecteur et le presse-papiers RDP, un déni de service pilotable par un serveur
> graphique, et le presse-papiers du poste envoyé au distant sans geste. Une
> mise à jour depuis toute version antérieure est vivement recommandée. Le
> détail est dans le [CHANGELOG](CHANGELOG.md).

## Modèle de sécurité

Cette section décrit les protections **réellement implémentées** dans Avash.

### Modèle de menace

Contre qui Avash se défend, et contre qui il ne prétend pas se défendre. Les
sections suivantes détaillent chaque protection ; celle-ci dit à quoi elles
répondent.

**Adversaires pris en compte :**

- **Quelqu'un sur le chemin réseau** entre vous et le serveur, capable de lire,
  modifier ou se substituer au serveur. Réponses : vérification de la clé
  d'hôte SSH et de l'empreinte du certificat RDP dès le premier contact, avec
  refus explicite au changement ; NLA exigé en RDP, sans repli silencieux vers
  TLS seul ; aucun secret ne quitte la machine autrement que par le protocole
  chiffré négocié. **Suites TLS héritées, sur décision explicite seulement :**
  un serveur sans suite moderne (Windows Server 2012 R2 et antérieurs, qui
  n'ont aucune suite ECDHE avec AES-GCM) coupe la connexion dès le ClientHello
  de rustls. Avash le dit, nomme la cause, et propose une fois par serveur de
  passer par la pile TLS du système (Schannel, SecureTransport, OpenSSL
  embarquée) ; le choix est retenu pour ce serveur seulement. Ce chemin ne
  relâche que le choix des suites (AES-CBC, échange de clé RSA sans
  confidentialité persistante) : le canal reste chiffré, NLA reste exigé,
  l'empreinte reste épinglée. Un adversaire sur le chemin ne peut pas forcer
  une suite plus faible que celles du serveur, la négociation étant
  authentifiée par les messages Finished. **VNC : chiffré quand le serveur le permet.** Un serveur
  qui offre VeNCrypt (TigerVNC, x11vnc avec certificat) est joint sous TLS,
  et son certificat est épinglé comme celui d'un serveur RDP : clé publique
  mémorisée au premier contact (`vnc:<hôte>:<port>` dans `rdp_known_hosts`),
  refus explicite avec les deux empreintes si elle change, avant que le mot
  de passe ne parte. Seuls les sous-types X.509 sont acceptés : les
  sous-types TLS anonymes (sans certificat) ne prouvent pas à qui l'on parle.
  **Exception assumée : le RFB classique**, sans VeNCrypt, ne chiffre rien et
  n'a rien à épingler ; le mot de passe y est protégé par un DES à 56 bits
  qui ne résiste à personne, et l'image passe en clair. Avash le dit dans le
  formulaire et ne prétend pas mieux : hors d'un réseau que vous contrôlez,
  ouvrez un tunnel SSH (`Tunnels`) vers le port du serveur et connectez le
  bureau VNC sur `127.0.0.1`.
- **Un serveur malveillant, compromis ou simplement défaillant.** Une fois la
  session établie, tout ce qu'il envoie est traité comme une entrée non fiable :
  tailles bornées, rectangles rognés, décodeurs graphiques exercés par fuzzing à
  partir de trafic réel, redirections plafonnées. Le pire qu'il puisse obtenir
  est une session qui se ferme, jamais une écriture hors de l'image ni une
  exécution de code. Les **fichiers copiés sur le bureau distant** ne sont
  jamais téléchargés sans votre accord : Avash n'en demande que la liste et
  la montre dans une **boîte native** (premiers noms, noms cachés signalés,
  nombre, taille, destination), que la page ne peut pas accepter à votre
  place. Sur « Recevoir » seulement, l'application crée un **dossier neuf**
  pour ce lot, `Téléchargements/Avash/<hôte>-<AAAAMMJJ-HHMMSS>` (dossier des
  téléchargements du système, sinon `Téléchargements` ou `Downloads` sous
  votre répertoire personnel, jamais ce répertoire lui-même), en 0700, et
  donne au processus RDP un accord valable une fois, pour cette liste-là
  (numéro de lot et empreinte SHA-256) et ce dossier-là. Les fichiers y
  naissent en 0600. Sous Unix, `Avash` doit être à vous seul (propriétaire,
  ni groupe ni autres en écriture) et le dossier des téléchargements comme
  chacun de ses ancêtres, liens résolus et vérifiés avant toute création, à
  vous ou à root, protégés par le bit collant s'ils sont ouverts à d'autres
  comptes : un autre compte du poste ne peut pas substituer un lien au
  dossier du lot ; le processus RDP revérifie le dossier du lot et son
  parent, puis ouvre le dossier une seule fois (sans suivre de lien sous
  Unix), recontrôle son propriétaire sur le descripteur ouvert et crée
  chaque fichier et sous-dossier par rapport à ce descripteur (`cap-std` :
  `openat`, `mkdirat`, `linkat`, poignée sous Windows) : un dossier ou un
  sous-dossier échangé contre un lien après le contrôle ne détourne aucune
  écriture (#206). La boîte nomme le bureau d'origine, ne s'ouvre
  qu'une fois à la fois par onglet avec un répit après « Annuler », et
  Entrée n'y accepte pas. Rien n'arrive donc dans un dossier qui existait déjà :
  un serveur qui nomme `.config\autostart\x.desktop` le dépose dans le
  dossier du lot, pas dans votre configuration (relecture adverse du
  2 décembre 2026 ; #168). Les noms passent par des
  chemins assainis par IronRDP (jamais absolus, jamais de `..`) puis revalidés
  composant par composant : une lettre de lecteur (« C:evil.exe »), un nom de
  périphérique Windows réservé ou un caractère qui ment sur ce qu'on lit
  (contrôle de direction bidirectionnelle, invisible sans chasse, saut de ligne
  forcé) fait refuser le fichier, et ce que la liste affiche neutralise ces
  caractères avant même que vous acceptiez. Rien n'écrase un fichier existant,
  rien n'est exécuté. Dans l'autre sens, seuls les fichiers que vous déposez ou
  choisissez sont offerts ; le distant n'en voit ni le chemin absolu ni rien
  d'autre du poste. Cette règle est tenue par le natif, pas par la page : la
  boîte de sélection est ouverte par lui, le dépôt sur la fenêtre lui est
  signalé avant la webview, et rien d'autre ne part, ni par SFTP ni vers un
  bureau distant, même à la demande d'un script qui aurait pris la main sur la
  webview (audit du 9 septembre 2026). Un **serveur SFTP** qui nomme une entrée « ../x » ou
  « a/b » dans un dossier que vous téléchargez ou relayez est refusé : rien ne
  s'écrit hors du dossier choisi. Le nom du fichier ou du dossier téléchargé
  lui-même est vérifié avant d'être joint au dossier de téléchargement : sous
  Windows, `C:evil.dll` remplaçait tout le chemin et sortait du dossier, et
  `cur:x` ou `CON` visaient un flux caché ou un périphérique (ticket #158,
  décembre 2026). Un chemin de destination imposé à un
  téléchargement obéit aux mêmes règles que le nom dérivé : absolu, et jamais
  un fichier déjà présent, qui vaut un nom libre à côté.
- **L'agent SSH du poste, prêté à un serveur.** La copie directe d'un hôte à
  un autre (case à cocher dans « Copier vers un autre hôte… ») lance `scp`
  chez l'hôte source avec la redirection d'agent : pendant cette commande, et
  seulement pendant elle, l'hôte source peut faire signer votre agent, donc se
  connecter là où vos clés ouvrent. Avash refuse tout canal d'agent demandé
  par un serveur hors de ce moment, et la case est décochée par défaut : sans
  elle, les octets traversent le poste sans y être écrits, et aucune clé n'est
  prêtée. Ne cochez la copie directe que pour un hôte source que vous
  administrez.
- **Un autre compte sur votre machine.** Fichiers d'état, empreintes, clés
  générées et traces sont créés en 0600 dans un répertoire en 0700 ; une clé
  générée et sa `.pub` (0644) naissent dans des fichiers neufs, sans jamais
  suivre un lien symbolique posé sous leur nom (`O_CREAT | O_EXCL`), et un
  échec d'écriture (disque plein compris) retire le fichier tronqué, et un
  échec de la `.pub` la clé privée, au lieu de les laisser orphelins
  (ticket #150) ; le canal
  entre l'interface et le processus RDP n'écoute que sur l'adresse locale, avec
  un jeton d'une seule vie et un contrôle d'origine ; le mot de passe RDP passe
  par l'entrée standard, jamais par la ligne de commande visible de tous.
- **Du contenu hostile arrivant dans le terminal ou le presse-papiers.** Un
  collage de plusieurs lignes est montré avant d'être envoyé ; la webview
  n'exécute que le code embarqué (`default-src 'self'`, pas de contenu distant),
  et ne dispose que des commandes déclarées dans `capabilities/default.json`.
- **Quelqu'un qui lit ou modifie le disque sans la clé du journal** (sauvegarde
  volée, disque prêté, autre système démarré sur le poste). Le journal des
  sessions, qui garde les frappes et donc les mots de passe tapés, n'écrit
  rien en clair de lui-même (seul l'export asciicast sans les frappes, que
  vous demandez et qui vous avertit, sort en clair) ; une session modifiée,
  raccourcie, déplacée ou supprimée se lit « altérée », dans les limites que
  décrit la section du journal : avec le trousseau, les événements d'index
  postérieurs à la dernière tête rangée peuvent disparaître sans alerte ;
  sous phrase de passe ou clé éphémère, il n'y a aucune ancre hors du disque,
  et le dernier lancement peut disparaître sans alerte. La mémoire d'échange
  (swap) et l'hibernation non chiffrées sont hors de cette protection (voir
  la section du journal).
- **Un fichier `~/.ssh/config` édité à la main ou fourni par un tiers.** Le
  parseur refuse ce qui injecterait une directive, et les écritures sont
  atomiques.

**Hors du modèle :**

- **Un attaquant qui contrôle déjà votre compte ou la machine** (racine, autre
  processus de votre session, débogueur). Il lit le trousseau, la mémoire et
  l'entrée standard comme Avash le fait.
- **Le trousseau du système lui-même.** Avash s'en remet à lui pour les mots de
  passe et pour les clés du journal des sessions ; sa protection est celle de
  votre session ouverte. Qui le tient ouvert avec le disque peut réécrire le
  journal sans que rien ne le trahisse.
- **Les traces de diagnostic RDP**, activées à la demande : elles contiennent
  tout le trafic, mot de passe compris, et sont à traiter comme tel.
- **Les canaux auxiliaires** (durée des opérations, taille des trames
  chiffrées) et **l'accès physique** à une session déverrouillée.
- **La chaîne d'approvisionnement au-delà de ce qui est vérifié** : `cargo
  audit`, `cargo deny`, versions épinglées et attestation Sigstore des binaires
  publiés, mais aucune revue indépendante de chaque dépendance.

### Stockage des secrets

Les mots de passe ne sont **jamais écrits en clair sur le disque**, ni dans
`~/.ssh/config` (qui est en clair et n'a d'ailleurs aucune directive pour un
mot de passe). Ceux qu'Avash mémorise sont confiés au **trousseau du
système** via la crate `keyring` (voir `crates/avash/src/secrets.rs`) :

- Secret Service (KWallet / GNOME Keyring) sous Linux ;
- Gestionnaire d'identifiants sous Windows ;
- Trousseau sous macOS.

Le déverrouillage, le chiffrement et la révocation sont délégués au système.
Chaque entrée est identifiée de façon lisible (`user@hôte:port/v2`), ce qui
permet de la retrouver et de la révoquer à la main dans l'outil du système.
**Deux comptes SSH distincts n'ont jamais le même identifiant** (ticket #149) :
l'ancienne forme `user@hôte:port` se décodait de plusieurs façons, si bien que
l'utilisateur « a@b » sur l'hôte « c » et l'utilisateur « a » sur l'hôte
« b@c » partageaient une entrée, donc un mot de passe. Les caractères `%`, `@`,
`:`, `[` et `]` de l'utilisateur et de l'hôte sont désormais encodés en `%XX`
(une adresse IPv6 littérale reste ainsi sans ambiguïté), et le suffixe `/v2`
empêche toute confusion avec une entrée des versions précédentes ou d'un
bureau distant (`rdp:…`, `vnc:…`), qui finissent toutes par `:port`. Une
ancienne entrée n'est relue, puis déplacée sous le nouvel identifiant (écrite
d'abord, oubliée ensuite), que si elle n'a qu'une lecture possible
(utilisateur sans `@` ni `:`, hôte sans `@`) ; une entrée ambiguë n'est jamais
relue, et « oublier le mot de passe » emporte aussi l'ancienne.
**Les comptes de bureau distant suivent la même règle** (ticket #178) :
`rdp:user@hôte:port/v2` et `vnc:…/v2`, encodés de la même façon. L'ancienne
forme `rdp:user@hôte:port` était ambiguë elle aussi (`rdp:a@b@c:3389` désignait
aussi bien l'utilisateur « a@b » sur « c » que « a » sur « b@c »). Une ancienne
entrée n'est relue et déplacée que si elle n'a qu'une lecture ; un compte RDP
en `utilisateur@domaine` est donc redemandé une fois, et son ancienne entrée
reste dans le trousseau jusqu'à ce que vous la retiriez à la main. Le `:` nu
du préfixe ne peut pas venir d'un compte SSH, dont le `:` est encodé.
**Limite connue, à traiter dans son propre ticket** : sous Windows, le
Gestionnaire d'identifiants compare peut-être les noms de cible sans tenir
compte de la casse, auquel cas `Root@srv` et `root@srv` y partageraient une
entrée (non vérifié).
Les mots de passe que vous **tapez** dans un terminal entrent dans le journal
des sessions, chiffrés (voir « Le journal des sessions » plus bas).

**Sous Windows, les mots de passe restent sur le poste** (audit du 27 novembre
2026, choix du mainteneur). Le magasin Windows de `keyring` range par défaut ses
identifiants en persistance « Enterprise » : sur un profil itinérant de
domaine, ils suivaient l'utilisateur sur chaque poste où il ouvre une session
et partaient, chiffrés par DPAPI, dans le profil du serveur de fichiers. Avash
les écrit désormais en persistance « Local Machine »
(`CRED_PERSIST_LOCAL_MACHINE`) ; au lancement, les entrées `*.avash` laissées en
« Enterprise » par une version précédente sont relues puis réécrites sous le
même nom en « Local Machine » (une réécriture refusée laisse l'ancienne intacte).
Le prix : un mot de passe mémorisé sur un poste n'est plus connu des autres.

### Mot de passe RDP transmis par stdin

Le mot de passe RDP est passé au sidecar `avash-rdp` **sur son entrée standard
(stdin)**, jamais en argument de ligne de commande (voir
`crates/avash-ui/src/rdp.rs` et `read_password` dans `rdp-sidecar/src/args.rs`).
Il n'apparaît donc **pas dans `/proc/<pid>/cmdline`** ni dans la liste des
processus, où tout utilisateur de la machine pourrait le lire.

### Canal local du sidecar RDP

Le flux entre l'application et le sidecar passe par un WebSocket qui écoute
**uniquement sur `127.0.0.1`**, sur un port éphémère. La première trame que le
sidecar attend est un **jeton aléatoire** de 64 bits généré à son démarrage :
toute connexion qui ne le présente pas est rejetée. Cela empêche un autre
processus local de se brancher sur la session.

Ce que ce canal protège, et ce qu'il ne prétend pas protéger. La page qui
tourne dans la webview connaît le jeton : un script qui aurait pris la main sur
elle (dépendance front compromise, outils de développement) peut donc envoyer
au bureau distant ce que la page envoie, frappes, souris, presse-papiers, comme
il peut écrire dans un terminal SSH par la commande `pty_write`. La page est la
frontière de confiance de l'application, pas une menace contre laquelle le
natif se défendrait. Ce qu'un tel script ne peut pas faire, c'est sortir des
limites de ce que l'utilisateur a voulu : offrir un fichier du poste que
l'utilisateur n'a pas désigné (le processus RDP n'accepte que les chemins que
le natif lui a annoncés), envoyer un fichier par SFTP dans le même cas,
écraser un fichier existant à l'arrivée, accepter une réception de fichiers
d'un bureau distant ou en choisir le dossier, ou faire ouvrir par le
gestionnaire de fichiers un autre dossier que ceux de réception créés par
l'application. Le message `RECEVOIR` n'est qu'un signal de départ : le
processus RDP annonce chaque lot au natif sur sa sortie standard, le natif
demande le consentement dans une boîte native, crée le dossier du lot et
écrit `ACCORD <lot> <empreinte> <dossier>` sur l'entrée standard du
processus, qui refuse tout `RECEVOIR` sans accord de ce lot et de cette
liste ; un accord ne sert qu'une fois et tous sont oubliés à chaque nouveau
lot et à chaque reconnexion (#168, relecture adverse du 2 décembre 2026 ;
même règle que le contrat K13 des documents). Le protocole entre le natif
et le processus RDP est décrit en tête de `rdp-sidecar/src/main.rs`. Un autre processus de la machine,
même du même compte, n'atteint pas le canal sans le jeton, qui ne passe ni par
la ligne de commande ni par un fichier.

Le sidecar **boucle** sur les connexions entrantes plutôt que d'en accepter une
seule — voir plus bas, « Le canal local du processus RDP n'est plus coupable
d'un seul message ».

### Vérification des clés d'hôte SSH (TOFU)

Avash vérifie la clé d'hôte SSH selon le modèle **TOFU (Trust On First Use)**,
avec la distinction que fait OpenSSH (voir `check_server_key` dans
`crates/avash/src/ssh.rs`) :

- **hôte inconnu** : la clé est apprise au premier contact et ajoutée à
  `~/.ssh/known_hosts`. La barre d'état de la session le signale en ambre,
  avec l'empreinte à comparer. Comme la clé s'écrit avant l'authentification,
  une clé apprise pendant l'exécution reste « premier contact » tant qu'aucune
  session ne l'a montrée, même si la tentative qui l'a apprise a échoué ; un
  rebond (`ProxyJump`) appris à l'instant est nommé de la même façon. Cette
  mémoire est tenue sur disque (`premiers-contacts`, répertoire de
  configuration d'Avash) et survit à la fermeture de l'application ; elle ne
  décide de rien pour la vérification des clés, qui reste celle de
  `known_hosts` ;
- **clé identique** : connexion acceptée ;
- **clé changée** : la connexion est **refusée**, avec un message explicite
  (réinstallation du serveur ou interception possible) et l'empreinte SHA-256
  présentée. La clé n'est **jamais réapprise en silence** ;
- **`known_hosts` illisible, ou certificat d'hôte non validable** : refus par
  défaut (mieux vaut refuser qu'accepter à l'aveugle) ;
- **`known_hosts` inécrivable au premier contact** (`~/.ssh` en lecture seule,
  fichier en 0444, disque plein) : la connexion est **refusée** plutôt
  qu'acceptée sans enregistrer la clé. C'est un choix fail-closed délibéré, là
  où `ssh(1)` avertit (« Failed to add the host to the list of known hosts ») et
  poursuit ; le message nomme le fichier et la cause de l'échec d'écriture.

**L'algorithme n'entre pas en compte dans la décision**, et c'est le point le
plus important. Le booléen de `check_known_hosts` de russh répond « hôte
inconnu » lorsque l'algorithme de la clé présentée diffère de celui enregistré :
s'y fier revenait à traiter une clé changée comme un premier contact, et à la
réapprendre en silence. Avash lit lui-même les clés enregistrées et tranche dans
`juger_cle_hote`.

**Les marqueurs d'OpenSSH font refuser la connexion.** La correspondance d'hôte
de russh est une simple égalité de chaîne : une ligne `@revoked srv …` était
découpée en hôte « @revoked », qui ne correspond à rien — la clé que vous aviez
marquée comme compromise aurait été réapprise et acceptée. Avash refuse
`@revoked` et `@cert-authority` avec un message qui dit pourquoi : nous ne
savons pas valider une autorité de certification, et faire semblant serait pire
que refuser.

### Ce qu'une session SSH a établi se lit à l'écran

Depuis la refonte de novembre 2026, chaque session SSH porte une barre d'état :
verdict sur la clé d'hôte, empreinte SHA-256, algorithmes négociés (échange de
clés, chiffrement, intégrité), méthode d'authentification. Le **premier
contact** y est signalé comme tel : la clé vient d'être apprise et personne ne
l'a comparée à une référence, c'est le seul moment où une interception
passerait inaperçue, et il ressemblait jusque-là à n'importe quelle
reconnexion. Comparer l'empreinte affichée à celle que donne l'administrateur
du serveur (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub`) lève le doute.

Ces valeurs sont relevées par le cœur pendant la poignée de main, jamais
déduites de la configuration, et l'interface les pose en texte : un nom
d'algorithme ou une empreinte ne peut pas y devenir du HTML.

### Le processus RDP n'est jamais cherché en chemin relatif

Le chemin de repli du processus `avash-rdp` était `rdp-sidecar/target/release/`,
résolu depuis le **répertoire courant**. Lancée depuis `/tmp`, un partage ou
`~/Téléchargements`, l'application y exécutait le binaire qu'un autre compte
avait pu déposer — et lui écrivait le mot de passe RDP sur son entrée standard,
celui du trousseau compris. Le repli a été supprimé : à côté de l'exécutable, un
chemin absolu de développement, ou une erreur nommée. `AVASH_RDP_BIN` n'est
honorée que si elle est absolue.

### Rien d'illimité ne vient du réseau

Trois allocations n'avaient aucun plafond, toutes pilotables par un serveur :

- la sortie d'une commande distante était accumulée sans borne. La sonde d'OS
  part à **chaque ouverture d'onglet** : un serveur répondant `cat /dev/zero`
  faisait tomber Avash entier, avec tous ses autres onglets, tunnels et
  transferts. Plafond : 1 Mio gardé ; au-delà, la suite est lue sans être
  gardée, 64 Mio ou 2 s au plus, pour obtenir le vrai code de sortie, puis le
  canal est fermé. La sortie est dite tronquée, et un code qui n'arrive pas
  est dit inconnu, jamais un 0 supposé (ticket #152, décembre 2026).
- la résolution annoncée par un serveur RDP était allouée telle quelle
  (`largeur × hauteur × 4`), soit 17 Gio pour un 65535×65535, rejouable à
  volonté par renégociation. Plafond : 8192×8192.
- le réassemblage des morceaux d'un canal statique (`dechunkify` d'`ironrdp-svc`,
  presse-papiers mais aussi rdpdr, rdpsnd, drdynvc) était illimité : un serveur
  envoyant des morceaux sans jamais poser `CHANNEL_FLAG_LAST`, ou une réponse
  d'un gigaoctet, faisait grossir le tampon jusqu'à l'OOM du processus RDP (isolé
  de russh : il n'emporte que sa session, pas Avash entier). Plafond : 16 Mio, en
  amont de toute allocation, refus au-delà. Le plafond de 8 Mio du texte du
  presse-papiers, lui, ne borne que la transmission au front, pas l'allocation.
- sur le canal graphique (MS-RDPEGFX), le même 65535×65535 pouvait passer par
  `CreateSurface`, hors de toute négociation : même plafond. Une image posée
  sur une surface (`WireToSurface1`) était décodée aux dimensions annoncées
  avant d'être rognée, et ClearCodec avec ses quatre plans NSCodec alloue à
  cette taille : une image qui ne tient pas dans sa surface est refusée avant
  décodage. L'état des tuiles du codec progressif (trente-six kilooctets par
  tuile) n'est gardé que pour les tuiles de la surface, jusqu'à 16 384, ce
  qu'une surface au plafond peut contenir. Ce qu'un serveur peut faire
  allouer suit donc la surface qu'il a déclarée, elle-même bornée.

### Le canal local du processus RDP n'est plus coupable d'un seul message

Le port d'écoute du processus RDP s'ouvre avant que l'interface n'en soit
avertie. Il n'acceptait **qu'une** connexion, et un premier message autre que le
jeton le faisait quitter : n'importe quel processus local — ou une page web, les
WebSocket n'étant pas soumises à la politique d'origine pour *établir* la
connexion — détruisait ainsi une session RDP déjà authentifiée. Une connexion
laissée sans poignée de main consommait la seule place disponible et l'interface
n'arrivait jamais à se connecter. L'intrus est désormais rejeté, la file
continue, et chaque tentative a un délai de garde. Le jeton (64 bits) n'a jamais
été à portée : c'était un déni de service, pas un détournement.

### Écritures atomiques

`~/.ssh/config`, `known_hosts`, `rdp_known_hosts` et les quatre fichiers de
configuration sont écrits dans un temporaire créé en 0600 dans le même
répertoire, puis renommés. Auparavant la troncature précédait l'écriture : une
coupure laissait un fichier vide — pour `~/.ssh/config`, **toute** la
configuration SSH de l'utilisateur ; pour `rdp_known_hosts`, la perte des
empreintes, donc le retour silencieux à « premier contact » pour tous les
serveurs. Le temporaire naissait par ailleurs avec l'umask, laissant
`snippets.yaml` — qui contient des commandes d'administration — brièvement
lisible par les autres comptes.

Une adresse de bureau RDP contenant une espace ou un saut de ligne est refusée :
le fichier d'empreintes se découpe au premier espace, et une telle adresse
produisait une ligne jamais retrouvée — TOFU neutralisé sans que rien ne le dise.

### Surface d'appel réduite

Trois commandes exposées à l'interface n'étaient appelées par aucun code :
`run_command`, `snippet_vars` et `password_known`. La première exécutait une
commande arbitraire sur n'importe quel alias, avec le mot de passe du trousseau
chargé automatiquement. Elles ne sont plus enregistrées.

### Le lecteur partagé ne sort pas de son dossier

Partager un dossier avec un bureau RDP (fiche du bureau, « Dossier partagé »)
donne au serveur un lecteur qu'il pilote entièrement : c'est lui qui nomme les
chemins à ouvrir, lire, écrire ou supprimer. Un serveur hostile, ou compromis,
nommerait `..\..\.ssh\id_ed25519`. Chaque chemin est donc ramené sous la
racine partagée **avant toute ouverture** (`rdp-sidecar/src/disque.rs`) : les
composants `.` et `..` sont refusés, le répertoire parent est résolu par le
système, liens symboliques compris, et doit rester sous la racine, et un lien
symbolique en dernier composant n'est pas suivi (un lien vers `/etc` déposé
dans le dossier ne donne rien). Rien n'est partagé sans un dossier renseigné,
et rien d'autre que ce dossier ne l'est ; le reste du poste n'existe pas pour
le serveur. Les accès sont ceux de l'utilisateur qui lance Avash, ni plus ni
moins.

### Le presse-papiers n'est partagé que sur décision

Partager le presse-papiers avec un bureau distant revient à confier son contenu
— souvent un mot de passe qu'on vient de copier — à un serveur qui peut le
réclamer dès qu'on le lui annonce. Avash l'annonçait **au simple retour sur sa
fenêtre**, donc à chaque bascule d'application, à tout bureau ouvert.

Ce n'est plus le cas : le presse-papiers ne part que depuis la session active,
sur un geste dans le bureau distant, un clic ou une touche de collage
(`Ctrl+V`, `Maj+Inser`) tapée dans le bureau. Et le partage est révocable — `Ctrl+K`,
« Ne plus partager le presse-papiers avec les bureaux RDP » — le choix étant
retenu d'un lancement à l'autre.

Le réglage vaut dans les **deux** sens. Il ne gardait que le sens sortant, alors
qu'un bureau distant pouvait remplacer en boucle le presse-papiers du poste : on
copie une commande depuis sa documentation, on colle dans son terminal local, on
exécute celle de l'attaquant. Refusé, le partage n'est plus ni annoncé ni
réclamé au serveur — le processus RDP en est informé, pas seulement l'interface.

**Le codage du texte en VNC est deviné, pas négocié** (#191, 2 décembre 2026).
RFB 3.8 transporte le presse-papiers en Latin-1 (RFC 6143), mais la plupart des
serveurs actuels y mettent de l'UTF-8 : lu octet par octet, « é » arrivait
« Ã© ». Avash lit un `ServerCutText` en UTF-8 quand ses octets forment de
l'UTF-8 valide avec au moins une séquence multi-octets, ou quand leur seule
faute est une séquence coupée à la fin après de l'UTF-8 (un serveur qui
tronque à une borne d'octets ; la séquence coupée devient « � ») ; sinon en
windows-1252, sur-ensemble du Latin-1 que parlent UltraVNC et TightVNC sous
Windows (« ’ », « “ », « € », « – »). Une fois l'UTF-8 vu, la session écrit
aussi ses `ClientCutText` en UTF-8 ; jusque-là en windows-1252, sauf un texte
que 1252 ne sait pas écrire (un idéogramme), envoyé en UTF-8 plutôt
qu'amputé : un serveur strictement Latin-1 en affichera les octets (« 漢 »
devient « æ¼¢ »). Le texte reçu est borné à 16 Mio avant toute allocation ; un
collage de plus de 16 Mio n'est pas envoyé : l'interface le dit, le processus
l'écrit dans son journal, et la session continue (il la coupait sans un mot
jusqu'à la relecture adverse du 2 décembre). Limites connues : un texte 1252
qui se trouve former de l'UTF-8 valide (« Ã© ») est relu à tort ; un serveur
UTF-8 qui n'a encore rien envoyé d'accentué reçoit le premier collage accentué
en 1252, que certains (rustvncserver, celui de la suite bout en bout) écartent
sans rien dire. Le pseudo-encodage « Extended Clipboard » (UTF-8 compressé,
négocié) réglerait ces deux cas pour les serveurs qui le connaissent ; il n'est
pas implémenté : c'est un second parseur, compressé, sur une entrée non
fiable, et aucun serveur de test ne le parle. Le décodage a sa cible de fuzz
(`vnc_texte_coupe`).

### Le journal des commandes : coupé par défaut, et ce qu'il garde

Le journal des commandes note sur le disque ce que l'on
fait sur des serveurs : c'est une trace d'audit, et donc une donnée sensible.
Il est **coupé par défaut** et s'allume à la palette (`Ctrl+K`, « Activer le
journal des commandes ») ; une connexion peut en être exclue, ou être la seule
journalisée, par son menu. Un onglet journalisé porte un repère. Une console
série ne l'est jamais.

Depuis la phase 2 du journal de session, sa fenêtre lit **aussi** les
commandes des journaux de session, toujours actifs et chiffrés (plus bas) :
l'interrupteur ne commande plus que cet ancien journal en clair, un fichier
par jour, qu'on peut laisser coupé. Ce que la fenêtre tire des sessions est
déchiffré hors du fil de l'interface et passe par les mêmes règles que les
documents : jamais les frappes, jamais une commande dont la ligne touche un
secret tapé, et la commande comme le répertoire masqués avant d'atteindre
la page.

**Ce qui est noté** : la ligne de commande telle qu'elle était à l'écran quand
elle est partie, avec l'heure, le libellé de la connexion et sa cible
(`utilisateur@adresse:port`), et son code de retour quand le shell distant envoie
les marqueurs OSC 133. Sans ces marqueurs (bash ou zsh non préparés, fish 3,
PowerShell, cmd), il n'y a pas de code de retour, et une commande sur
plusieurs lignes (continuation par `\`, here-doc) est notée ligne par ligne. Ce ne sont pas les frappes : ce qui ne s'affiche pas
n'est pas noté. Un mot de passe tapé à l'invite de `sudo`, de `passwd` ou d'un
`read` après `stty -echo` ne s'écrit pas à l'écran et n'entre donc pas dans le
journal ; une suite bout en bout le vérifie sur une vraie session SSH. Quand
les frappes ne sont que des caractères ordinaires, la ligne qu'elles donnent
doit se lire à l'écran, au bout d'une ligne affichée depuis la frappe, faute de
quoi rien n'est noté : la sortie d'un programme écrite sur la ligne d'un secret
n'est pas prise pour une commande. Un programme qui réaffiche lui-même ce qu'on
a tapé sans écho le met à l'écran, et donc dans le journal.

**Ce qui n'est pas noté** : ce qui se tape en plein écran (`vim`, `less`,
`top`, et le shell lancé dans tmux ou screen, qui tiennent l'écran alterné :
seule la commande `tmux` est notée, le repérage des mots de passe, lui, y
reste actif), une ligne qui commence par une espace (comme
`HISTCONTROL=ignorespace`, c'est le moyen de passer une commande sans trace)
et, avec les marqueurs OSC 133, les lignes suivantes de la même commande
(suite par `\`, here-doc) jusqu'à son lancement, une invite, une fin ou
Ctrl+C (revue de sécurité automatique de la 0.18.1 : elles étaient notées),
et ce qu'on répond à un programme qui tourne.

**Une commande tapée en avance** (pendant que la précédente tourne, #221)
est notée, et elle seule. Avec les marqueurs OSC 133, une ligne validée
pendant qu'une commande tourne va soit au programme (un mot de passe, une
réponse), soit au shell, qui la lira à son retour : on ne le sait qu'après.
Le relevé garde donc ces lignes en mémoire dans la page (les seize dernières,
4096 caractères chacune au plus), et n'en note une que si le shell la
réaffiche à son invite, après la fin de la commande, puis annonce qu'il la
lance. L'écho brut que le terminal distant écrit pendant la frappe ne
compte pas : la réponse tapée avec écho à la question d'un programme n'est
pas une commande. Ce qui n'a pas été repris est oublié au lancement suivant,
à Ctrl+C, à l'entrée en plein écran, et au plus tard 1,5 s après la fin de la
commande. Limite assumée : pendant qu'une commande tourne, un mot de passe
tapé pour elle reste dans la mémoire de la page jusque-là (il y passait déjà
frappe par frappe, et le journal de session, quand il est allumé, l'enregistre
chiffré) ; il n'est jamais écrit au journal des commandes. Un serveur qui
réafficherait lui-même, après la fin de la commande et dans ce délai, le
texte exact qu'on vient de lui taper sans écho, puis annoncerait un
lancement, le ferait noter : c'est le cas déjà dit plus haut du programme qui
met à l'écran ce qu'on a tapé.

**Les secrets écrits dans la commande elle-même** sont masqués avant
l'écriture, par le cœur : `NOM=valeur` quand le nom désigne un secret
(`PGPASSWORD`, `GITHUB_TOKEN`…), les options `--password=…`, `--token …` et
apparentées, `-pSECRET` des clients MySQL, `sshpass -p`, `curl -u
utilisateur:motdepasse`, `-U` et `--proxy-user` (formes collées et groupées
comprises : `-pSECRET`, `-vpSECRET`, `-su u:p`), les en-têtes `Authorization:`,
`PRIVATE-TOKEN:`, `Cookie:`, le mot de passe d'une URL
`schéma://utilisateur:motdepasse@hôte`, celui de `docker login -p`,
`redis-cli -a` et `htpasswd -b` (pris par rang : fichier, utilisateur, mot de
passe, ou utilisateur et mot de passe avec `-n` ; redirections et leur cible
ignorées, opérateurs du shell collés à un mot coupés comme le fait bash), et
ce qui précède dans une commande passée entre guillemets à un programme qui
l'exécute (`ssh hôte '…'`, `sh -c '…'`, `bash -c`, `su -c`, `sudo sh -c`),
masquée comme une commande.
C'est une heuristique, et elle a des limites que nous ne cachons pas : un
secret passé sans nom qui le désigne (argument positionnel, `echo motdepasse |
sudo -S …`) ressemble à n'importe quel mot et reste dans le journal, comme il
reste déjà dans l'historique du shell sur le serveur. Une commande qui doit
porter un secret se tape précédée d'une espace.

**Ce que le serveur distant peut influencer** : le journal note ce que le
serveur affiche, et les marqueurs OSC 133 viennent de lui. Un serveur hostile
peut donc cacher une commande (en ne l'affichant pas, ou en déclarant qu'un
programme tourne) ou en altérer l'apparence. Il ne peut pas faire noter un texte
sans qu'on ait appuyé sur Entrée, et un texte tapé caractère par caractère
n'est noté que s'il se lit tel quel à l'écran. Le journal est un aide-mémoire
de ce qu'on a fait ; ce n'est pas une trace d'audit inviolable face à un
serveur qui ne l'est pas.

**Où il vit** : `<config>/avash/journal-commandes/` (`~/.config` sous Linux),
un fichier par jour en JSON Lines, né en 0600 dans un répertoire 0700 (un
fichier retrouvé plus ouvert est refermé à l'écriture suivante). Sous Windows,
`%LOCALAPPDATA%\avash\journal-commandes\`, comme les enregistrements et le
journal de l'application : jamais dans `AppData\Roaming`, que les profils
itinérants et la redirection de dossiers recopient sur un serveur de fichiers
(audit du 27 novembre 2026, SE-5 ; les fichiers d'une version précédente y sont
déplacés une fois au lancement, sans écraser ce qui s'y trouve). Les bits 0600
et 0700 n'existent pas sous Windows : ces fichiers prennent les droits hérités
du profil de l'utilisateur (`AppData\Local` n'est ouvert qu'à lui, au système
et aux administrateurs), sans ACL propre à Avash. Les jours au-delà de la durée de
conservation (90 jours par défaut, réglable de 30 jours à 2 ans dans la
fenêtre du journal) sont effacés au démarrage ; seuls les fichiers qui portent
un nom de jour sont touchés. L'export passe par la boîte « Enregistrer sous »
native, jamais par un chemin venu de la page. Les caractères de contrôle sont
retirés avant l'écriture, et la fenêtre affiche les commandes en texte : une
commande relue ne peut jouer ni séquence de terminal ni HTML.

### Le journal des sessions : toujours actif, chiffré, et ce qu'il garde

Depuis la phase 1 du journal de session (conception du 28 novembre 2026,
`docs/superpowers/specs/2026-11-28-journal-de-session-design.md`), chaque
session **SSH et série** est enregistrée sur le poste pour relire une
intervention et en tirer une procédure, un audit ou une doc client
(phase 2, voir « Les documents tirés du journal » ci-dessous).
L'enregistrement est **toujours actif** (décision du mainteneur) :
il n'a pas d'interrupteur, et chaque onglet enregistré porte un voyant. Les
bureaux RDP et VNC ne sont pas encore enregistrés (phase 3).

**Ce qu'il garde, mots de passe compris.** Tout, par décision du mainteneur :
la sortie affichée (`out`), **chaque frappe et chaque collage** (`in`), y
compris les mots de passe tapés à l'invite de `sudo`, de `passwd` ou d'un
`ssh` en rebond, les commandes lues à l'écran avec leur répertoire courant
(`cmd`), leur code de retour (`exit`), les redimensionnements, l'ouverture
(hôte, port ou débit, utilisateur, alias, empreinte de la clé d'hôte, version
d'Avash, heure UTC et décalage local) et la fermeture. Un mot de passe repéré
n'est pas retiré : il est **marqué** (`secret`, voir plus bas) pour que la
procédure et la doc client le taisent. Le journal est donc une donnée plus
sensible que le journal des commandes, et c'est pourquoi rien n'y est jamais
écrit en clair.

**Où il vit.** `<config>/avash/journal-sessions/` (`~/.config` sous Linux ;
`%LOCALAPPDATA%\avash\journal-sessions\` sous Windows, jamais dans le profil
itinérant), un fichier par session, `AAAA/MM/AAAAMMJJ-HHMMSS-<id>.avj`, né en
0600 dans des répertoires 0700. Le nom ne dit que l'heure d'ouverture (UTC) et
un identifiant tiré au hasard : ni l'hôte ni l'utilisateur. À la racine :
l'index (`index.avj` et ses prédécesseurs `index-AAAAMMJJ.avj`), le verrou
d'instance (`journal.lock`), les réglages (`journal.yaml`) et, sans trousseau
seulement, `keys.avk`. La conservation est d'**un an** par défaut, réglable
de 30 jours à 10 ans ; la purge passe peu après le lancement puis toutes les
24 heures, et ne retire que des sessions que l'index connaît, à l'âge qu'il a
noté à leur ouverture, jamais une session encore en cours d'écriture.

**Le chiffrement.** Chaque session a sa clé de fichier (256 bits tirés au
hasard), enveloppée dans l'en-tête par la **clé maîtresse** courante
(AES-256-GCM, l'en-tête entier en données associées). Les événements partent
par lots, au rythme du terminal, chiffrés en AES-256-GCM sous la clé de
fichier : le nonce combine un préfixe propre au fichier et le numéro du lot,
les données associées l'identifiant de session et ce numéro, si bien qu'un
lot déplacé, dupliqué, retiré ou venu d'un autre fichier ne se déchiffre
plus. Chaque lot commence par l'empreinte SHA-256 du clair du précédent, et
l'événement `end` cite l'empreinte du dernier et le nombre d'événements. En
clair sur le disque, il ne reste que la taille, l'heure d'ouverture (le nom),
l'identifiant de la clé maîtresse et celui de la session. En mémoire, clés,
lots déchiffrés et événements sont effacés à leur libération (`Zeroizing`).

**Les clés maîtresses.** Elles naissent au premier lancement et vivent dans
le **trousseau du système** (compte `journal-keyring` du service `avash`),
qui garde le jeu de clés en JSON : le trousseau est le coffre, et sa
protection est celle de votre session ouverte. « Renouveler la clé » (après
une fuite) en crée une courante neuve et garde les anciennes pour relire.
« Exporter la clé » écrit le jeu chiffré par une phrase de passe d'au moins
12 caractères (format `AVK1` : Argon2id à 64 Mio, 3 passes, puis
AES-256-GCM ; à la lecture, des paramètres sous ce plancher ou au-delà d'un
plafond sont refusés avant toute dérivation) ; « Importer » **ajoute** les
clés d'un export, sans jamais en remplacer une ni changer la courante. Les
deux passent par les boîtes natives, jamais par un chemin venu de la page.
Sans la clé, l'historique est illisible : Avash le dit (« chiffrée par une
clé que ce poste n'a pas ») au lieu d'échouer en silence.

**Sans trousseau** (Linux sans Secret Service, Flatpak, trousseau qui refuse) :
Avash demande une **phrase de passe du journal** (12 caractères au moins,
saisie deux fois) et range le jeu dans `keys.avk`, au même format, en 0600 ;
la phrase reste en mémoire le temps du lancement. Un jeu né sous phrase
pendant une panne du trousseau se fusionne au retour de celui-ci
(« Récupérer les sessions sous phrase de passe »), puis `keys.avk` est
retiré. Si vous refusez la phrase, les sessions s'enregistrent sous une
**clé éphémère**, chiffrées, mais illisibles dès la fermeture d'Avash, dans
un répertoire à part (`<config>/avash/journal-ephemere/`), et l'onglet le
signale. **Le mode éphémère n'a ni index, ni intégrité au-delà de chaque
fichier, ni verrou d'instance** ; ses fichiers de plus de 24 heures sont
retirés au lancement.

**Ce que l'intégrité garantit.** « Vérifier l'intégrité » (Paramètres ›
Journal des sessions) classe chaque session :

- **intacte** : close par un `end` dont la chaîne et le compte concordent ;
- **tronquée** : pas de `end` (plantage, coupure de courant), lisible jusqu'au
  dernier lot complet ;
- **altérée** : un lot qui ne se déchiffre pas, une chaîne rompue, un `end`
  qui ne concorde pas, un fichier renommé (le nom ne porte plus
  l'identifiant authentifié de sa session), ajouté hors d'Avash, disparu, ou
  plus court que ce que l'index a scellé.

La chaîne d'un fichier ne voit ni sa disparition entière ni une fin coupée
net sur une limite de lot. D'où l'**index scellé**, au même format chiffré
et chaîné : il note l'ouverture de chaque session, un **sceau** toutes les
60 secondes (lots rendus durables par `sync_data` avant d'être scellés), sa
clôture et sa purge. **Un index par lancement** : l'ancien n'est jamais
rouvert (réécrire un lot sous la même clé et le même nonce livrerait de quoi
forger des lots), il est renommé `index-AAAAMMJJ.avj` et le nouveau commence
par `index_opened`, qui cite son prédécesseur et son sceau final ; les index
tournés forment une chaîne. Pour qu'elle ne grossisse pas sans fin, la purge
retire le plus ancien index tourné quand toutes les sessions qu'il a vues
s'ouvrir sont purgées et parties, que la date de son nom a dépassé la
conservation **et au moins 365 jours** (quel que soit `journal.yaml`), qu'il
n'est pas celui que nomme la tête du trousseau, qu'il ne porte aucune alerte
(`head_mismatch`) et que la chaîne entière est saine (tête comprise) ; elle
note d'abord dans l'index courant `index_purged`, avec son identifiant et le
sceau final que son suivant cite. Un index noté mais resté sur le disque
(effacement refusé par un antivirus, plantage juste après la note), ou
plusieurs d'un même élagage, est reconnu à sa note, sans alerte, et réeffacé
à la purge suivante, sans seconde note, s'il se relit sous la clé, sans
altération, au sceau final que la note porte ; remis altéré ou d'un autre
sceau, il n'est pas reconnu et se signale « hors de la chaîne ». **Tout `head_mismatch`, comme toute autre alerte d'index,
suspend l'élagage entier** : rien n'est plus retiré, la chaîne regrossit d'un
petit fichier par lancement, jusqu'à la remise à zéro décrite plus bas. La vérification
n'accepte une chaîne qui s'arrête sur un index manquant que s'il est noté
ainsi, à ce sceau : la note est chiffrée et chaînée sous la clé, et qui ne la
détient pas ne peut pas en forger une pour couvrir une suppression. Une
session close n'est plus scellée à chaque minute : seule une session qui a
avancé depuis son dernier sceau en reçoit un neuf. Avec le trousseau,
la **tête** de cette chaîne (identifiant de l'index courant et son sceau) y
est rangée (compte `journal-index-head`) à chaque clôture de session, à
chaque rotation et à l'arrêt : un index supprimé ou raccourci pendant
qu'Avash était arrêté se voit, et l'ouverture suivante le consigne
(`head_mismatch`) avant de remplacer la tête.

**Ce qu'elle ne garantit pas**, sans détour :

- quiconque détient **à la fois le disque et la clé maîtresse** (trousseau
  ouvert, export et sa phrase) peut tout réécrire de façon cohérente ; aucun
  mécanisme purement local ne l'empêche, et l'ancrage externe (horodatage
  tiers) est un non-objectif ;
- avec le trousseau, les événements d'index postérieurs à la dernière tête
  rangée (ouvertures et sceaux depuis la dernière clôture de session, la
  dernière rotation ou le dernier arrêt propre) peuvent disparaître sans
  alerte ;
- **sous phrase de passe** (et en éphémère), il n'y a aucune ancre hors du
  disque : l'index courant coupé net sur une limite de lot (avec les sessions
  du dernier lancement), le tout premier `index.avj` supprimé, ou un retour
  en arrière de la chaîne (les index récents supprimés, un ancien renommé en
  `index.avj`) ne se voient pas ; ce qui se voit encore : un index tourné
  supprimé, raccourci ou hors de la chaîne, `index.avj` absent alors que des
  index tournés existent, et toute session connue de l'index que le disque
  n'a plus ;
- une **coupure de courant** peut laisser une fin de fichier remplie de zéros
  (le système a agrandi le fichier sans y écrire), ou un fichier vide si elle
  tombe pendant la création : la session se lit alors « altérée » et non
  « tronquée ». C'est une fausse alerte du côté prudent ; le dernier sceau
  noté dit jusqu'où la session était sur le disque ;
- `journal.yaml` n'est ni chiffré ni authentifié : un `journal.yaml` forgé
  peut faire effacer par Avash les sessions de plus de 30 jours (la
  conservation n'est jamais lue sous 30 jours). La trace de cette purge, elle,
  reste authentifiée dans la chaîne d'index pendant **au moins 365 jours** :
  l'élagage d'un index ignore `journal.yaml` en deçà d'un an ;
- **la mémoire d'échange et l'hibernation.** Les frappes, la sortie et les
  clés maîtresses ne vivent en clair qu'en mémoire, effacées à leur
  libération ; mais le système peut écrire cette mémoire sur le disque
  (swap, fichier d'hibernation) avant qu'Avash ne l'efface, et elle y reste
  en clair si ce disque ne l'est pas. Un mot de passe tapé, ou la clé du
  journal, se lirait alors sur un disque volé. Chiffrez la mémoire d'échange
  (swap chiffré, ou `zram`, qui reste en mémoire) et l'hibernation,
  ou mieux le disque entier (LUKS, BitLocker, FileVault) ;
- **sous Windows**, `keys.avk` et les journaux ne sont protégés que par les
  droits hérités du profil (`AppData\Local` n'est ouvert qu'à l'utilisateur,
  au système et aux administrateurs), sans ACL propre à Avash. Un `keys.avk`
  lu par un tiers ne livre les clés qu'au prix d'une recherche de la phrase,
  à 64 Mio d'Argon2id par essai : la longueur de la phrase est la défense.

**Renouveler la clé** fait écrire les sessions suivantes sous la clé neuve,
mais l'index du lancement en cours reste sous l'ancienne jusqu'à la
relance d'Avash (il ne se rouvre jamais sous une autre clé, voir plus haut) :
après une fuite, renouvelez, puis relancez Avash pour que l'index suive.
L'ancienne clé reste dans le jeu pour relire ; elle ne protège plus rien de
neuf une fois Avash relancé.

**La tête après un effacement voulu.** La tête de l'index reste dans le
trousseau quand on efface le dossier `journal-sessions/` : au lancement
suivant, l'index absent ne l'atteint plus, l'ouverture le consigne
(`head_mismatch`) et « Vérifier l'intégrité » le signale **pour toujours**
(un index qui porte cette alerte n'est jamais élagué, et sa présence suspend
tout élagage de la chaîne : aucun index, ni plus ancien ni plus récent, n'est
plus retiré). C'est voulu : rien ne
distingue cet effacement de celui d'un attaquant. Pour repartir de zéro en
connaissance de cause : quitter Avash, supprimer `journal-sessions/` **et**
l'entrée `journal-index-head` du service `avash` dans le trousseau
(Seahorse ou KWalletManager sous Linux, Gestionnaire d'identification sous
Windows, Trousseaux d'accès sous macOS), puis relancer. Garder l'entrée
`journal-keyring` permet de relire une sauvegarde des anciennes sessions ; la
supprimer aussi fait naître une clé neuve.

**`AVASH_TROUSSEAU`, une variable de test.** Elle remplace le trousseau du
système, et n'existe que pour les suites de tests ; un binaire publié la lit
aussi, et ne doit jamais la voir posée :

- `memoire` : un trousseau tenu en mémoire, vide à chaque lancement. Dans un
  binaire publié, les mots de passe enregistrés et le jeu de clés du journal
  meurent avec le processus, alors que les onglets se disent « actifs » et
  que la clé semble venir du trousseau : **toutes les sessions écrites
  deviennent illisibles à la fermeture**, sans alerte ;
- `panne` : chaque accès échoue, comme un Secret Service absent ; le journal
  demande alors la phrase de passe, ou passe en clé éphémère ;
- `oublieux` : chaque écriture est acceptée puis perdue ; le journal le voit
  en relisant le jeu qu'il vient de ranger, et se comporte comme en panne.

Qui peut poser une variable d'environnement au lancement d'Avash contrôle
déjà le compte (hors du modèle) ; la liste est écrite pour qu'un réglage de
test laissé dans un lanceur ou un service ne passe pas inaperçu.

**Une seule instance enregistre.** L'index tient un verrou exclusif sur
`journal.lock` : une seconde instance d'Avash **n'enregistre pas**, ses
onglets passent en alerte (« journal tenu par une autre instance d'Avash »)
et elle ne touche pas aux clés. Une session ouverte pendant que le trousseau
tarde (plus de 3 secondes, une boîte de déverrouillage restée ouverte) n'est
pas enregistrée non plus, et le dit. Dans aucun cas l'enregistrement
n'empêche une session de s'ouvrir ni ne retarde une frappe.

**Un disque plein** n'arrête rien : la session continue, l'onglet passe en
alerte, Avash réessaie au vidage suivant sans jamais écrire un lot neuf
derrière des octets partiels, et une note (« N events lost ») compte ce qui
a dû être jeté au-delà de 10 000 événements ou 64 Mio en attente.

**Le repérage des mots de passe tapés** est une heuristique, sans
intelligence artificielle, qui préfère marquer trop que pas assez. Une
saisie validée par Entrée dont le texte ne revient pas en écho au bout de la
ligne affichée, ou tapée à une invite reconnue (`password`, `passphrase`,
`mot de passe`, `passwort`, `contraseña`, `PIN`, suivie de `:`), est marquée
`secret` ; un mot de passe qu'Avash injecterait lui-même le serait d'office
(aucun chemin d'injection n'existe aujourd'hui). Limites connues :

- **faux négatifs** : un secret court (code PIN) tapé à une invite d'une
  langue non reconnue est pris pour une commande si, par coïncidence, la
  ligne affichée ou la première ligne qui suit l'Entrée se termine par les
  mêmes caractères (compteur, horloge) ; quelques caractères qui suivent
  Alt+[ ou Alt+Maj+O et forment exactement une touche de fonction, ou un
  signalement de focus (`I` ou `O` juste après Alt+[, dans le même
  événement), sont avalés comme touche ; une rangée repeinte en entier par
  ConPTY ou tmux remet à zéro l'âge de la ligne, et une invite repeinte qui
  finit par le code, collée au curseur, blanchit ce code tapé sans écho ;
  n'importe quelle sortie peut porter `OSC 133 ; C ; cmdline_url=`, par
  lequel un serveur hostile qui connaît le code le blanchit (comme il le
  pourrait par un écho) ;
- **faux positifs** (voulus) : une frappe en avance sur son écho ou corrigée
  avant lui, une édition au milieu de la ligne, la barre d'état de tmux qui
  se redessine, une touche envoyée sans Entrée à un programme qui dessine
  sur l'écran normal (le `q` qui quitte `top`, tranché comme un secret d'un
  caractère à l'invite suivante) ou dans l'écran alterné (le `q` qui quitte
  `less`, tranché quand l'écran alterné est rendu), le `q` qui quitte `less`
  **dans tmux**, collé à la commande tapée ensuite (tmux redessine le volet
  sans rendre l'écran alterné ni annoncer d'invite), et un repeint par
  positionnement absolu que le détecteur ne sait pas rattacher à la ligne
  tapée ; sous fish, la commande qui suit un code tapé à une invite
  inconnue (`read -s -P 'Clé : '`) part de la doc client : fish demande la
  position du curseur à cette invite, et la réponse du terminal (`CSI l;c
  R`) a les octets de Maj+F3, qui rendent le texte du code inconnu ;
- **positionnement absolu, depuis la 0.18.1** : les serveurs SSH Windows
  (ConPTY) posent chaque invite par `CSI l;1 H` et PSReadLine repeint la
  ligne tapée par `CSI l;c H` ; tmux pose son invite par `CSI 1;1 H`. Tout
  texte dessiné après un positionnement était exclu de l'écho, et presque
  toutes les commandes PowerShell et cmd.exe sortaient de la doc client. Le
  détecteur suit désormais la rangée de la ligne affichée : un
  positionnement sur la même rangée (ou, rangée inconnue, à une colonne au
  delà de la première et au plus juste après la ligne affichée) ramène la
  ligne à cette colonne ; sans frappe en cours, une colonne dite sur une
  autre rangée commence une nouvelle ligne (l'invite) ; sinon, pendant une
  saisie, le texte est dessiné ailleurs (barre d'état, message du noyau) et
  n'est jamais un écho. Ce qui manque à gauche d'une colonne est comblé par
  des NUL, qu'aucune frappe ne produit. Seul du texte dessiné par le serveur
  **depuis le début de la saisie** peut finir la ligne, en écho direct comme
  en écho tardif (revue de sécurité de la 0.18.1 : un positionnement par
  colonne gardait à gauche du curseur une invite qui montrait déjà le code,
  « Code 4242 : », et un `4242` tapé sans écho passait pour son écho) ; un
  code tapé sans écho, ou
  en étoiles (`Read-Host -AsSecureString`), reste un secret, invite connue
  ou non (vérifié sur des sessions ConPTY enregistrées, PowerShell 5.1 et
  cmd.exe) ;
- **l'écran alterné reste jugé** (décision de sécurité de la 0.18.1) :
  ce qu'on tape pendant qu'une application plein écran tient l'écran
  alterné (vim, less, htop, et surtout tmux et screen, qui y font tourner le
  shell entier) est jugé comme ailleurs : un `read -s` ou un `sudo` dans
  tmux est marqué. Une version de travail de la 0.18.1 ne jugeait plus
  l'écran alterné, ce qui éteignait le repérage pour tous les utilisateurs
  de tmux ; elle n'a pas été publiée. Le défaut qu'elle visait (le `q` qui
  quitte `less` restait en tête de la commande suivante, qui partait en
  secret, puis toutes les autres) est corrigé autrement : quand l'écran
  alterné est pris ou rendu, ce qui a été tapé et n'est pas encore jugé est
  tranché tout de suite (sans écho vu, c'est un secret), et la ligne repart
  de zéro ; le modèle des documents clôt la ligne au même endroit. Un
  secret tapé tout entier dans l'écran alterné garde les règles qui
  cherchent son texte (une commande qui finit par lui, une sortie qui le
  montre plus tard), mais un texte inconnu (flèches de `less`, réponse du
  terminal à vim) ne retire pas la commande tapée ensuite au shell : ce que
  l'écran alterné montre n'entre dans aucun document (la commande est
  résumée, « Application plein écran »), sa ligne est close quand l'écran
  alterné est rendu, et aucune commande n'y est notée qui pourrait être la
  sienne. Le modèle suit l'écran alterné avec le même analyseur que le
  détecteur, d'une sortie à l'autre : une bascule coupée entre deux blocs
  (`ESC [ ? 10` puis `49 l`) ne les fait plus diverger, ce qui accordait
  l'exception à un secret tapé au shell après la sortie de l'écran alterné.
  Un serveur peut annoncer l'écran alterné à tort, mais il reçoit déjà tout
  ce qui est tapé ;
- **la ligne qu'un CR a quittée** ne revient (fish, `CR` puis `CSI n C`)
  que si l'avance suit le CR immédiatement, si rien ne l'a effacée entre
  les deux (`CSI K`, positionnement absolu), et si elle portait, à gauche
  du curseur, du texte dessiné depuis la dernière frappe (relecture adverse
  de la 0.18.1 : une invite qui montrait déjà le code attendu, suivie de
  `CR CSI 12 C`, blanchissait un code tapé sans écho) ;
- **ce qui blanchit une ligne, depuis la 0.18.1**, en plus de son écho en
  bout de ligne : son écho de part et d'autre d'un repli de ligne
  (readline et zsh replient une commande plus large que le terminal par une
  espace suivie d'un retour chariot), et, sous fish 4, la ligne de commande
  que le shell joint à son marqueur de lancement (`OSC 133 ; C ;
  cmdline_url=…`), si elle est exactement celle qui a été tapée. Les deux
  viennent du serveur, comme l'écho : ils ne blanchissent que ce qu'un
  serveur pourrait de toute façon faire passer pour un écho. Une invite du
  shell (OSC 133 `A`, `B`, `D`) clôt la ligne en cours comme une Entrée,
  verdict différé compris : elle ne blanchit rien.
  Jusqu'à la 0.18.0, fish aussi : il replace son curseur par un retour
  chariot suivi de `CSI n C`, que le repérage prenait pour un effacement, et
  fish 4 interroge le terminal à chaque invite (couleur, position,
  attributs), dont les réponses comptaient comme tapées devant la commande.
  Toutes ses commandes étaient marquées. Les réponses ne sont avalées que
  sous leurs formes exactes, sans texte libre (chiffres, `;`, et chiffres
  hexadécimaux d'une couleur) : un code fait de chiffres tapé juste après
  Alt+[ ou Alt+] sous l'une de ces formes le serait aussi, comme une touche
  de fonction. Les sessions de cette version
  gardent ces marques, et leurs étapes restent retirées des documents ;
  l'en-tête de chaque document dit combien d'étapes il omet.

Le journal lui-même ne masque rien : il garde le texte, chiffré. Ce sont
les documents qui se servent de ces marques, et qui refont le repérage à la
génération (voir « Les documents tirés du journal »).

**L'export asciicast** (menu du terminal) relit le journal de l'onglet. Sans
les frappes, il écrit un `.cast` **en clair** : tout ce qui s'est affiché y
figure, y compris un secret affiché (`cat .env`, un mot de passe réaffiché
par un programme), et l'interface le dit avant d'écrire. Avec les frappes,
mots de passe compris, il ne sort que dans une **archive zip chiffrée en
AES-256** (WinZip AE-2), lisible par 7-Zip, PeaZip ou le gestionnaire
d'archives de GNOME, mais ni par l'Explorateur de Windows ni par l'Utilitaire
d'archive de macOS. Ce format, choisi pour qu'un auditeur l'ouvre sans Avash,
dérive sa clé par PBKDF2-HMAC-SHA1 à 1 000 tours, que la norme fixe et
qu'une carte graphique essaie par milliards à l'heure : la phrase est la
seule barrière. Elle exige donc **16 caractères au moins** (contre 12 pour
les clés du journal, dérivées par Argon2id), et Avash propose une **phrase
forte** de 120 bits tirée du générateur du système, montrée une seule fois.
Elle traverse la page une fois pour être affichée ; la copie qu'on en fait
quitte le presse-papiers au bout de 45 secondes, s'il la contient encore (ce
que vous avez copié depuis n'est jamais effacé). Un historique du
presse-papiers du système (Windows, KDE Klipper) peut en garder une trace :
désactivez-le, ou recopiez la phrase à la main. Les phrases de
passe saisies arrivent elles aussi de la page, seul chemin qui existe, et
sont aussitôt tenues dans des tampons effacés côté natif.

### Les documents tirés du journal : procédure, doc client, audit

Depuis la phase 2 du journal de session, la fenêtre « Générer une doc »
(Paramètres › Journal des sessions, ou la palette) tire des sessions
choisies sur une période trois documents en Markdown, sans intelligence
artificielle et sans rien envoyer hors du poste. Une procédure et une doc
client sont faites pour être remises à quelqu'un ; l'audit est la preuve
complète. Le PDF viendra avec la phase 4 ; les bureaux RDP et VNC avec la
phase 3.

**Ce que chaque document contient.**

- **Procédure** : une section par machine dans l'ordre de sa première
  activité, une étape par commande (sous le repère posé par `Ctrl+Maj+M`
  qui la précède), sa sortie entière (tronquée à 20 lignes si « Sorties
  complètes » est décochée), le répertoire annoncé par le serveur. Le
  nettoyage, coupé par défaut pour la procédure, retire les fautes de frappe
  suivies de leur correction et les doublons, et met dans « Problèmes
  rencontrés » une commande en échec sans reprise ; coupé, tout reste à sa
  place, dans l'ordre. En option, la **procédure réutilisable**
  remplace les hôtes, alias, adresses IP et utilisateurs par `<SERVER_1>`,
  `<IP_1>`, `<USER_1>`…, avec la table de correspondance en tête : cette
  table remet dans le document les noms qu'elle remplace.
- **Doc client** : le même nettoyage, sans les commandes de pure
  consultation (`ls`, `cd`, `cat` sans redirection…), sorties tronquées à
  5 lignes. Elle ne s'écrit qu'après l'écran de relecture (plus bas).
  Elle n'accepte jamais les mots de passe en clair.

**La procédure contient par défaut les mots de passe en clair.** C'est le
choix explicite du mainteneur (30 novembre 2026), fait après exposé du
risque : la case « Inclure les mots de passe (en clair) » est cochée, la
procédure garde alors les étapes qui touchent un secret, ne masque pas les
sorties et liste les secrets tapés, comme l'audit, mais dans un fichier
Markdown **en clair** sur le disque (0600 sous Unix, `create_new`, dans le
dossier choisi par la boîte native), lisible par quiconque y accède. **Ce
qui passe en clair n'est pas que les mots de passe tapés** (relecture
adverse de la 0.18.1) : les secrets injectés (mots de passe du trousseau,
snippets secrets), les jetons et mots de passe écrits dans les commandes
(le masquage des commandes est coupé) et les secrets affichés dans les
sorties y sont aussi ; la case, la boîte et la documentation le disent. Une
boîte **native** le rappelle et le fait confirmer à chaque génération : un
script de la page ne peut pas l'accepter seul, ni relire une telle
procédure (son aperçu passerait par la page, qui ne voit jamais un secret
en clair ; le natif refuse). Le natif refuse aussi, **avant** toute boîte,
une demande de mots de passe en clair pour la doc client ou l'audit : une
requête forgée ne fait pas paraître la confirmation. « Réutilisable » et
les mots de passe en clair restent combinables (décision du mainteneur) ;
cochés ensemble, la boîte ajoute que les hôtes, adresses et utilisateurs
sont remplacés par des marques, mais pas les secrets. La suite bout en
bout, qui ne pilote aucune boîte native, la passe sous
`AVASH_E2E_DOSSIER_DOC`, variable de test qu'un binaire publié ne doit
jamais voir posée : la même variable passe la boîte du dossier **et** cette
confirmation. Séparer les deux derrière une fonctionnalité cargo absente
des binaires publiés a été étudié et écarté pour la 0.18.1 : la suite bout
en bout Linux joue le binaire release ordinaire (celui de `./check.sh`),
et une telle fonctionnalité demanderait une construction de plus dans
trois jobs, la couverture et le poste local, sans protéger davantage :
qui peut poser une variable d'environnement d'Avash peut aussi y charger
du code (`LD_PRELOAD`, `DYLD_INSERT_LIBRARIES`), et l'écriture laisse un
avertissement dans les traces. **Pour une procédure sans
mots de passe, décochez la case** : tout ce qui suit (« Ce qui ne sort
jamais ») s'applique alors. Par défaut aussi, la procédure n'est pas
nettoyée (case « Nettoyer ») et ses sorties sont entières (case « Sorties
complètes ») ; la doc client est nettoyée et tronquée.
- **Audit** : tout, dans l'ordre, sans nettoyage, **secrets en clair**
  compris (les mots de passe tapés sont listés à part), sous un
  avertissement en tête. Il ne sort que dans une archive chiffrée.

Une session tronquée ou altérée reste dans les documents, signalée en tête
de sa section : un document ne fait pas d'une session abîmée une session
intacte.

**Les couleurs (case « Couleurs », procédure par défaut, 0.18.1).** Une
sortie colorée sort en bloc HTML `<pre>` : seules la couleur du texte (SGR
30 à 37, 90 à 97, `38;5;n`, `38;2;r;g;b`) et le gras sont rendus, le reste
des séquences est retiré comme avant. Le masquage passe d'abord sur le
**texte brut**, avec les mêmes règles ; les couleurs sont ensuite reposées
sur le texte masqué en ne gardant que le début et la fin restés identiques :
un masque `••••` ou une marque `<SERVER_1>` n'a jamais de style et n'est
jamais coupé par un changement de couleur. Un style ne porte qu'une couleur
calculée par Avash (`#rrggbb`) et un gras, jamais du texte du serveur. Le
texte est échappé (`&`, `<`, `>`, `"`, `'`), un caractère de contrôle n'y
passe pas (cible cargo-fuzz `journal_couleurs`), et un bloc `<pre>` ne se
ferme qu'à une ligne `</pre>`, qu'une sortie échappée ne peut pas écrire.
GitHub retire les attributs `style` : la sortie y reste lisible, sans
couleurs. L'audit n'a pas de couleurs.

**Ce qui ne sort jamais de la doc client, ni de la procédure sans mots de
passe**, fermé par défaut (chaque étape retirée est comptée dans l'en-tête,
« Étapes omises ») :

- une commande dont la ligne touche un secret tapé. Les plages sont celles
  du journal **et** celles que la génération recalcule en rejouant le
  repérage sur les frappes et la sortie relues : un mot de passe tapé juste
  avant un plantage, dont le verdict n'a jamais été écrit, est retiré quand
  même. Une commande qui montre le texte d'un secret (réaffiché par
  `history`) part aussi, et un faux positif du repérage retire une commande
  légitime : c'est voulu ;
- les secrets écrits dans une commande (règles du journal des commandes,
  plus haut) et ceux qu'une sortie affiche : `NOM=valeur` et `nom: valeur`
  quand le nom évoque un secret, jetons au format connu (GitHub, GitLab,
  AWS, Slack, Stripe, Google, Vault, JWT…), blocs de clé privée PEM,
  OpenSSH et PuTTY, en-têtes `Authorization`, mot de passe d'une URL,
  `.netrc`, `.pgpass`, scalaires YAML d'un nom secret, y compris coupés par
  le retour à la ligne du terminal. Le titre d'un repère et le répertoire
  passent par les deux masques ; un repère dont le titre montre un secret
  garde sa place, titre remplacé par « titre masqué ».

**Le masquage est une heuristique, et il a des limites.** Il reconnaît des
formes, pas une intention : un secret passé sans nom qui le désigne
(argument positionnel, `echo motdepasse | sudo -S …`), un mot de passe dans
un format maison ou dans une langue que les noms ne couvrent pas peut rester
en clair. Ce qui a été corrigé aux deux vagues de la revue finale de la
phase 2 n'en fait plus partie :

- une commande passée à un programme qui l'exécute (`ssh hôte '…'`,
  `sh -c`, `bash -c`, `su -c`, `sudo sh -c`, `eval`) se masque comme une
  commande. Une chaîne simple (`'…'`, ou `"…"` sans échappement) se masque
  en place, jusqu'à quatre niveaux d'emboîtement (au-delà, elle part
  entière). Toute autre écriture (segments collés `'a'"b"c`, `'\''`,
  `$'…'`, guillemet ouvert en milieu de mot ou jamais fermé, texte collé
  après le guillemet fermant) est lue pour sa **valeur pour le shell** ; si
  cette valeur cache un secret, le mot entier part ;
- une chaîne laissée ouverte à la fin d'une ligne de sortie (historique ou
  `set -x` coupé par le terminal après un lanceur, valeur secrète entre
  guillemets coupée) est masquée sur les lignes suivantes jusqu'au guillemet
  qui la ferme (32 lignes au plus) ;
- le programme derrière l'affectation d'un chemin en tête de commande
  (`COMMAND=/usr/bin/mysql -p…` des journaux de `sudo`) est reconnu ;
- une ligne de sortie se lit de trois façons (shell, prose où l'apostrophe
  entre deux lettres n'ouvre rien, prose coupée aux opérateurs :
  `it's down;mysql -p…`), et l'on masque l'union ; après un `=`,
  l'apostrophe est une vraie chaîne (`PASS=a'b c'`) ;
- `htpasswd -b` suivi d'une redirection ; un en-tête de clé privée coupé
  entre deux lignes ;
- un mot de passe coupé par le retour à la ligne du terminal : la suite est
  masquée jusqu'au premier blanc, ou jusqu'au guillemet fermant si la valeur
  est entre guillemets.

Ce que les bancs couvrent, exactement : des mots de passe de 12 à 31
caractères tirés sur l'ASCII imprimable **sans espace**, coupés à chaque
position dans des sorties logfmt, YAML, `sshpass`, `.env`, `export`,
`mysql -p`, et entre guillemets (YAML, `.env`, JSON compact, le guillemet
lui-même exclu des tirages) : aucune fuite sur 608 391 coupures ; des
**phrases de passe à espaces** entre guillemets (YAML, `.env`, `export`,
JSON, `mysql -p'…'`) : aucune fuite sur 63 314 coupures (4 989 avant la
vague 2). Un mot de passe à espaces **sans** guillemets n'est pas couvert :
pour le shell comme pour le lecteur, ses mots suivants sont d'autres mots.
Le coût assumé : après une ligne pleine masquée, le premier mot de la ligne
suivante part (un JSON compact, toute la ligne), et une valeur secrète entre
guillemets jamais fermée emporte les lignes qui suivent jusqu'au guillemet.

Les vagues 2 et 3 ajoutent, sans les ranger parmi les limites : une ligne
qui commence par un guillemet orphelin (fin d'une chaîne sur plusieurs
lignes, guillemet égaré) se lit aussi guillemets blanchis ; les mots d'une
commande `ssh` recollés par le shell distant (`ssh h "my"'sql' -p…`) se
relisent ensemble ; une chaîne n'est poursuivie sur la ligne suivante
qu'après un lanceur, après la valeur secrète entre guillemets elle-même ou
au bout d'une ligne pleine, jamais pour une apostrophe de prose.

**Limites connues, non corrigées** (rares, écrites pour qu'on ne les
croie pas couvertes) : un espace échappé dans un mot de `ssh`
(`ssh h mysql\ -p…`) ; les échappements hexadécimaux ou octaux de `$'…'`
(`\x20`), les chaînes `$"…"` et le contenu des accents graves ; une chaîne
passée à `watch`, `tmux`, `screen`, `echo` ou un autre programme qui
n'exécute pas forcément ce qu'on lui donne ; une sortie qui cite une
commande sans lanceur (`Error: can't run "mysql -p…"`) ; un mot de passe
d'URL qui contient un `@`, un `/` ou un `"` non encodés ; un mot de passe de
`htpasswd -b` qui contient un opérateur du shell sans guillemets ;
`COMMAND=mysql -p…` sans chemin, ou `COMMAND=…` qui n'est pas en tête de
commande (le journal de `sudo` écrit le chemin absolu en tête de son
champ, c'est ce cas-là qui est couvert) ; entre apostrophes, seules les
apostrophes échappées `''` (YAML), `'\''` et `'"'"'` (shell) sont reconnues
comme intérieures, sur une ligne comme d'une ligne à l'autre (une autre
façon de recoller la chaîne, `'…'$'…'` par exemple, la ferme au premier
guillemet) ; la poursuite d'une valeur secrète entre
guillemets se décide par la place du guillemet ouvert dans la ligne, et
quand un autre secret masqué la précède, elle a lieu par défaut. Le texte que le serveur affiche (sortie, répertoire
annoncé par OSC 7) n'est pas fiable : un serveur hostile peut cacher ou
déguiser ce qu'il veut, et le répertoire n'est jamais employé comme chemin
local, seulement affiché. Le masquage en fait trop plutôt que pas assez
(`•••• saved to disk`), mais rien ne garantit qu'il prend tout.

**L'écran de relecture est le dernier filet.** Avant la doc client, Avash
montre chaque élément qui va sortir, étape, repère, répertoire et problème,
**déjà masqué** : la page ne reçoit jamais rien d'autre. On en retire d'un
clic ce qui ne doit pas sortir. Le natif refuse une doc client sans
l'empreinte d'un aperçu qu'il a calculé : il ne sait pas si l'écran a été
lu, seulement que l'aperçu des mêmes sessions, avec les mêmes options, a été
calculé et rendu à la page ; il refuse aussi si les sessions ont changé
depuis (une session encore ouverte qui a écrit) : les éléments retirés
pourraient alors viser d'autres étapes. La procédure passe par le même écran
et la même empreinte quand la case « Relire la procédure » est cochée ;
sinon, relisez son `.md` avant de la remettre, il est fait pour être lu et
retouché.

**Une session encore ouverte** dans un onglet est vidée sur le disque avant
l'aperçu et avant la génération (la file de l'onglet tient jusqu'à quelques
secondes de frappes et de sorties), et le document la dit « en cours », pas
« tronquée ». Un vidage refusé (disque plein) refuse le document. Les
sessions se choisissent sur l'index avant tout déchiffrement, se lisent une
à une et sont libérées dès leurs étapes faites ; une sélection de plus de
64 Mio de journal est refusée. Une session altérée n'est dite que par un
motif fixe et traduit, jamais par la raison brute, qui peut porter un chemin
local.

**L'audit ne sort que chiffré.** Il est construit en mémoire et écrit dans
une **archive zip AES-256 (WinZip AE-2)**, jamais dans un dossier, sans
aucun fichier en clair sur le disque. La phrase de l'archive compte
**16 caractères au moins**, ou c'est une **phrase forte** de 120 bits
qu'Avash tire au hasard et montre une seule fois ; elle n'est jamais
retenue. La raison est celle de l'export asciicast avec les frappes
(plus haut) : ce format dérive sa clé par PBKDF2-HMAC-SHA1 à 1 000 tours,
la phrase est la seule barrière. L'archive s'ouvre avec 7-Zip, PeaZip ou
le gestionnaire d'archives de GNOME, pas avec l'Explorateur de Windows ni
l'Utilitaire d'archive de macOS. L'audit n'a pas d'aperçu : rien de son
contenu ne passe par la page.

**L'écriture.** Les chemins viennent des boîtes natives, jamais de la page
(contrat K13). La procédure et la doc client prennent chacune un dossier
neuf sous le dossier choisi (`-2`, `-3`… si le nom est pris), leurs
fichiers naissent par `create_new` en 0600 dans des répertoires 0700 :
rien n'est jamais écrasé. Les noms sont assainis, et ceux des images ne
peuvent sortir de `images/`. Les sessions sous clé éphémère ne se
documentent que pendant le lancement qui les a écrites.

**Les mentions de protection et de classification** suivent l'IGI 1300 du
9 août 2021 (§ 7.1.2 et annexe 37) et l'II 901, appliquée aux fichiers
bureautiques par le guide ANSSI-PG-075 : timbres en SVG, rouges, Spécial
France en bleu, en tête du document et le niveau rappelé à la fin.
Aucune mention n'est posée par défaut, pour aucun document (décision du
mainteneur du 30 novembre 2026 ; la **Diffusion Restreinte** l'était pour la
procédure et l'audit, elle reste au choix) ; un texte libre (« Confidentiel
client », TLP…) de 60 caractères au plus est rendu comme un timbre rouge.
**Secret** et **Très Secret** ne sont proposés qu'une fois le réglage
« Timbres de classification » allumé dans les Paramètres, après un rappel
à confirmer : ces timbres sont réservés aux personnes autorisées, et une
information classifiée ne se traite que sur un système homologué pour son
niveau. **Avash et ce poste ne le sont pas.** Le natif refuse une
classification tant que le réglage est éteint, quoi que la page envoie,
et refuse un document qui cumulerait classification et protection ; un
document classifié reçoit les champs de première page (échéance, autorité
émettrice, auteur, date d'émission, numéro d'enregistrement, et en Très
Secret exemplaire, nombre d'exemplaires et référence). **Spécial France**
seul est refusé : il complète un niveau de classification ou la Diffusion
Restreinte. Le natif borne ces champs, le titre et l'auteur à 200
caractères, refuse dans les champs du timbre les caractères de contrôle, les
contrôles bidirectionnels (U+202A à U+202E, U+2066 à U+2069, U+200E,
U+200F, U+061C : ils retournent à l'affichage le texte qui suit) et les
non-caractères U+FFFE et U+FFFF, et les neutralise partout ailleurs dans le
document (texte, blocs de code, SVG).

**Une mention ne protège rien par elle-même.** Le timbre est une
étiquette, pas un chiffrement ni un contrôle d'accès : le `.md` qui le
porte se lit, se copie et se transmet comme n'importe quel fichier, et
quiconque peut retirer l'image ou la ligne. Ce qui protège un document,
c'est l'endroit où on le range et à qui on le remet ; un timbre de
classification posé sur un poste non homologué ne rend pas ce poste apte
à traiter l'information qu'il désigne.

### Les mots de passe ne traversent pas l'interface

Le mot de passe d'un bureau enregistré est lu par le cœur natif au moment de la
connexion. L'interface ne le demande pas au trousseau et ne le reçoit jamais :
elle interroge seulement son existence. Le volet SSH procède ainsi depuis
toujours ; le volet RDP rapatriait le secret dans la webview, où il séjournait
toute la durée de l'onglet.

### La mémoire des onglets ne garde aucun secret

Au lancement, l'accueil propose de rouvrir les onglets de la dernière fois
(`<config>/avash/onglets.json`, écrit atomiquement en 0600). Un hôte déclaré y
figure par son alias, un bureau enregistré par son identifiant, et depuis #189
une connexion directe par son seul protocole, hôte, port et utilisateur, au
plus huit, et seulement une fois la connexion établie. Jamais un mot de passe,
un chemin de clé ni une phrase de passe ; une adresse qui porte « @ » ou un
blanc, un utilisateur qui porte « : » (l'écriture `alice:motdepasse@srv`)
sont refusés par le formulaire, par la mémoire du front et par le cœur.
Le front recopie quatre champs nommés (jamais la cible entière, qui garde le
mot de passe en mémoire pour la reconnexion), et le cœur n'a de champ que pour
eux, si bien qu'un secret envoyé par erreur est écarté avant l'écriture ; un
test le vérifie de chaque côté. Rien ne se reconnecte seul : « Rouvrir » est un
geste, puis chaque connexion directe redemande son mot de passe dans la boîte
qui dit la cible entière, port compris.

### Authentification par PAM : ce à quoi nous répondons, et ce à quoi nous refusons de répondre

Quand un serveur confie l'authentification à PAM (`keyboard-interactive`), il
pose des questions et le client y répond. Avash répond avec le mot de passe déjà
saisi **uniquement aux invites masquées** — celles dont la réponse ne s'affiche
pas, c'est-à-dire un mot de passe.

Une invite **en clair** n'est pas un mot de passe : c'est un code à usage unique,
une question de sécurité, un choix de second facteur. Y envoyer le mot de passe
le livrerait tel quel au serveur, qui l'afficherait, et n'aboutirait pas. Avash
renonce alors en citant l'invite, plutôt que de tenter à l'aveugle.

L'authentification à plusieurs facteurs n'est donc **pas encore prise en
charge** — c'est une limite connue, pas un oubli silencieux.

### NLA exigé par défaut, repli vers TLS seul sur décision explicite (RDP)

C'est le serveur qui choisit le protocole de sécurité parmi ceux que le client
annonce. Annoncer `PROTOCOL_SSL` revient — la documentation d'IronRDP le dit mot
pour mot — à lui signifier qu'on **accepte de renoncer à NLA**. Un serveur
répondant « SSL seul » fait alors sauter CredSSP, et le mot de passe part dans le
*Client Info PDU*, sans authentification mutuelle du serveur.

Par défaut, Avash n'annonce que `HYBRID` : un serveur incapable de NLA fait
échouer la négociation. C'est au **premier contact** — le seul moment où
l'épinglage ci-dessous ne protège pas encore — que cette différence compte le
plus.

Certains serveurs légitimes n'offrent pourtant pas NLA (un xrdp dont le module
PAM n'est pas configuré, par exemple). Quand la négociation échoue pour cette
raison — refus explicite du serveur ou coupure brutale pendant l'échange —
l'interface le signale et propose **« Se connecter sans NLA »**, précédé d'un
avertissement. Sur accord de l'utilisateur, ce choix est retenu **pour ce seul
bureau** (`sans_nla: true` dans `~/.config/avash/rdp.yaml`) : le processus reçoit
alors `--sans-nla` et annonce `HYBRID` **et** `SSL`, laissant le serveur choisir
— NLA reste préféré s'il sait le faire. Le repli ne porte donc que sur le
premier contact, et l'épinglage TOFU (section suivante) reste actif dans tous les
cas : ce n'est que l'authentification mutuelle CredSSP du premier échange qui est
abandonnée, pas la vérification de la clé du serveur.

Pour rétablir l'exigence de NLA sur un bureau, retirer la ligne `sans_nla: true`
qui le concerne dans `rdp.yaml` : aucun élément d'interface ne le fait
aujourd'hui.

### Sécurité RDP standard : un mode dégradé, sur décision explicite

Certains serveurs ne proposent ni TLS ni NLA, seulement la sécurité d'origine
de RDP (MS-RDPBCGR §5.3) : un échange de clé RSA, puis RC4. Le cas le plus
courant n'est pas un choix de l'administrateur : un xrdp Debian ou Ubuntu
réglé sur `security_layer=negotiate` tourne sous l'utilisateur `xrdp`, sa clé
privée (`/etc/xrdp/key.pem`, la clé « snakeoil » du paquet `ssl-cert`) n'est
lisible que du groupe `ssl-cert`, auquel `xrdp` n'appartient pas. TLS n'y
démarre jamais, son journal le dit (`Cannot read private key file …
Permission denied`), et il retient l'ancienne sécurité pour toute connexion.
Le remède est côté serveur (`adduser xrdp ssl-cert`, redémarrer xrdp), mais
on n'a pas toujours la main sur le serveur : Avash sait donc parler cette
sécurité (ticket #212), en la traitant pour ce qu'elle est.

**Ce que ce mode ne protège pas.** Rien ici ne peut le réparer, et la boîte
de consentement le dit dans ces termes :

- **le serveur n'est pas authentifié.** Sa clé RSA voyage en clair, dans un
  « certificat » que n'importe qui peut fabriquer (le certificat propriétaire
  est signé par une clé privée publiée dans la spécification). Quelqu'un placé
  sur le réseau au **premier contact** peut se faire passer pour le serveur,
  recevoir le mot de passe et relayer toute la session ;
- **le chiffrement est faible.** RC4 a des biais connus, la clé RSA des
  serveurs Windows et des anciens xrdp ne fait que 512 bits (factorisable à
  peu de frais : une capture passive suffit alors à relire la session), et il
  n'y a pas de confidentialité persistante ;
- **l'intégrité est faible.** La signature des paquets (MD5 et SHA-1 sur une
  clé partagée) ne couvre ni leur ordre ni leurs en-têtes.

**Ce qu'Avash fait pour que ce mode ne serve que là où il est inévitable :**

- *refus par défaut, et une question que la page ne peut pas répondre.* Le
  processus RDP remonte un marqueur (`[AVASH_RDP_SECURITE_STANDARD]`) ; la
  question se pose dans une **boîte native**, côté Rust, comme le
  consentement à recevoir des fichiers. La page peut demander la boîte, pas
  y répondre : ni l'hôte, ni le texte, ni la réponse ne viennent d'elle, et
  l'accord reste dans le processus natif (par « hôte:port » et utilisateur,
  deux minutes, une seule ouverture). `rdp_open` n'accepte aucune option de
  la page pour ce mode, et aucune commande n'inscrit l'accord dans une
  fiche. Un script de la webview ne peut donc pas lancer un bureau en RC4.
  Seul un clic sur « Se connecter quand même » consent : le bouton d'Entrée
  est « Ne pas se connecter », et Échap comme la fermeture de la fenêtre
  renoncent. Pour un bureau enregistré, une seconde boîte demande s'il faut
  retenir l'accord (« Toujours pour cet hôte »). Cet accord est distinct de
  « sans NLA » et de « TLS hérité » : aucun n'en donne un autre. (Ces deux
  derniers gardent une boîte de la page : même limite qu'avant, à traiter à
  part) ;
- *jamais d'abaissement.* L'offre initiale reste NLA (plus TLS si « sans
  NLA » a été accepté). La sécurité standard n'est demandée qu'après que le
  serveur l'a retenue de lui-même, et après une **sonde** : une négociation
  X.224 qui offre TLS, NLA et NLA étendu, sans aucun identifiant, pour
  vérifier qu'il la retient encore. Un serveur qui répond TLS ou NLA à la
  sonde reçoit la question « sans NLA », jamais RC4, y compris sous un accord
  mémorisé ; une sonde qui échoue donne la même question, jamais RC4 ;
- *un hôte connu en TLS n'est jamais rejoint en RC4.* Si `rdp_known_hosts`
  porte pour cet hôte l'empreinte d'un certificat TLS et qu'il prétend ne
  parler que la sécurité standard, c'est soit un serveur qui a changé, soit
  quelqu'un qui intercepte pour faire accepter un chiffrement faible. La
  connexion est refusée **sans que la question soit posée**, accord ou non,
  et le message demande de vérifier le serveur par un autre moyen avant de
  toucher au fichier de confiance ;
- *clé du serveur épinglée, à part.* L'empreinte de sa clé RSA est mémorisée
  dans `rdp_known_hosts` sous la même entrée « hôte:port » qu'un certificat
  TLS, mais préfixée `rsa:` : le fichier dit quelle sorte de confiance un
  hôte a reçue, et les deux ne se confondent pas. Elle l'est avant tout
  envoi du mot de passe. Ensuite, une clé différente fait refuser la
  connexion, sans rien réécrire. Un serveur réparé, qui passe de RC4 à TLS,
  est refusé lui aussi tant que l'ancienne épingle est là, mais le message
  le dit pour ce que c'est (« propose maintenant TLS », pas « le certificat
  a changé ») et explique comment retirer la ligne `rsa:` ;
- *l'accord est lié à cette clé.* Avant de poser la question, le processus
  RDP lit la clé du serveur : l'accord donné dans la boîte ne vaut que pour
  elle, et seul cet accord-là, donné à l'instant et accompagné de cette clé,
  autorise un premier contact. Sans clé lue, la boîte ne s'ouvre pas, et le
  processus RDP n'épingle rien sous un accord qui n'en porte pas.
  **Ce que cette lecture envoie avant tout accord**, à un serveur qui n'est
  pas authentifié : une requête X.224 puis une requête MCS (Connect
  Initial), après quoi la connexion est abandonnée. Elles portent le nom de
  client `avash-rdp` (constant), un témoin `mstshash=avash` (constant), la
  version du protocole, la taille d'écran demandée, la disposition et le
  type du clavier, et les capacités annoncées. Elles ne portent ni le nom
  d'utilisateur, ni le mot de passe, ni le nom du poste, et aucun canal
  n'y est annoncé. (La première tentative ordinaire, elle, a déjà envoyé le
  nom d'utilisateur dans son témoin, comme pour toute connexion RDP.) Un accord **mémorisé** ne vaut que si une
  épingle `rsa:` existe pour l'hôte et concorde : sans elle (ligne retirée,
  fichier perdu, fiche recopiée ailleurs), la question est reposée, et
  jamais une clé nouvelle n'est épinglée sous un accord mémorisé. « Toujours
  pour cet hôte » ne s'inscrit dans la fiche (`securite_standard: true`
  dans `rdp.yaml`) qu'une fois la session réellement ouverte sous cette clé,
  sur l'annonce du processus RDP ;
- *une clé courte se dit.* En dessous de 1024 bits (512 pour le certificat
  propriétaire d'un Windows), la boîte dit que le trafic enregistré pourra
  être déchiffré plus tard, mot de passe compris, et que l'épinglage n'y
  change rien ;
- *RC4 à 128 bits seulement.* Le client n'annonce que cette méthode. Un
  serveur qui impose 40 ou 56 bits (`crypt_level=low` ou `medium` sur xrdp),
  aucun chiffrement (`none`), un niveau où il ne chiffre pas ce qu'il envoie,
  ou la variante FIPS (3DES, que nous n'avons pas pu éprouver et ne livrons
  donc pas), est refusé avec le réglage à changer ;
- *en session,* toute donnée reçue en clair ou dont la signature est fausse
  ferme la connexion. Seule exception, l'échange de licence du début, que
  les serveurs envoient en clair : dès la première donnée chiffrée du
  serveur, plus rien n'est admis en clair, même sous le drapeau de licence.
  Une redirection de serveur est refusée sous ses deux formes (le paquet
  `SEC_REDIRECTION_PKT` et le PDU de partage de type 0x0A) ;
- *le nom d'utilisateur n'est pas protégé,* ni dans ce mode ni dans les
  autres : il part en clair dans la requête X.224 (témoin `mstshash`), avant
  toute négociation. En sécurité standard, il part aussi dans la demande de
  licence du client quand le serveur en réclame une (un Windows avec serveur
  de licences ; xrdp n'en réclame pas), en clair si le serveur n'annonce pas
  savoir la lire chiffrée, annonce que quelqu'un sur le réseau peut
  effacer. Le nom du poste n'y figure pas (un identifiant matériel nul en
  tient lieu). Le mot de passe, lui, ne part que chiffré ;
- *à l'écran,* l'onglet porte la marque « RC4 » tant que la session vit. Elle
  vient du processus RDP, d'après le transport réellement monté : un serveur
  revenu à TLS n'est pas marqué, même sous un accord mémorisé.

**Risques résiduels, assumés.** Le premier contact n'est protégé par rien :
quelqu'un placé sur le réseau à ce moment peut présenter sa propre clé, que
l'utilisateur acceptera et qu'Avash épinglera. Un accord « toujours pour cet
hôte » laisse quelqu'un qui tient le réseau intercepter les connexions
suivantes **s'il présente la clé épinglée**, ce qu'il ne peut faire qu'en
ayant cassé ou volé la clé du serveur (réaliste pour 512 bits, et la boîte
le dit). Si le serveur est un jour réparé sans que l'accord soit retiré, la
sonde le rejoint en TLS tant que personne ne falsifie sa réponse ; s'il la
falsifie, il lui faut encore la clé épinglée. Quelqu'un qui peut écrire dans
`rdp_known_hosts` ou `rdp.yaml` peut tout défaire, comme pour le TOFU SSH :
ces fichiers sont au compte, en 0600.

L'accord se retire dans la fiche du bureau, qui le montre par une case
cochée (la décocher puis enregistrer). Il porte sur un trio (hôte, port,
utilisateur) : le retirer d'une fiche le retire des autres fiches de ce
même trio, par lesquelles il vaudrait encore. Il tombe aussi de lui-même si l'hôte,
le port ou l'utilisateur de la fiche changent. Ce mode est à réserver à un
réseau de confiance ; hors de là, passer par un tunnel SSH vers le serveur.

Vérifié contre de vrais xrdp à chaque passage de la conformité
(`scripts/conformite.sh standard` et `xfce`) : refus par défaut, connexion
sur accord, épinglage sous `rsa:`, refus sans question d'un hôte connu en
TLS, accord mémorisé lié à l'épingle, refus de RC4 à 40 bits,
renouvellement des clés tous les 4096 paquets, et non-abaissement d'un
serveur capable de TLS. La boîte native ne se pilote pas par WebDriver : ses
textes, ses issues et l'accord qu'elle donne sont éprouvés côté Rust.

### Vérification du serveur RDP (TOFU)

La bibliothèque RDP accepte par construction n'importe quel certificat TLS : il
n'existe pas d'autorité de certification dans ce contexte. Avash applique donc
au RDP le même modèle qu'au SSH — l'empreinte SHA-256 de la **clé publique** du
serveur est mémorisée au premier contact dans `~/.config/avash/rdp_known_hosts`,
et toute clé différente fait **refuser la connexion**, avec les deux empreintes
affichées.

La vérification a lieu **avant CredSSP/NLA**, c'est-à-dire avant que le moindre
identifiant ne soit transmis. On épingle la clé plutôt que le certificat entier :
une reconduction de certificat à clé inchangée ne déclenche pas de fausse alerte.

Si le changement est légitime (serveur réinstallé), retirer la ligne
correspondante de `rdp_known_hosts`.

### Les traductions échappent leurs valeurs pour le HTML

`t()` (`web/i18n.ts`) remplace les `{variables}` d'un texte traduit par des
valeurs **échappées** (`&`, `<`, `>`, `"`, `'`) : un nom de fichier, un alias ou
un message venu d'un serveur peut rejoindre un `innerHTML` par ce chemin sans
y devenir du balisage (#192, durcissement préventif du 2 décembre 2026 : aucun
appel n'était exploitable). Là où rien n'est interprété (`textContent`, boîtes
de dialogue, notifications, terminal), `tTexte()` rend les valeurs brutes,
pour qu'un « & » ne s'affiche pas « &amp; ». Les valeurs passent par une
fonction de remplacement : `$&`, `$'` ou `$$` dans une valeur restent du texte.
Une garde de `./check.sh` (`scripts/tests/i18n-html-echappe.test.mjs`) tient
une liste blanche : un `t()` à variables n'est permis que dans l'expression
même d'un puits HTML (`innerHTML`, `outerHTML`, `srcdoc`, `insertAdjacentHTML`,
`setHTMLUnsafe`, `parseFromString`, `document.write`, sous toutes leurs
formes d'écriture), et `tTexte()` n'y paraît jamais. Limite : un `tTexte()`
rangé d'abord dans une variable puis injecté échappe à la seconde règle.

### Protection contre l'injection dans `~/.ssh/config`

Avash écrit et relit `~/.ssh/config`. Avant toute écriture, les champs d'un
hôte sont validés (voir `validate_host` / `validate_config_value` dans
`crates/avash/src/lib.rs`) :

- **tout caractère de contrôle** dans un champ est **rejeté**, tabulation
  comprise. Le saut de ligne (`\n`, `\r`) ouvrirait une directive arbitraire,
  `ProxyCommand` en tête. Le reste du plan de contrôle est tout aussi dangereux
  une fois le fichier relu : `HostName srv\x1b]0;PWNED\x07` rejouait sa séquence
  d'échappement dans le terminal de qui liste ses hôtes (titre de fenêtre
  réécrit, presse-papiers manipulé par OSC 52). Le message d'erreur nomme le
  point de code fautif ;
- le nom d'hôte ne peut contenir ni espace, ni joker (`*`, `?`, `!`), qui
  s'appliqueraient à d'autres connexions. `ProxyJump` tolère l'espace entre ses
  maillons (« bastion, relais:2200 »), jamais à l'intérieur d'un maillon.

Les noms de dossiers sont normalisés de la même façon (segment portant un
caractère de contrôle retiré, voir `crates/avash/src/folders.rs`).

Durcir la seule écriture ne suffit pas : rien ne garantit que le
`~/.ssh/config` relu vienne d'Avash (import maison, éditeur, dotfiles
partagés). Tout champ relu du fichier est donc neutralisé avant affichage :
`sans_controle` pour `avash list`, `etiquetteHote` et `nettoyerPourTerminal`
(`web/filters.ts`) pour l'application, qui écrit dans un vrai terminal. Le flux
du PTY, lui, garde ses séquences : c'est du terminal légitime.

### `AVASH_HOME` : où Avash cherche votre configuration

Par défaut, Avash lit `~/.ssh` et sa propre configuration à l'emplacement que le
système désigne comme répertoire personnel. La variable d'environnement
`AVASH_HOME`, quand elle est posée, prend le pas — c'est ce qui permet aux tests
de s'isoler du vrai profil, y compris sous Windows où le remplacement de `HOME`
n'a aucun effet.

Ce n'est pas une porte dérobée : qui peut poser une variable d'environnement
dans le processus peut déjà bien davantage (précharger une bibliothèque,
détourner le `PATH`). C'est documenté ici parce qu'une variable qui change
l'endroit d'où l'on lit des clés mérite d'être connue, pas cachée.

### `AVASH_TROUSSEAU` : trousseau en mémoire pour les tests

Par défaut, Avash range les mots de passe dans le trousseau du système (Secret
Service sous Linux, Gestionnaire d'identifiants sous Windows, Trousseau sous
macOS). Posée à `memoire`, la variable `AVASH_TROUSSEAU` remplace ce trousseau
par une table en mémoire, cloisonnée par `AVASH_HOME`.

Elle n'existe que pour les tests : sous Linux, `keyring` interroge le vrai
Secret Service à chaque `load`/`save`/`sonder` (un aller-retour D-Bus), si bien
que la suite touchait le trousseau réel du poste alors que l'isolation de
`~/.ssh` laissait croire le contraire. Les helpers de test posent
`AVASH_TROUSSEAU=memoire` en même temps qu'`AVASH_HOME`. Un binaire publié ne la
pose jamais : sans elle, le vrai trousseau du système reste seul en usage.

### `AVASH_E2E_DOSSIER_DOC` : le dossier des documents pour la suite bout en bout

« Générer une doc » écrit la procédure et la doc client dans un dossier
choisi par une boîte native (contrat K13 : aucun chemin ne vient de la
page), et aucun pilote WebDriver ne sait conduire cette boîte. Posée à un
dossier absolu existant, la variable `AVASH_E2E_DOSSIER_DOC` la remplace :
le document y prend son dossier neuf, sans écrasement, comme sous la boîte,
et le journal de l'application note un avertissement à chaque usage. Elle
n'existe que pour la suite bout en bout (`e2e/wdio.conf.js` la pose sur le
bac à sable) ; un binaire publié la lit aussi, et ne doit jamais la voir
posée. Ses bornes :

- elle ne vaut **jamais pour l'audit**, dont l'archive chiffrée passe
  toujours par sa boîte ;
- une valeur vide, relative ou qui ne désigne pas un dossier existant est
  refusée avec une erreur, plutôt que d'ouvrir la boîte en silence ;
- ce qu'elle permet à un script de la page, une fois posée, se borne à
  écrire une procédure ou une doc client, déjà masquées, dans ce dossier-là,
  sans geste de l'utilisateur.

Comme pour `AVASH_HOME` et `AVASH_TROUSSEAU`, qui peut poser une variable
d'environnement au lancement d'Avash contrôle déjà le compte ; elle est
écrite ici pour qu'un réglage de test oublié dans un lanceur ne passe pas
inaperçu.

### Aucune télémétrie

Avash **ne collecte et n'envoie aucune donnée d'usage**. Les seules connexions
réseau sont celles que tu inities (SSH, RDP, SFTP, tunnels) et, si tu cliques
sur la pastille de version, la vérification du manifeste de mise à jour Tauri.

### Les traces de diagnostic contiennent le mot de passe

Le processus RDP sait raconter la séquence de connexion — c'est ce qui a permis
de localiser une connexion qui restait suspendue. Ces traces **contiennent le
mot de passe en clair** : la requête CredSSP le transporte encodé en UTF-16,
lisible tel quel dans la sortie.

Deux décisions en découlent :

- elles ne s'activent **pas** sur `RUST_LOG`, que beaucoup exportent
  globalement, mais sur `AVASH_RDP_TRACE`, qui n'appartient qu'à nous. Ce qui
  sert à trouver un défaut ne doit pas s'allumer par accident ;
- leur activation affiche un avertissement sur la sortie d'erreur, pour que
  personne ne colle une trace dans un ticket sans l'avoir relue.

Le diagnostic exportable (« Exporter un diagnostic… » dans la palette) suit
la même ligne : il rapporte des versions, le système, la configuration en
nombre (jamais un alias ni une adresse de `~/.ssh/config`), l'état du
trousseau sondé sur une entrée inexistante, et les dernières lignes du
processus de bureau distant de chaque session ouverte, seules à pouvoir
citer l'adresse d'un serveur, ce que son en-tête dit. Il est écrit en 0600,
là où l'utilisateur l'a demandé, et nulle part ailleurs.

### Chaîne d'approvisionnement : au-delà des vulnérabilités déclarées

`cargo audit` ne voit que ce qui est déclaré dans la base RustSec. Trois autres
portes restaient ouvertes, et le projet embarque désormais du code tiers modifié
(`rdp-sidecar/vendor`), ce qui rend la question plus vive :

- **licences** — une dépendance transitive sous une licence incompatible
  arrivait sans que rien ne le signale ;
- **dépendances en joker** (`version = "*"`) — elles rendent la construction non
  reproductible : deux compilations du même commit peuvent embarquer des codes
  différents ;
- **sources** — une dépendance tirée d'ailleurs que le registre officiel doit
  être un choix explicite, jamais une surprise.

`cargo deny check licenses bans sources` couvre les trois, sur les **deux**
arbres de dépendances (workspace et processus RDP), dans `check.sh` comme dans
les deux chaînes d'intégration continue. La politique est dans `deny.toml`, et
chaque exception y est justifiée en clair.

**Nomenclature logicielle.** Chaque release joint un SBOM au format SPDX 2.3
(`avash-vX.Y.Z.spdx.json`), calculé par syft sur les fichiers de verrouillage
de ce qui est livré (`.syft.yaml` exclut les serveurs de test, le fuzzing et
la suite bout en bout) et attesté par Sigstore, lié aux binaires : on peut
vérifier que ce document décrit bien ces fichiers, puis le confronter à une
base de vulnérabilités (`grype sbom:avash-vX.Y.Z.spdx.json`) sans reconstruire
quoi que ce soit. Sa limite est celle de `Cargo.lock`, qui ne distingue pas les
dépendances de développement : elles y figurent.

**Fuzzing.** Ce que le cœur lit depuis un fichier écrit par quelqu'un d'autre
(`~/.ssh/config`, sessions PuTTY et MobaXterm, registre, enregistrements
asciicast) passe sous cargo-fuzz — génération guidée par la couverture, sur
nightly — dans `fuzz/`, à chaque poussée et chaque lundi. La règle est la
même que pour le processus RDP : aucune entrée ne doit faire paniquer, et ce
qui est accepté doit rester cohérent (alias non vide, port non nul, rebond
rogné). Voir `fuzz/README.md`.

**Ce que dit Scorecard, et pourquoi.** L'OpenSSF Scorecard, joué chaque lundi,
compte « 36 vulnérabilités » sur le dépôt. Ce sont les avis RustSec
*non maintenu* de la pile GTK 3 (`atk`, `gdk-sys`, `gdkwayland-sys`… :
RUSTSEC-2024-0411 à 0418) que Tauri embarque sous Linux — pas des failles, et
pas un choix qui nous appartient : le correctif viendra avec le passage de
Tauri à GTK 4. `cargo deny` les connaît (« unmaintained = workspace » ne bloque
que nos dépendances directes) et l'alerte reste ouverte à dessein plutôt que
masquée. Ses autres constats relèvent des réglages du dépôt, pas du code. La
branche `main` est protégée depuis le 3 septembre 2026, sur GitHub comme sur
GitLab : ni poussée forcée ni suppression, mainteneur compris, sans exiger de
PR — un mainteneur seul pousse directement. La revue de code obligatoire et le
badge de bonnes pratiques supposent l'un un flux par PR, l'autre une
inscription sur bestpractices.dev : ils restent des choix du mainteneur.

**Qui peut publier une mise à jour.** La clé privée qui signe les mises à jour
automatiques est la pièce la plus précieuse de la chaîne : tous les postes
installés acceptent ce qu'elle signe, et aucun ne sait la révoquer. Jusqu'au
12 septembre 2026, elle entrait dans l'environnement de `cargo tauri build`,
qui exécute le code de chaque dépendance du build (`beforeBuildCommand`,
`build.rs`, macros procédurales) : une seule dépendance compromise pouvait la
lire. Depuis, les bundles sont construits sans aucun secret, et un job
`signer`, qui ne compile ni n'installe rien et dont l'outil de signature est
construit à part, signe les artefacts. `signer` et `publier` tournent dans
l'environnement GitHub `release`, qui peut exiger l'approbation du mainteneur
avant chaque publication. Toutes les commandes cargo des chaînes sont en
`--locked` et les outils de la chaîne en version exacte : le graphe construit
est celui du `Cargo.lock` commité, que décrit le SBOM attesté.

**Les bundles publiés sont construits sans cache.** Le job qui construit les
binaires publiés (`build` de `release.yml`, et l'installeur d'essai
d'`essai-windows.yml`) ne restaure aucun cache d'Actions, ni Rust ni npm, et
installe tauri-cli dans un dossier à lui avant de l'appeler par ce chemin.
Jusqu'au 27 novembre 2026, il restaurait par `Swatinem/rust-cache`
`./target`, `rdp-sidecar/target` et `~/.cargo` : la clé de ce cache tient à
l'identifiant du job, pas au workflow, et le job `build` de `ci.yml`, qui
exécute bien plus de code (serveurs de test, outils d'audit compilés depuis
leurs sources, ESLint, vitest), écrivait l'entrée que la publication Linux
reprenait. Tout code qui tourne dans un job de `main` peut d'ailleurs écrire
une entrée de cache sous n'importe quelle clé : une dépendance de
développement compromise n'importe où dans la chaîne aurait suffi à faire
signer un binaire piégé, des bibliothèques compilées ou un `cargo-tauri`
déposés là étant repris tels quels. La construction à froid coûte dix à vingt
minutes par plateforme et par publication, rien à l'exécution. Le job
`securite` de la publication garde son cache de fuzzing : il ne produit rien
de livré. Garde : `scripts/tests/release-construit-sans-cache.sh`, jouée par
`./check.sh`.

**Le serveur WebDriver n'entre pas dans un binaire publié.** La suite bout en
bout pilote l'application, sous Windows et macOS, par un serveur WebDriver
qu'elle embarque (fonctionnalité cargo `webdriver`) ; il écoute sur la boucle
locale et donnerait à tout processus du poste le pilotage complet d'Avash.
La publication ne pose jamais cette fonctionnalité (la garde ci-dessus refuse
toute option `--features` dans les jobs qui livrent), et, depuis le
27 novembre 2026, elle cherche dans le binaire assemblé deux littéraux propres
au greffon (`scripts/verifier-sans-webdriver.sh`) et échoue s'il en porte un,
avant d'envoyer quoi que ce soit à signer. Les jobs bout en bout qui
construisent avec `webdriver` jouent le contrôle inverse : leur binaire doit
porter ces littéraux, sans quoi une montée du greffon rendrait la garde muette.

**Vérifier la provenance d'un fichier.** Chaque release est attestée par
Sigstore depuis le job `publier`. La vérification doit imposer le workflow
signataire et le tag, pas seulement le dépôt :

```bash
gh attestation verify <fichier> --repo AdrienAvalon/avash \
  --signer-workflow AdrienAvalon/avash/.github/workflows/release.yml \
  --source-ref refs/tags/vX.Y.Z --deny-self-hosted-runners
```

Avec `--repo` seul, gh vérifie le dépôt inscrit dans le certificat, ni le
workflow qui a signé ni la référence. Or cinq jobs du dépôt peuvent obtenir un
jeton OIDC (l'agent Claude piloté par des commentaires, sa revue, Scorecard,
la publication du site, `publier`) : le chemin hors ligne (`--bundle`, lot
`.intoto.jsonl` joint à la release) accepterait alors un lot signé par
n'importe lequel d'entre eux. Le chemin en ligne est mieux tenu (seul
`publier` a `attestations: write`), mais la commande ci-dessus vaut pour les
deux. La même règle s'applique à l'attestation du SBOM (`--predicate-type
https://spdx.dev/Document/v2.3`). Constaté par l'audit du 27 novembre 2026
(SE-3).

**L'exécuteur GitLab et le poste qui signe.** La chaîne GitLab tourne sur le
poste du mainteneur, dans un exécuteur Docker privilégié qui monte le socket du
démon : chaque job, et donc chaque `npm ci`, `build.rs` ou scénario bout en
bout, a les droits de root sur ce poste. Tant que ce poste détient aussi la clé
privée de la mise à jour automatique, la clé age qui déchiffre les jetons de
`secrets/` et une session `gh` administratrice, une dépendance compromise, ou
un commit poussé sur `main` par un agent trompé, peut depuis un job GitLab lire
la clé et publier une mise à jour signée que tous les postes installés
accepteraient. Les releases GitHub ne signent plus dans le build ; la présence
de la clé sur ce poste reste pourtant le maillon le plus faible de la chaîne,
et le sortir de là (support chiffré monté le temps d'une publication, ou
exécuteur confiné dans une machine virtuelle sans secret) est la prochaine
étape.

### Un serveur RDP est une entrée non fiable

Le modèle de sécurité d'avash traitait le serveur comme un pair : on vérifie son
identité (TOFU sur la clé publique), on refuse de dégrader NLA sans décision
explicite. Mais une fois la session établie, tout ce qu'il envoie était décodé
avec confiance.

Or rien n'oblige un serveur à être correct. Il peut être malveillant, compromis,
ou simplement abîmé. Un **fuzzing par mutation à partir d'un enregistrement
réel** (voir `rdp-sidecar/src/magnetoscope.rs`) a mis au jour deux défauts par
lesquels un serveur faisait tomber le client :

- une **écriture hors du tampon d'image** quand il annonce plus de lignes que le
  rectangle n'en contient — six chemins de décodage ne bornaient rien ;
- un **débordement arithmétique** sur un rectangle dont les bords sont dans le
  désordre, la garde existante ne vérifiant que l'appartenance à l'image.

Rust arrête ces écritures : il n'y a pas de corruption mémoire, donc pas
d'exécution de code. Mais le processus meurt, emportant une session établie —
un déni de service à distance, déclenchable par le seul serveur auquel on se
connecte.

Les deux sont corrigés dans `rdp-sidecar/vendor/` et couverts par une campagne
de fuzzing qui tourne à chaque vérification. La leçon dépasse ces deux cas :
**muter du trafic authentique atteint des chemins que des octets aléatoires
n'atteignent jamais**, parce que les premières validations rejettent tout ce qui
ne ressemble pas à du RDP.
