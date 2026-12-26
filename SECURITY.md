# Politique de sécurité

> **Reporting a vulnerability.** Please do not open a public issue. Report it
> privately through GitHub's private vulnerability reporting form:
> <https://github.com/AdrienAvalon/avash/security/advisories/new>. Reports in
> English or French are welcome; a first acknowledgement is aimed for within
> 72 hours. Only the latest release receives security fixes. The rest of this
> document is in French.

## Sommaire

- [Signaler une vulnérabilité](#signaler-une-vulnérabilité)
  - [Délai de réponse](#délai-de-réponse)
  - [Traitement d'un signalement](#traitement-dun-signalement)
- [Versions supportées](#versions-supportées)
- [Modèle de sécurité](#modèle-de-sécurité)
  - [Modèle de menace](#modèle-de-menace)
- [Secrets et fichiers locaux](#secrets-et-fichiers-locaux)
  - [Stockage des secrets](#stockage-des-secrets)
  - [Les mots de passe ne traversent pas l'interface](#les-mots-de-passe-ne-traversent-pas-linterface)
  - [La mémoire des onglets ne garde aucun secret](#la-mémoire-des-onglets-ne-garde-aucun-secret)
  - [Écritures atomiques](#écritures-atomiques)
  - [Ce que la désinstallation efface](#ce-que-la-désinstallation-efface)
  - [Surface d'appel réduite](#surface-dappel-réduite)
- [Connexions SSH](#connexions-ssh)
  - [Authentification par PAM : ce à quoi Avash répond, et ce à quoi il refuse de répondre](#authentification-par-pam--ce-à-quoi-avash-répond-et-ce-à-quoi-il-refuse-de-répondre)
  - [Vérification des clés d'hôte SSH (TOFU)](#vérification-des-clés-dhôte-ssh-tofu)
  - [La route vers l'hôte est celle de `ssh`, ou rien](#la-route-vers-lhôte-est-celle-de-ssh-ou-rien)
  - [Ce qu'une session SSH a établi se lit à l'écran](#ce-quune-session-ssh-a-établi-se-lit-à-lécran)
  - [Protection contre l'injection dans `~/.ssh/config`](#protection-contre-linjection-dans-sshconfig)
- [Réseau et bureaux distants](#réseau-et-bureaux-distants)
  - [Rien d'illimité ne vient du réseau](#rien-dillimité-ne-vient-du-réseau)
  - [Un serveur RDP est une entrée non fiable](#un-serveur-rdp-est-une-entrée-non-fiable)
  - [Mot de passe RDP transmis par stdin](#mot-de-passe-rdp-transmis-par-stdin)
  - [Le processus RDP n'est jamais cherché en chemin relatif](#le-processus-rdp-nest-jamais-cherché-en-chemin-relatif)
  - [Canal local du sidecar RDP](#canal-local-du-sidecar-rdp)
  - [Vérification du serveur RDP (TOFU)](#vérification-du-serveur-rdp-tofu)
  - [NLA exigé par défaut, repli vers TLS seul sur décision explicite (RDP)](#nla-exigé-par-défaut-repli-vers-tls-seul-sur-décision-explicite-rdp)
  - [Sécurité RDP standard : un mode dégradé, sur décision explicite](#sécurité-rdp-standard--un-mode-dégradé-sur-décision-explicite)
  - [Le lecteur partagé ne sort pas de son dossier](#le-lecteur-partagé-ne-sort-pas-de-son-dossier)
  - [Le presse-papiers n'est partagé que sur décision](#le-presse-papiers-nest-partagé-que-sur-décision)
- [Journaux et documents](#journaux-et-documents)
  - [Le journal des commandes : coupé par défaut, et ce qu'il garde](#le-journal-des-commandes--coupé-par-défaut-et-ce-quil-garde)
  - [Le journal des sessions : coupé par défaut, chiffré, et ce qu'il garde](#le-journal-des-sessions--coupé-par-défaut-chiffré-et-ce-quil-garde)
  - [Les documents tirés du journal : procédure, compte rendu, audit](#les-documents-tirés-du-journal--procédure-compte-rendu-audit)
- [Interface, environnement et diagnostic](#interface-environnement-et-diagnostic)
  - [Le terminal local : un shell du poste, choisi dans la liste du cœur](#le-terminal-local--un-shell-du-poste-choisi-dans-la-liste-du-cœur)
  - [Les traductions échappent leurs valeurs pour le HTML](#les-traductions-échappent-leurs-valeurs-pour-le-html)
  - [La politique de sécurité du contenu de la page](#la-politique-de-sécurité-du-contenu-de-la-page)
  - [Variables d'environnement de test](#variables-denvironnement-de-test)
  - [Aucune télémétrie](#aucune-télémétrie)
  - [Les traces de diagnostic ne contiennent pas le mot de passe](#les-traces-de-diagnostic-ne-contiennent-pas-le-mot-de-passe)
- [Chaîne d'approvisionnement](#chaîne-dapprovisionnement)

## Signaler une vulnérabilité

Si vous découvrez une vulnérabilité dans Avash, **ne l'ouvrez pas dans une
issue publique**. Signalez-la en privé via les **GitHub Security Advisories**
du dépôt :

> Onglet **Security** → **Report a vulnerability**

Le formulaire est aussi joignable directement :
<https://github.com/AdrienAvalon/avash/security/advisories/new>. C'est le seul
canal de signalement du projet.

Ce canal permet une divulgation coordonnée : le détail reste confidentiel
jusqu'à ce qu'un correctif soit disponible.

Merci d'inclure, dans la mesure du possible :

- une description du problème et de son impact ;
- les étapes de reproduction ;
- la version d'Avash et le système concerné.

### Délai de réponse

Avash est un projet à maintenance bénévole. Les responsables visent un **premier accusé
de réception sous 72 heures** et une évaluation initiale sous une semaine. Les
correctifs de sécurité passent avant les autres travaux.

### Traitement d'un signalement

1. Accusé de réception, puis évaluation : reproduction, gravité, versions
   touchées.
2. Correctif préparé en privé dans l'avis de sécurité, avec le test qui
   l'aurait vu.
3. Publication d'une version corrigée, puis, une fois la mise à jour proposée à
   tous, de l'avis (GHSA), avec un identifiant CVE quand la gravité le
   justifie ; le [CHANGELOG](CHANGELOG.md) signale le correctif.
4. L'avis et le CHANGELOG créditent la personne qui a signalé, sauf si elle
   préfère rester anonyme.

## Versions supportées

| Version                  | Supportée |
|--------------------------|-----------|
| Dernière version publiée | Oui       |
| Versions antérieures     | Non       |

Les correctifs de sécurité sont publiés pour la **dernière version publiée** sur
la [page des releases](https://github.com/AdrienAvalon/avash/releases) ; toute
version antérieure se met à jour par la mise à jour intégrée (Réglages, ou
clic sur la pastille de version) ou depuis cette page. La politique ne cite
aucun numéro : elle suit la dernière release. Une version sort d'abord en
préversion, à l'essai pendant au moins cinq jours ; un correctif de sécurité
urgent se rend public sans attendre. Le [CHANGELOG](CHANGELOG.md)
signale les correctifs de sécurité de chaque version publiée.

## Modèle de sécurité

Cette section décrit les protections **effectivement implémentées** dans Avash.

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
  chiffré négocié.
  - **Suites TLS héritées, sur décision explicite seulement.** Un serveur sans
    suite moderne (serveurs Windows anciens, qui n'ont aucune suite ECDHE avec
    AES-GCM) coupe la connexion dès le ClientHello de rustls. Avash
    le dit, nomme la cause, et propose une fois par serveur de passer par la
    pile TLS du système (Schannel, SecureTransport, OpenSSL embarquée) ; le
    choix est retenu pour ce serveur seulement. Ce chemin ne relâche que le
    choix des suites (AES-CBC, échange de clé RSA sans confidentialité
    persistante) : le canal reste chiffré, NLA reste exigé, l'empreinte reste
    épinglée. Un adversaire sur le chemin ne peut pas forcer une suite plus
    faible que celles du serveur, la négociation étant authentifiée par les
    messages Finished.
  - **VNC : chiffré quand le serveur le permet.** Un serveur qui offre
    VeNCrypt (TigerVNC, x11vnc avec certificat) est joint sous TLS, et son
    certificat est épinglé comme celui d'un serveur RDP : clé publique
    mémorisée au premier contact (`vnc:<hôte>:<port>` dans `rdp_known_hosts`),
    refus explicite avec les deux empreintes si elle change, avant que le mot
    de passe ne parte. Seuls les sous-types X.509 sont acceptés : les
    sous-types TLS anonymes (sans certificat) ne prouvent pas à qui l'on parle.
    Un serveur qui n'offre sous VeNCrypt que du TLS anonyme, à côté de
    l'authentification VNC classique (réglage par défaut de TigerVNC), est
    traité comme s'il n'annonçait pas VeNCrypt : il ne chiffre rien, et relève
    de l'exception ci-dessous. Un serveur déjà épinglé sous TLS n'est jamais
    rétrogradé, accord ou non. Le fichier se relit avec tolérance pour une
    retouche à la main (marque d'ordre d'octets, tabulations, casse du nom
    d'hôte) et sans tolérance pour le reste : une ligne illisible fait refuser
    la connexion plutôt que de compter comme « rien d'épinglé ». La raison
    qu'un serveur donne d'un refus, lue en clair avant tout chiffrement,
    s'affiche encadrée (« Le serveur a refusé la connexion. Il dit : … »), sur
    une ligne, tronquée et sans crochet : elle ne peut ni passer pour un
    message d'Avash ni porter un marqueur de l'interface.
  - **Exception assumée, sous accord explicite : le RFB classique**, sans
    VeNCrypt avec certificat, ne chiffre rien et n'a rien à épingler ; le mot
    de passe y est protégé par un DES à 56 bits qui ne résiste à personne, et
    l'image, les frappes et le presse-papiers passent en clair.
    - *Refus par défaut.* Le processus de bureau distant refuse une telle
      session avant d'avoir choisi un type de sécurité : ni réponse au défi
      DES ni `ClientInit` ne partent. Il remonte un marqueur
      (`[AVASH_VNC_CLAIR]`), et la question se pose dans une **boîte native**,
      par le même mécanisme que la sécurité RDP standard (voir plus bas) : la
      page peut demander la boîte, pas y répondre, `rdp_open` n'accepte aucune
      option de la page pour ce mode, et l'accord reste dans le processus
      natif (par « hôte:port », deux minutes, une seule ouverture). Seul un
      clic sur « Se connecter en clair » consent. La boîte dit ce qui circule
      en clair et recommande le tunnel SSH.
    - *Accord retenu par bureau, retirable.* Pour un bureau enregistré, une
      seconde boîte propose « Toujours pour ce bureau » ; l'accord ne
      s'inscrit dans la fiche (`vnc_clair: true` dans `rdp.yaml`) qu'une fois
      la session effectivement ouverte en clair, sur l'annonce du processus,
      et il tombe si l'hôte, le port ou le protocole de la fiche change. Une
      case de la fiche le retire ; aucune commande ne le donne. Il n'est lié
      à aucune clé, faute de clé : il vaut pour qui répond à cette adresse.
    - *La boucle locale est exemptée.* Un tunnel SSH (`Tunnels`) vers le port
      du serveur, puis un bureau VNC sur `127.0.0.1`, reste la voie
      recommandée : Avash n'y demande rien et n'y marque rien. L'exemption
      se décide dans le processus de bureau distant, sur l'adresse du pair de
      la connexion TCP établie (`127.0.0.0/8`, `::1`), jamais sur le nom
      saisi : `localhost` vaut par ce qu'il résout. Avash ne sait pas ce qui
      écoute sur ce port local : un relais qui ne chiffrerait pas ne serait
      pas vu.
    - *La marque reste.* Tant qu'une session VNC en clair vit hors de la
      boucle locale, l'onglet porte « CLAIR » et la barre de sécurité le dit.
      C'est le processus qui l'annonce (message `26`), d'après le transport
      réellement monté : un serveur joint sous VeNCrypt malgré un accord
      mémorisé ne porte aucune marque.
- **Un serveur malveillant, compromis ou simplement défaillant.** Une fois la
  session établie, tout ce qu'il envoie est traité comme une entrée non fiable :
  tailles bornées, rectangles rognés, décodeurs graphiques exercés par fuzzing à
  partir de trafic enregistré, redirections plafonnées. Le but est qu'il
  n'obtienne qu'une session qui se ferme : les décodeurs sont écrits en Rust,
  une panique arrête le seul processus de bureau distant (`avash-rdp`), et ce
  processus ne détient ni le trousseau ni les fichiers de la machine au-delà
  de ce que vous lui confiez (dossier partagé, fichiers offerts). C'est une
  défense en profondeur, pas une preuve : une faille dans une dépendance
  reste possible, et c'est ce que le fuzzing cherche.
  - **Fichiers copiés sur le bureau distant.** Ils ne sont jamais téléchargés
    sans votre accord : Avash n'en demande que la liste et la montre dans une
    **boîte native** (premiers noms, noms cachés signalés, nombre, taille,
    destination), que la page ne peut pas accepter à votre place. La boîte
    nomme le bureau d'origine, ne s'ouvre que si aucune autre boîte de
    consentement ne l'est (une seule à la fois pour toute l'application, quel
    que soit l'onglet), avec un répit après « Annuler » qui double à chaque
    refus consécutif pour le même bureau, et Entrée n'y accepte pas. Sur « Recevoir »
    seulement, l'application crée un **dossier neuf** pour ce lot,
    `Téléchargements/Avash/<hôte>-<AAAAMMJJ-HHMMSS>` (dossier des
    téléchargements du système, sinon `Téléchargements` ou `Downloads` sous
    votre répertoire personnel, jamais ce répertoire lui-même), en 0700, et
    donne au processus RDP un accord valable une fois, pour cette liste-là
    (numéro de lot et empreinte SHA-256) et ce dossier-là. Les fichiers y
    naissent en 0600. Rien n'arrive donc dans un dossier qui existait déjà : un
    serveur qui nomme `.config\autostart\x.desktop` le dépose dans le dossier
    du lot, pas dans votre configuration.
  - **Dossier du lot à l'abri d'un autre compte.** Sous Unix, `Avash` doit être
    à vous seul (propriétaire, ni groupe ni autres en écriture), et le dossier
    des téléchargements comme chacun de ses ancêtres, liens résolus et vérifiés
    avant toute création, à vous ou à root, protégés par le bit collant s'ils
    sont ouverts à d'autres comptes. Le processus RDP revérifie le dossier du
    lot et son parent, l'ouvre une seule fois (sans suivre de lien sous Unix),
    recontrôle son propriétaire sur le descripteur ouvert et crée chaque
    fichier et sous-dossier par rapport à ce descripteur (`cap-std` : `openat`,
    `mkdirat`, `linkat`, poignée sous Windows) : un dossier échangé contre un
    lien après le contrôle ne détourne aucune écriture.
  - **Noms de fichiers.** Les noms passent par des chemins assainis par IronRDP
    (jamais absolus, jamais de `..`) puis revalidés composant par composant :
    une lettre de lecteur (« C:evil.exe »), un nom de périphérique Windows
    réservé ou un caractère qui ment sur ce qu'on lit (contrôle de direction
    bidirectionnelle, invisible sans chasse, saut de ligne forcé) fait refuser
    le fichier, et la liste affichée neutralise ces caractères avant même que
    vous acceptiez. Rien n'écrase un fichier existant, rien n'est exécuté.
  - **Dans l'autre sens**, seuls les fichiers que vous déposez ou choisissez
    sont offerts ; le distant n'en voit ni le chemin absolu ni rien d'autre de
    la machine. Cette règle est tenue par le natif, pas par la page : la boîte de
    sélection est ouverte par lui, le dépôt sur la fenêtre lui est signalé
    avant la webview, et rien d'autre ne part, ni par SFTP ni vers un bureau
    distant, même à la demande d'un script qui aurait pris la main sur la
    webview. En vue partagée, un dépôt va à la session du volet sous le
    pointeur ; hors des volets, il ne va nulle part.
  - **SFTP.** Un serveur qui nomme une entrée « ../x » ou « a/b » dans un
    dossier que vous téléchargez ou relayez est refusé : rien ne s'écrit hors
    du dossier choisi. Le nom du fichier ou du dossier téléchargé lui-même est
    vérifié avant d'être joint au dossier de téléchargement, car sous Windows
    `C:evil.dll` remplacerait tout le chemin, et `cur:x` ou `CON` viseraient un
    flux caché ou un périphérique. Un chemin de destination imposé obéit aux
    mêmes règles que le nom dérivé : absolu, et jamais un fichier déjà présent,
    qui vaut un nom libre à côté. Un téléchargement écrit dans un partiel
    (`nom.avash-part`) créé en exclusif, lisible de son seul propriétaire (0600
    sous Linux et macOS), réservé à lui seul pour sa durée, et
    ne le promeut que sur un nom libre : deux téléchargements de même nom,
    même lancés ensemble, reçoivent deux noms, et un fichier déjà présent
    (le vôtre, ou un `.part` de navigateur) n'est ni tronqué ni remplacé. Une
    carte de reprise ne vaut que pour son serveur (compte, adresse, port,
    `HostKeyAlias` et rebonds) et son chemin distant. Une
    carte de reprise d'envoi est rangée dans les données locales d'Avash,
    jamais dans le dossier envoyé, et retirée au bout de trente jours sans
    écriture (un envoi abandonné ne la laisse pas indéfiniment), et une carte `*.envoi.reprise` qu'une
    version précédente y aurait laissée n'est jamais téléversée. Un
    envoi ne reprend que si les octets déjà partis sont encore là : un autre
    fichier déposé entre-temps le fait refuser. L'envoi d'un nouveau fichier
    s'écrit sous un nom provisoire propre au poste, au compte et au fichier
    (`nom.<marque>.avash-part`), toujours créé neuf : un lien ou un fichier posé
    là par un autre est retiré, jamais suivi. Il prend son nom une fois complet.
    Un lien sans cible posé sous le nom demandé fait refuser l'envoi, qui créerait
    sinon sa cible ; dans un dossier que vous acceptez de fusionner, les liens se
    suivent.
    Un fichier remplacé, un petit fichier d'un dossier, et tout envoi vers un
    serveur qui refuse le nom provisoire s'écrivent sous le nom définitif, comme
    `scp` : interrompus, ils y laissent un fichier incomplet. Deux
    entrées d'un dossier que le disque local confond (casse sous Windows et
    macOS, nom que NTFS refuse et qu'Avash transcrit) ne s'écrasent pas : une
    seule arrive, les autres sont écartées et listées.
- **L'agent SSH local, prêté à un serveur.** La copie directe d'un hôte à
  un autre (case à cocher dans « Copier vers un autre hôte… ») lance `scp`
  chez l'hôte source avec la redirection d'agent : pendant cette commande, et
  seulement pendant elle, l'hôte source peut faire signer votre agent, donc se
  connecter là où vos clés ouvrent. Avash refuse tout canal d'agent demandé
  par un serveur hors de ce moment, et la case est décochée par défaut : sans
  elle, les octets traversent la machine locale sans y être écrits, et aucune clé n'est
  prêtée. Cocher la case ne suffit pas : au premier prêt à un hôte source,
  une **boîte native** dit ce que ce serveur pourra faire de vos clés, et seul
  « Prêter l'agent » l'accorde, pour cette machine (compte, adresse, port,
  `HostKeyAlias` et rebonds) et jusqu'à la fermeture d'Avash. Sans cet accord, le natif refuse la commande avant toute
  redirection, quoi que la page demande. Ne prêtez l'agent qu'à un hôte
  source que vous administrez. La source ne copie que vers la machine de
  l'onglet cible : `scp` y reçoit la clé d'hôte qu'Avash a vérifiée, sur sa
  ligne de commande (`KnownHostsCommand`, sans fichier), et n'en accepte aucune
  autre, ni celles des `known_hosts` de la source, ni une connexion qu'elle
  garderait ouverte. Il lui faut OpenSSH 8.5 ou suivant, hors Windows : sinon,
  la copie directe se refuse. Elle se refuse aussi vers une adresse de bouclage,
  qui désignerait la source elle-même. Une cible jointe par un rebond s'admet : si
  une autre machine répond à cette adresse chez la source, sa clé la fait refuser
  avant toute authentification. Le chemin d'arrivée ne passe par aucun shell
  de l'hôte cible : un nom qui contient un caractère qu'un shell
  interpréterait part en mode SFTP de scp (`scp -s`, sans shell chez la
  cible), et un scp trop ancien pour ce mode (OpenSSH antérieur à 8.7) fait
  refuser la copie directe plutôt que de laisser le scp historique repasser
  le chemin au shell de la cible (CVE-2020-15778).
- **Un autre compte sur votre machine.** Fichiers d'état, empreintes, clés
  générées et traces sont créés en 0600 dans un répertoire en 0700. Une clé
  générée et sa `.pub` (0644) naissent dans des fichiers neufs, sans jamais
  suivre un lien symbolique posé sous leur nom (`O_CREAT | O_EXCL`) ; un échec
  d'écriture (disque plein compris) retire le fichier tronqué, et un échec de
  la `.pub` retire la clé privée, au lieu de les laisser orphelins. Le canal
  entre l'interface et le processus RDP n'écoute que sur l'adresse locale, avec
  un jeton d'une seule vie et un contrôle d'origine ; le mot de passe RDP passe
  par l'entrée standard, jamais par la ligne de commande visible de tous.
- **Du contenu hostile arrivant dans le terminal ou le presse-papiers.** Un
  collage de plusieurs lignes est montré avant d'être envoyé, et nomme le
  serveur quand son dossier est protégé (un garde-fou contre la mauvaise
  fenêtre, pas un contrôle d'accès) ; un lien du
  terminal (OSC 8) dont le texte n'est pas l'adresse montre sa destination et
  demande avant de l'ouvrir ; la webview
  n'exécute que le code embarqué (`default-src 'self'`, pas de contenu distant),
  et ne dispose que des commandes enregistrées dans
  `crates/avash-ui/src/lib.rs` (`generate_handler!`) et des permissions de
  `crates/avash-ui/capabilities/default.json`. Des composants tiers embarqués
  (voir [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)) s'exécutent dans un
  worker isolé : en JavaScript pur, sans WebAssembly, sous la même politique
  de contenu que la page (`script-src 'self'`, `connect-src` limité à
  l'application), sans pont vers le cœur (`invoke` n'existe pas dans un
  worker) ni accès aux fichiers (leur disque est en mémoire) ; leurs données
  leur sont passées par la page.
- **Quelqu'un qui lit ou modifie le disque sans la clé du journal** (sauvegarde
  volée, disque prêté, autre système démarré sur la machine). Le journal des
  sessions, qui garde les frappes (sans les mots de passe qu'il repère à la
  frappe, retirés avant l'écriture), n'écrit
  rien en clair de lui-même (ne sortent en clair que ce que vous demandez :
  l'export asciicast sans les frappes, la procédure, le compte rendu et l'export
  des commandes) ; une session modifiée,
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
- **Les traces de diagnostic RDP**, activées à la demande : elles ne portent
  pas le mot de passe, mais nomment le serveur et le compte et décrivent la
  session. Elles sont à relire avant d'être transmises.
- **Les canaux auxiliaires** (durée des opérations, taille des trames
  chiffrées) et **l'accès physique** à une session déverrouillée.
- **La chaîne d'approvisionnement au-delà de ce qui est vérifié** : `cargo
  audit`, `cargo deny`, versions épinglées et attestation Sigstore des binaires
  publiés, mais aucune revue indépendante de chaque dépendance.

## Secrets et fichiers locaux

### Stockage des secrets

Avash n'écrit **jamais de lui-même un mot de passe en clair sur le disque**, ni
dans `~/.ssh/config` (qui est en clair et n'a d'ailleurs aucune directive pour
un mot de passe). Une seule exception, que vous déclenchez : la procédure
générée depuis le journal des sessions inclut les mots de passe en clair si la
case « Inclure les mots de passe » est cochée (elle ne l'est pas par défaut, et une
boîte native le fait confirmer à chaque génération ; voir « Les documents tirés
du journal »). Ceux qu'Avash mémorise sont confiés au **trousseau du
système** via le crate `keyring` (voir `crates/avash/src/secrets.rs`), et
seulement une fois la connexion acceptée par le serveur (SSH comme bureau
distant) : un mot de passe refusé n'est jamais mémorisé. Celui que vous tapez dans
la fiche d'un bureau, lui, s'enregistre avec elle, sans essai :

- Secret Service (KWallet / GNOME Keyring) sous Linux ;
- Gestionnaire d'identification sous Windows ;
- Trousseau sous macOS.

Le déverrouillage, le chiffrement et la révocation sont délégués au système.

**Supprimer un hôte oublie son mot de passe tout de suite**, sauf si un autre
hôte vise le même compte. Pour que « Annuler » le rende, Avash le garde en
mémoire trente secondes au plus, jamais sur le disque, puis l'efface ; seule la
dernière opération s'annule. L'annulation refuse d'agir si `~/.ssh/config`,
`rdp.yaml`, `folders.yaml` ou, pour un renommage, `tunnels.yaml` a changé
entre-temps. Un mot de passe mémorisé depuis n'est pas remplacé.

Chaque entrée est identifiée de façon lisible (`user@hôte:port/v2`), ce qui
permet de la retrouver et de la révoquer à la main dans l'outil du système. Un
`HostKeyAlias` précède l'hôte (`user@alias/hôte:port/v2`) : deux machines de même
adresse privée derrière deux bastions gardent chacune leur mot de passe.

**Deux comptes distincts n'ont jamais le même identifiant.** Les caractères
`%`, `@`, `:`, `[` et `]` de l'utilisateur et de l'hôte sont encodés en `%XX`,
si bien que l'utilisateur « a@b » sur l'hôte « c » et l'utilisateur « a » sur
l'hôte « b@c » ne partagent pas une entrée, et qu'une adresse IPv6 littérale
reste sans ambiguïté. Le suffixe `/v2` empêche toute confusion avec une entrée
sans suffixe (`user@hôte:port`, ambiguë). Les comptes de bureau distant
suivent la même règle : `rdp:user@hôte:port/v2` et `vnc:…/v2`, encodés de la
même façon ; le `:` nu de leur préfixe ne peut pas venir d'un compte SSH, dont
le `:` est encodé.

Une entrée au format sans suffixe trouvée dans le trousseau n'est relue, puis
rangée sous l'identifiant suffixé (écrite d'abord, retirée ensuite), que si
elle n'a qu'une lecture possible (utilisateur sans `@` ni `:`, hôte sans
`@`) ; une entrée ambiguë n'est jamais relue, et « oublier le mot de passe »
retire les deux formes.

Sous Windows, le Gestionnaire d'identification compare les noms de cible sans
tenir compte de la casse. Un compte qui n'est pas fait seulement d'ASCII sans
majuscule y prend donc un nom cible propre (`%x` suivi de ses octets en
hexadécimal), moins lisible mais sans collision : `Root@srv` et `root@srv`
gardent chacun leur entrée.

Les mots de passe que vous **tapez** dans un terminal n'entrent pas dans le
journal des sessions quand ils sont repérés à la frappe ; ceux que le repérage
manque y restent, chiffrés (voir « Le journal des sessions » plus bas).

**Sous Windows, les mots de passe restent sur la machine.** Le magasin
Windows de `keyring` range par défaut ses identifiants en persistance
« Enterprise » : avec un profil itinérant, ils suivraient l'utilisateur
hors de la machine. Avash les écrit en persistance
« Local Machine » (`CRED_PERSIST_LOCAL_MACHINE`) ; au lancement, une entrée
`*.avash` trouvée en « Enterprise » est relue puis réécrite sous le même nom
en « Local Machine » (une réécriture refusée laisse l'entrée intacte). Le
prix : un mot de passe mémorisé sur une machine n'est pas connu des autres.

### Les mots de passe ne traversent pas l'interface

Le mot de passe d'une connexion enregistrée, SSH comme bureau distant, est lu
par le cœur natif au moment de la connexion. L'interface ne le demande pas au
trousseau et ne le reçoit jamais : elle interroge seulement son existence.

### La mémoire des onglets ne garde aucun secret

L'écran des hôtes retient, dans le stockage de l'interface, la date de la
dernière session de chaque hôte (clé `avash.usages`) : l'alias ou
l'identifiant du bureau, et une date, rien d'autre. Les hôtes épinglés y sont
retenus de même (`avash.epingles`), sans date. Les deux partent avec l'hôte
supprimé. Les dossiers que l'on choisit de protéger, ou de ne plus protéger, y
sont retenus par leur nom (`avash.protection`). Une recherche gardée en vue
(`avash.vues`) y laisse son nom, les mots cherchés, le filtre et le dossier,
jusqu'à ce qu'on la supprime.

Au lancement, l'accueil propose de rouvrir les onglets de la dernière fois
(`<config>/avash/onglets.json`, écrit atomiquement en 0600). Un hôte déclaré y
figure par son alias, un bureau enregistré par son identifiant, une connexion
directe par son seul protocole, hôte, port et utilisateur, au plus huit, et
seulement une fois la connexion établie. Jamais un mot de passe, un chemin de
clé ni une phrase de passe ; une adresse qui porte « @ » ou un blanc, un
utilisateur qui porte « : » (l'écriture `alice:motdepasse@srv`) sont refusés
par le formulaire, par la mémoire du front et par le cœur. Le front recopie
quatre champs nommés (jamais la cible entière, qui garde le mot de passe en
mémoire pour la reconnexion), et le cœur n'a de champ que pour eux, si bien
qu'un secret envoyé par erreur est écarté avant l'écriture ; un test le
vérifie de chaque côté. Rien ne se reconnecte seul : « Rouvrir » est un geste,
puis chaque connexion directe redemande son mot de passe dans la boîte qui dit
la cible entière, port compris.

### Écritures atomiques

`~/.ssh/config`, les quatre fichiers de configuration et `known_hosts` quand
une clé en est retirée sont écrits dans un temporaire créé en 0600 dans le
même répertoire, puis renommés : une coupure ne laisse jamais un fichier vide
ou tronqué. L'apprentissage d'une clé (`known_hosts`) ou d'une empreinte
(`rdp_known_hosts`) ajoute, lui, une ligne en fin de fichier, d'une seule
écriture : une réécriture complète perdrait ce qu'un autre processus vient
d'apprendre. `snippets.yaml`, qui contient des commandes
d'administration, n'est jamais lisible par les autres comptes, même
brièvement.

Une adresse de bureau RDP contenant une espace ou un saut de ligne est refusée :
le fichier d'empreintes se découpe au premier espace, et une telle adresse
produirait une ligne jamais retrouvée, donc un TOFU neutralisé sans alerte.

### Ce que la désinstallation efface

Sous Windows, la case « Supprimer les données de l'application » du
désinstalleur efface la configuration (`%APPDATA%\avash`) et les données
locales (`%LOCALAPPDATA%\avash` : journal des commandes, journal des
sessions, enregistrements), en plus de l'état de la webview. Une mise à
jour, qui désinstalle l'ancienne version avant d'installer la nouvelle,
n'efface rien. Les mots de passe du Gestionnaire d'identification restent,
comme `~/.ssh`, qui appartient à l'utilisateur. Sous Linux et macOS, la
désinstallation laisse configuration, données et mots de passe en place.
Le README (« Désinstaller ») donne, pour chaque système, les commandes qui
effacent le reste, mots de passe compris. Garde :
`scripts/tests/nsis-desinstalle-etat-coeur.sh`.

### Surface d'appel réduite

L'interface n'expose que les commandes que le front appelle effectivement ; une
garde de `./check.sh` vérifie que chaque commande déclarée a un appelant. En
particulier, aucune commande n'exécute une commande arbitraire sur un alias
avec le mot de passe du trousseau.

## Connexions SSH

### Authentification par PAM : ce à quoi Avash répond, et ce à quoi il refuse de répondre

Quand un serveur confie l'authentification à PAM (`keyboard-interactive`), il
pose des questions et le client y répond. Avash répond avec le mot de passe déjà
saisi **uniquement aux invites masquées**, celles dont la réponse ne s'affiche
pas, c'est-à-dire un mot de passe.

Une invite **en clair** n'est pas un mot de passe : c'est un code à usage unique,
une question de sécurité, un choix de second facteur. Y envoyer le mot de passe
le livrerait tel quel au serveur, qui l'afficherait, et n'aboutirait pas. Avash
renonce alors en citant l'invite, plutôt que de tenter à l'aveugle.

Le message par lequel un serveur annonce qu'il ferme la connexion s'affiche dans
le terminal comme venant de lui, sans ses caractères de contrôle et coupé à
200 caractères.

L'authentification à plusieurs facteurs n'est donc **pas encore prise en
charge** : c'est une limite connue.

Le mot de passe ne part qu'**une fois**, dans un seul tour, et à **deux
invites masquées au plus** (le mot de passe et sa confirmation). Chaque réponse
est une copie que russh prend en `String` ordinaire : l'effacement à la
libération (`Zeroizing`) s'arrête à cette frontière, et un serveur qui posait
quarante invites, ou une seconde invite masquée après le mot de passe, en
obtenait autant de copies non effacées dans la mémoire du processus. Au-delà,
Avash renonce en le disant. La copie interne de `authenticate_password` reste,
elle aussi, hors de portée de l'effacement.

### Vérification des clés d'hôte SSH (TOFU)

Avash vérifie la clé d'hôte SSH selon le modèle **TOFU (Trust On First Use)**,
avec la distinction que fait OpenSSH (voir `check_server_key` dans
`crates/avash/src/ssh.rs`) :

- **hôte inconnu** : la clé est apprise au premier contact et ajoutée à
  `~/.ssh/known_hosts`. La barre d'état de la session le signale en orange,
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
  présentée. La clé n'est **jamais réapprise en silence** : l'interface
  propose de la remplacer, mais la question se pose dans une **boîte
  native** (hôte, port, empreinte présentée ; Entrée et Échap gardent
  l'ancienne clé). Elle naît du refus que le cœur vient d'émettre pour cet
  onglet, jamais d'un argument de la page : aucune commande de la page
  n'efface une ligne de `known_hosts`. Sur « Accepter la nouvelle clé », les
  lignes de l'hôte et du port nommés par le refus laissent place, d'une seule
  écriture, à la clé dont la boîte a montré l'empreinte, **et à elle seule** : si
  le serveur en présente une autre à la connexion suivante, elle se refuse. La
  session porte alors la mention orange du premier contact. Ne l'accordez que si
  l'administrateur du serveur vous a confirmé le changement, empreinte comprise.
  Sous `StrictHostKeyChecking yes`, rien ne se propose : la clé se remplace à la
  main. Une clé épinglée par le fichier commun du poste ne se remplace pas non
  plus d'ici : le refus nomme ce fichier ;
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
s'y fier reviendrait à traiter une clé changée comme un premier contact, et à la
réapprendre en silence. Avash lit lui-même les clés enregistrées et tranche dans
`juger_cle_hote`.

Pour qu'un serveur inchangé ne soit pas pris pour un intrus, Avash annonce en
tête les types de clé que `known_hosts` porte déjà pour lui, comme OpenSSH : le
serveur présente alors la clé connue. Cet ordre ne change rien au verdict.

**`known_hosts` se lit comme OpenSSH le lit** (`crates/avash/src/known_hosts.rs`,
d'après `sshd(8)`, section « SSH_KNOWN_HOSTS FILE FORMAT »). La correspondance
d'hôte de russh est une simple égalité de chaîne, et, telle qu'Avash le
compile, elle ignore les lignes hachées : un hôte épinglé par un motif, sous une
autre casse ou par `HashKnownHosts yes` (le défaut de Debian et d'Ubuntu)
passait pour un premier contact, et toute clé présentée était apprise. Avash
fait donc la recherche lui-même :

- le nom cherché est l'hôte **en minuscules**, ou `[hôte]:port` hors du port
  22 ; c'est aussi sous ce nom qu'une clé est apprise ;
- une ligne vaut pour l'hôte si l'un de ses motifs le couvre (`*`, `?`, sans
  tenir compte de la casse), si son condensat `|1|sel|hmac` est celui du nom,
  et si aucun motif nié (`!motif`) ne l'en exclut ;
- le fichier commun (`/etc/ssh/ssh_known_hosts`, sous Windows
  `%PROGRAMDATA%\ssh\ssh_known_hosts`) est lu après celui de l'utilisateur :
  une clé qu'il épingle est vérifiée de la même façon. Avash n'y écrit jamais ;
- une ligne qui vise l'hôte mais dont la clé ne se lit pas fait refuser la
  connexion : l'ignorer ferait d'un hôte épinglé un premier contact. Un
  commentaire en Latin-1 ne gêne pas, dans l'un ou l'autre fichier. Les octets
  nuls se sautent : une clé écrite en UTF-16 (le `>>` de PowerShell), que `ssh`
  ignore, épingle son hôte.

**Les marqueurs d'OpenSSH sont honorés**, jokers compris :

- `@revoked` refuse la **clé** qu'il porte, sur tous les hôtes que son motif
  couvre (`@revoked * …` la refuse partout) ; une autre clé présentée par
  l'hôte suit la vérification ordinaire, comme chez OpenSSH. Une clé révoquée
  illisible, ou un motif haché illisible, est retenu : dans le doute, refuser ;
- `@cert-authority` : Avash ne sait pas valider un certificat d'hôte. Un hôte
  couvert par une autorité n'est **jamais appris** comme un premier contact :
  son identité doit venir de l'autorité, et apprendre la clé ordinaire
  présentée à sa place serait croire n'importe qui. Si la clé présentée est
  déjà épinglée par une ligne ordinaire, la connexion passe.

**Remplacer une clé changée** : sur une clé changée, l'interface propose d'accepter
la nouvelle et de réessayer. L'ancienne part comme avec `ssh-keygen -R` : les
lignes qui citent l'hôte (casse indifférente, lignes hachées comprises), jamais
une ligne marquée. Une ligne qui ne couvre l'hôte que par un motif
(`*.prod …`) épingle aussi d'autres hôtes : le remplacement est alors refusé en entier,
en nommant la ligne, et la correction se fait à la main.

### La route vers l'hôte est celle de `ssh`, ou rien

Un hôte de `~/.ssh/config` derrière un rebond (`ProxyJump`) ou un
`ProxyCommand` n'est pas joignable en direct : ouvrir `HostName:Port` depuis le
poste viserait une autre machine, peut-être sur le réseau local d'un hôtel ou
d'un Wi-Fi invité, qui apprendrait la clé au premier contact et recevrait
l'authentification. Avash suit donc les rebonds `ProxyJump`, chaque maillon
vérifié contre `known_hosts`, et refuse en le nommant un hôte ou un maillon
sous `ProxyCommand`, qu'il ne sait pas exécuter. L'outil en ligne de commande
(`avash run`) suit la même route que l'interface. Les directives écrites avant
le premier `Host`, ou après un `Include`, valent comme chez OpenSSH : pour tous
les hôtes, ou pour le bloc qui précède l'`Include`.

Les motifs de `Host`, guillemets compris, se découpent comme `argv_split`, et ceux
d'`Include` comme `glob(3)`. Un hôte est refusé aussi quand un `Include` qui
s'applique à lui désigne un fichier qu'Avash ne peut pas lire ou ne sait pas
trouver (`%h.conf`), puisqu'il peut porter une autre route, et quand son `Port` est
un nom de service, qu'Avash ne traduit pas, ou un nombre hors bornes. Une note sous la liste nomme le fichier
ou le port.

Avash n'évalue pas les conditions des blocs `Match` (hôte cible, utilisateur
courant, commande à exécuter) et n'applique aucune de leurs directives : un
hôte qu'un `Match` vise peut être joint avec d'autres réglages qu'avec `ssh`.
Quand le fichier (`Include` compris) contient un bloc `Match`, une note sous
la liste des hôtes le dit. Autre écart connu : un `Include` écrit dans un bloc
`Host` (ou en fin de fichier, donc dans le dernier bloc) est conditionnel chez
OpenSSH, qui n'applique le fichier inclus qu'aux hôtes de ce bloc ; Avash
l'applique à tous. Quand un tel fichier déclare des hôtes, que `ssh` ne connaît
donc pas, une note sous la liste le dit et conseille de placer l'`Include` en
tête du fichier. Un test compare la lecture d'Avash à celle d'OpenSSH
(`ssh -G`) sur un jeu de configurations, et n'admet que ces écarts, listés
(`crates/avash/src/tests_lib/tests_ssh_g.rs`). Un autre tire des configurations au
hasard, les modifie par le chemin de l'interface et fait juger le résultat par
`ssh -G` (`tests_tirage.rs`).

Ces directives de clé s'appliquent aussi, à l'hôte comme à chaque rebond
(`regles_dans`) : `HostKeyAlias` donne le nom sous lequel la clé se cherche et
s'apprend ; `StrictHostKeyChecking yes` refuse un hôte inconnu au lieu
d'apprendre sa clé ; une clé épinglée dans un fichier de `UserKnownHostsFile` vaut
comme celles de `~/.ssh/known_hosts`, sans qu'Avash y écrive, et si la directive ne
nomme pas ce dernier, une clé que lui seul connaît se refuse devant une autre clé
épinglée, ou sous `StrictHostKeyChecking yes` ; `IdentitiesOnly
yes` ne laisse l'agent présenter que les clés déclarées, qui passent de toute façon
en premier. Une clé déclarée dont la partie publique ne se lit pas (ancien format
chiffré sans fichier `.pub`) suspend ce filtre, plutôt que d'écarter la bonne.

Chaque `IdentityFile` se présente, dans l'ordre, puis l'agent. Un hôte qui n'en
déclare aucun reçoit ensuite `id_rsa`, `id_ecdsa` et `id_ed25519` de `~/.ssh`,
comme avec `ssh` : le serveur voit donc ces clés publiques. `IdentityFile none`
l'évite, `PubkeyAuthentication no` écarte toute clé, et `IdentityAgent` choisit
l'agent. Une clé refusée ne se représente pas. Devant un mot de passe que le
serveur accepte, trois clés au plus se présentent, pour qu'il ait son tour avant
la coupure.

Un rebond à mot de passe prend le sien dans le trousseau, mémorisé en ouvrant une
session sur lui. Avash ne demande jamais le mot de passe d'un rebond au nom de la
cible.

### Ce qu'une session SSH a établi se lit à l'écran

Chaque session SSH porte une barre d'état : verdict sur la clé d'hôte,
empreinte SHA-256, algorithmes négociés (échange de clés, chiffrement,
intégrité), méthode d'authentification. Le **premier contact** y est signalé
comme tel : la clé vient d'être apprise et personne ne l'a comparée à une
référence, c'est le seul moment où une interception passerait inaperçue.
Comparer l'empreinte affichée à celle que donne l'administrateur du serveur
(`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub`) lève le doute.

Ces valeurs sont relevées par le cœur pendant la poignée de main, jamais
déduites de la configuration, et l'interface les pose en texte : un nom
d'algorithme ou une empreinte ne peut pas y devenir du HTML.

### Protection contre l'injection dans `~/.ssh/config`

Avash écrit et relit `~/.ssh/config`. Avant toute écriture, les champs d'un
hôte sont validés (voir `validate_host` / `validate_config_value` dans
`crates/avash/src/lib.rs`) :

- **tout caractère de contrôle** dans un champ est **rejeté**, tabulation
  comprise. Le saut de ligne (`\n`, `\r`) ouvrirait une directive arbitraire,
  `ProxyCommand` en tête. Le reste du plan de contrôle est tout aussi dangereux
  une fois le fichier relu : `HostName srv\x1b]0;PWNED\x07` rejouerait sa
  séquence d'échappement dans le terminal de qui liste ses hôtes (titre de
  fenêtre réécrit, presse-papiers manipulé par OSC 52). Le message d'erreur
  nomme le point de code fautif ;
- le nom d'hôte ne peut contenir ni espace, ni joker (`*`, `?`, `!`), qui
  s'appliqueraient à d'autres connexions. L'espace entre les maillons d'un
  `ProxyJump` (« bastion, relais:2200 ») se retire à l'écriture : `ssh` la
  refuse, et tout le fichier avec elle. Un maillon qui n'est pas de la forme
  `[utilisateur@]hôte[:port]` est refusé ;
- **aucune valeur écrite ne fait rejeter le fichier par `ssh`** : une
  apostrophe ou un guillemet ouvre, pour OpenSSH (`argv_split`), une citation
  qui doit se refermer, sinon `ssh`, `scp`, `git` et `rsync` refusent **tout**
  le fichier (« invalid quotes »), pour tous les hôtes. Le guillemet double est
  refusé partout ; l'apostrophe l'est dans le nom d'hôte, `HostName` et
  `ProxyJump`, où rien de légitime n'en porte. Dans `User` (`o'brien`) et
  `IdentityFile` (`C:\Users\O'Brien\…`), la valeur est écrite entre guillemets
  doubles, où l'apostrophe est littérale ; une barre oblique inverse
  qu'OpenSSH prendrait pour un échappement (doublée, devant une apostrophe, ou
  finale entre guillemets) y est doublée. Les cibles de fuzz
  `config_ssh`, `mobaxterm_ini`, `putty_session` et `reg_query` vérifient que
  tout hôte accepté (`valider_hote`) se rend en lignes aux guillemets
  appariés et se relit tel quel. Les lignes de commentaire (`#Folder:`,
  `#Tags:`), que `ssh` écarte avant d'en lire les guillemets, peuvent porter
  une apostrophe (dossier `Equipe/O'Brien`) ;
- **ce qu'un shell exécuterait est refusé** dans `HostName`, `User` et
  `ProxyJump` : `` ` ``, `;`, `&`, `<`, `>`, `|`, parenthèses, accolades et
  tiret initial, plus `$` et `\` dans une adresse. `ssh` passe ces valeurs au
  shell quand un `ProxyCommand` emploie `%h` ou `%r` ; il refuse ces caractères
  sur sa ligne de commande, pas dans le fichier. Un export de sessions piégé ne
  peut donc rien faire exécuter à un prochain `ssh` ou `git`.

Supprimer un hôte ou un dossier est refusé si son bloc porte un `Include` : le
message nomme la ligne à déplacer, et rien n'est écrit.

Les noms de dossiers sont normalisés de la même façon (segment portant un
caractère de contrôle retiré, voir `crates/avash/src/folders.rs`).

Les réglages SSH d'un dossier (utilisateur, chemin de clé, rebond) passent par
les mêmes règles, puis sont écrits dans un bloc qu'annonce la ligne
`# Avash-Folder-Settings: <dossier>`. Avash tient ce bloc à jour et n'en crée
aucun tant qu'aucun dossier n'est réglé. Un bloc qui porte un `HostName` n'est
jamais pris pour le sien : c'est un hôte, qu'il garde. Aucun secret n'y entre,
et régler un dossier ne déplace ni n'efface aucun mot de passe mémorisé : un
hôte dont le compte change redemande le sien.

Durcir la seule écriture ne suffit pas : rien ne garantit que le
`~/.ssh/config` relu vienne d'Avash (import maison, éditeur, dotfiles
partagés). Tout champ relu du fichier est donc neutralisé avant affichage :
`sans_controle` pour `avash list`, `etiquetteHote` et `nettoyerPourTerminal`
(`web/filters.ts`) pour l'application, qui écrit dans un vrai terminal. Le flux
du PTY, lui, garde ses séquences : c'est du terminal légitime.

## Réseau et bureaux distants

### Rien d'illimité ne vient du réseau

Toute allocation pilotable par un serveur a un plafond :

- **sortie d'une commande distante** : 1 Mio gardé ; au-delà, la suite est lue
  sans être gardée, 64 Mio ou 2 s au plus, pour obtenir le vrai code de sortie,
  puis le canal est fermé. La sonde d'OS part à chaque ouverture d'onglet : sans
  ce plafond, un serveur répondant `cat /dev/zero` ferait tomber Avash entier.
  La sortie est dite tronquée, et un code qui n'arrive pas est dit inconnu,
  jamais un 0 supposé ;
- **résolution annoncée par un serveur RDP** (`largeur × hauteur × 4`, soit
  17 Gio pour un 65535×65535, rejouable par renégociation) : plafond 8192×8192 ;
- **réassemblage des morceaux d'un canal statique** (`dechunkify`
  d'`ironrdp-svc` : presse-papiers, rdpdr, rdpsnd, drdynvc) : plafond de
  16 Mio, en amont de toute allocation, refus au-delà, contre un serveur qui
  enverrait des morceaux sans jamais poser `CHANNEL_FLAG_LAST`. Sur le canal du
  presse-papiers, un message annoncé plus long est sauté morceau par morceau,
  sans rien garder : il suffit de copier là-bas un grand texte pour en produire
  un, et la session n'a pas à se fermer. Le plafond de 8 Mio du texte du
  presse-papiers borne la transmission au front. L'interface dit les deux ;
- **canal local** entre l'interface et le processus de bureau distant : 32 Mio
  par message. L'interface n'y envoie pas de texte de plus de 16 Mio ;
- **réassemblage d'un message de canal dynamique** (`DATA_FIRST` puis `DATA`,
  `ironrdp-dvc` porté) : plafond de 16 Mio, refusé dès l'annonce de sa taille ;
  **mise à jour fragmentée du chemin rapide** : plafond du `MaxRequestSize`
  annoncé, 8 Mio. Au-delà, la session est fermée ;
- **canal graphique (MS-RDPEGFX)** : un seul canal graphique vit à la fois
  (une création sous un autre identifiant est refusée), si bien que les budgets
  qui suivent valent pour le processus et non par canal. Le même plafond de
  résolution s'applique à `CreateSurface`, au plus 64 surfaces et 512 Mio de
  pixels de surfaces, 16 Mio de cache. Une image posée sur une surface
  (`WireToSurface1`) qui ne tient pas dans sa surface est refusée avant
  décodage, puisque ClearCodec et ses quatre plans NSCodec allouent à la taille
  annoncée. L'état des tuiles du codec progressif (trente-six kilooctets par
  tuile de 64 × 64) s'ajoute au budget des pixels : il n'est gardé que pour les
  tuiles des surfaces vivantes, soit au plus 1,15 Gio au plafond de ce budget.
  Le **travail** est borné aussi : un segment n'écrit pas plus de seize fois
  l'aire des surfaces vivantes (plus 16 Mpx), sans quoi il est abandonné et la
  session fermée ; un `SolidFill` de 65 535 rectangles plein cadre tient en
  524 Ko et demanderait sinon des heures d'écriture dans la tâche qui sert
  aussi l'interface. Une tuile progressive compte à chaque décodage, même
  répétée à la même place ;
- **lecteur partagé** : au plus 512 fichiers ouverts, 256 requêtes en attente
  du disque et 64 Mio d'écritures en vol ; au-delà, la session est fermée ;
- **VNC** : seuls les codages qu'Avash annonce (ZRLE, CopyRect, Raw,
  taille de bureau) sont décodés ; tout autre, inconnu compris, ferme la
  session par une erreur. Un rectangle de 16 octets ne fait donc pas allouer
  une image plein cadre (remplissage Tight), et les CopyRect d'une mise à jour ne
  copient pas plus de seize fois l'écran.

### Un serveur RDP est une entrée non fiable

Vérifier l'identité d'un serveur ne dit rien de la justesse de ce qu'il envoie :
il peut être malveillant, compromis ou simplement abîmé. Les décodeurs du
processus RDP sont donc exercés de deux façons. À chaque vérification, un
**fuzzing par mutation à partir d'enregistrements de session** (deux mires
xrdp, chemin graphique classique ; voir `rdp-sidecar/src/magnetoscope.rs`) et
une garde déterministe du canal graphique (`tests/assemblage_hostile.rs`) :
muter du trafic authentique atteint des chemins que des octets aléatoires
n'atteignent jamais, parce que les premières validations rejettent tout ce qui
ne ressemble pas à du RDP. Le canal graphique (EGFX, RemoteFX Progressive,
ClearCodec), la sécurité RDP standard, le client VNC et les chemins dictés par
le serveur ont en plus leurs cibles de fuzzing guidé par la couverture
(`fuzz/`). Les décodeurs dont une panique reste possible sur un flux corrompu
(ZGFX, conversion de couleurs) sont confinés par `catch_unwind` : une image
illisible n'arrête pas la session, et une garde refuse `panic = "abort"` dans
le profil du processus.

Les copies vendorisées de `rdp-sidecar/vendor/` corrigent ainsi, trouvés par ce
fuzzing, une écriture hors du tampon d'image (un serveur qui annonce plus de
lignes que le rectangle n'en contient) et un débordement arithmétique (un
rectangle aux bords dans le désordre). Rust arrête de telles écritures, sans corruption mémoire ni
exécution de code, mais le processus mourrait, emportant la session : c'est le
déni de service que la règle « aucune entrée ne fait paniquer » écarte.

### Mot de passe RDP transmis par stdin

Le mot de passe RDP est passé au sidecar `avash-rdp` **sur son entrée standard
(stdin)**, jamais en argument de ligne de commande (voir
`crates/avash-ui/src/rdp.rs` et `lire_mot_de_passe` dans `rdp-sidecar/src/args.rs`).
Il n'apparaît donc **pas dans `/proc/<pid>/cmdline`** ni dans la liste des
processus, où tout utilisateur de la machine pourrait le lire. Le processus le
garde dans une mémoire effacée à la libération ; les copies que tiennent les
bibliothèques (configuration de connexion d'IronRDP, CredSSP, clé DES du VNC)
restent hors de cette garantie.

Une coupure de la connexion **pendant** l'authentification réseau (NLA) n'est
jamais prise pour une session ouverte puis fermée : un serveur ancien coupe
ainsi sur un mot de passe faux. Le message le dit, et rien n'est rejoué :
présenter deux fois un mot de passe faux rapprocherait le compte de son
verrouillage.

### Le processus RDP n'est jamais cherché en chemin relatif

Le processus `avash-rdp` est cherché à côté de l'exécutable, à un chemin absolu
de développement, ou pas du tout (erreur nommée) ; jamais depuis le répertoire
courant, où un autre compte aurait pu déposer un binaire qui recevrait le mot
de passe RDP. `AVASH_RDP_BIN` n'est honorée que si elle est absolue.

### Canal local du sidecar RDP

Le flux entre l'application et le sidecar passe par un WebSocket qui écoute
**uniquement sur `127.0.0.1`**, sur un port éphémère. La première trame que le
sidecar attend est un **jeton aléatoire** de 128 bits généré à son démarrage :
toute connexion qui ne le présente pas est rejetée. Cela empêche un autre
processus local de se brancher sur la session.

Le sidecar **boucle** sur les connexions entrantes, avec un délai de garde par
tentative : une connexion intruse est rejetée sans que la session tombe. Le
port s'ouvre avant que l'interface n'en soit avertie, et un WebSocket n'est pas
soumis à la politique d'origine pour *établir* la connexion : n'importe quel
processus local, ou une page web, pourrait sinon fermer une session établie ou
occuper la place de l'interface.

Ce que ce canal protège, et ce qu'il ne prétend pas protéger. La page qui
tourne dans la webview connaît le jeton : un script qui aurait pris la main sur
elle (dépendance front compromise, outils de développement) peut donc envoyer
au bureau distant ce que la page envoie, frappes, souris, presse-papiers, comme
il peut écrire dans un terminal SSH par la commande `pty_write`. La page est la
frontière de confiance de l'application, pas une menace contre laquelle le
natif se défendrait. Ce qu'un tel script ne peut pas faire, c'est sortir des
limites de ce que l'utilisateur a voulu : offrir un fichier local que
l'utilisateur n'a pas désigné (le processus RDP n'accepte que les chemins que
le natif lui a annoncés), envoyer un fichier par SFTP dans le même cas,
écraser un fichier existant à l'arrivée, accepter une réception de fichiers
d'un bureau distant ou en choisir le dossier, ou faire ouvrir par le
gestionnaire de fichiers un autre dossier que ceux de réception créés par
l'application. Ni, sans un clic dans une boîte native que la page ne peut
pas remplir :

- oublier la clé d'hôte SSH d'un serveur (voir « Vérification des clés d'hôte
  SSH ») ;
- faire suivre un mot de passe mémorisé vers une autre adresse : modifier
  l'adresse, le port ou le protocole d'un hôte ou d'un bureau laisse le secret
  sous l'ancien compte, sauf accord dans la boîte « Reprendre le mot de passe
  mémorisé ? », qui nomme les deux comptes. Le natif tient l'ancien compte de
  la fiche enregistrée, jamais d'un argument de la page ; un compte qui porte
  déjà un secret le garde. Changer seulement l'utilisateur, sur le même
  serveur, déplace sans question ;
- partager un dossier avec un bureau : un dossier désigné pour un envoi
  (boîte de fichiers, dépôt sur la fenêtre) ne sert pas de dossier partagé ;
  un dossier choisi par la boîte de dossiers ne vaut que pour le premier
  serveur (hôte, port, utilisateur) qui s'en sert, et une fiche qu'on
  repointe vers un autre serveur perd le sien tant qu'on ne l'a pas choisi
  de nouveau ;
- prêter l'agent SSH du poste (copie directe) ;
- ouvrir un shell de l'ordinateur (voir « Le terminal local »).

Ces boîtes, comme celles de la sécurité RDP standard, du VNC en clair et de
la réception de fichiers, ne s'ouvrent qu'une à la fois pour toute
l'application, avec un répit après un refus pour la même cible : changer de
numéro d'onglet n'en ouvre pas une seconde.

Le message `RECEVOIR` n'est qu'un signal de départ : le processus RDP annonce
chaque lot au natif sur sa sortie standard, le natif demande le consentement
dans une boîte native, crée le dossier du lot et écrit
`ACCORD <lot> <empreinte> <dossier>` sur l'entrée standard du processus, qui
refuse tout `RECEVOIR` sans accord de ce lot et de cette liste ; un accord ne
sert qu'une fois et tous sont oubliés à chaque nouveau lot et à chaque
reconnexion. Le protocole entre le natif et le processus RDP est décrit en tête
de `rdp-sidecar/src/main.rs`. Un autre processus de la machine, même du même
compte, n'atteint pas le canal sans le jeton, qui ne passe ni par la ligne de
commande ni par un fichier.

### Vérification du serveur RDP (TOFU)

La bibliothèque RDP accepte par construction n'importe quel certificat TLS : il
n'existe pas d'autorité de certification dans ce contexte. Avash applique donc
au RDP le même modèle qu'au SSH : l'empreinte SHA-256 de la **clé publique** du
serveur est mémorisée au premier contact dans `~/.config/avash/rdp_known_hosts`,
et toute clé différente fait **refuser la connexion**, avec les deux empreintes
affichées.

La vérification a lieu **avant CredSSP/NLA**, c'est-à-dire avant que le moindre
identifiant ne soit transmis. On épingle la clé plutôt que le certificat entier :
une reconduction de certificat à clé inchangée ne déclenche pas de fausse alerte.

Un certificat est public : l'épinglage ne vaut que si le serveur prouve qu'il
en possède la clé privée. Avash vérifie donc la **signature de la poignée de
main TLS** contre la clé du certificat présenté, en RDP comme en VNC sous TLS,
et refuse la connexion si elle est fausse ; seule la chaîne de certification
n'est pas jugée. Un binaire publié ne journalise jamais les secrets de session
TLS : `SSLKEYLOGFILE` n'est honorée que par un binaire de développement.

Si le changement est légitime (serveur réinstallé), retirer la ligne
correspondante de `rdp_known_hosts`.

### NLA exigé par défaut, repli vers TLS seul sur décision explicite (RDP)

C'est le serveur qui choisit le protocole de sécurité parmi ceux que le client
annonce. Annoncer `PROTOCOL_SSL` revient, la documentation d'IronRDP le dit mot
pour mot, à lui signifier qu'on **accepte de renoncer à NLA**. Un serveur
répondant « SSL seul » fait alors sauter CredSSP, et le mot de passe part dans le
*Client Info PDU*, sans authentification mutuelle du serveur.

Par défaut, Avash n'annonce que `HYBRID` : un serveur incapable de NLA fait
échouer la négociation. C'est au **premier contact**, le seul moment où
l'épinglage ne protège pas encore, que cette différence compte le plus.

Certains serveurs légitimes n'offrent pourtant pas NLA (un xrdp dont le module
PAM n'est pas configuré, par exemple). Quand la négociation échoue pour cette
raison (refus explicite du serveur ou coupure brutale pendant l'échange),
l'interface le signale et propose **« Se connecter sans NLA »**, précédé d'un
avertissement. Sur accord de l'utilisateur, ce choix est retenu **pour ce seul
bureau** (`sans_nla: true` dans `~/.config/avash/rdp.yaml`) : le processus reçoit
alors `--sans-nla` et annonce `HYBRID` **et** `SSL`, laissant le serveur choisir ;
NLA reste préféré s'il sait le faire. L'épinglage TOFU reste actif dans tous les
cas : seule l'authentification mutuelle CredSSP du premier échange est
abandonnée, pas la vérification de la clé du serveur.

L'accord survit à une modification de la fiche qui garde le serveur
(renommer, ranger, changer l'utilisateur) et tombe si l'hôte, le port ou le
protocole change ; même règle pour le TLS hérité (`tls_herite: true`). Pour
rétablir l'exigence de NLA sur un bureau, retirer la ligne `sans_nla: true`
qui le concerne dans `rdp.yaml` : aucun élément d'interface ne le fait.

### Sécurité RDP standard : un mode dégradé, sur décision explicite

Certains serveurs ne proposent ni TLS ni NLA, seulement la sécurité d'origine
de RDP (MS-RDPBCGR §5.3) : un échange de clé RSA, puis RC4. Le cas le plus
courant n'est pas un choix de l'administrateur : un xrdp Debian ou Ubuntu
réglé sur `security_layer=negotiate` tourne sous l'utilisateur `xrdp`, sa clé
privée (`/etc/xrdp/key.pem`, la clé « snakeoil » du paquet `ssl-cert`) n'est
lisible que du groupe `ssl-cert`, auquel `xrdp` n'appartient pas. TLS n'y
démarre jamais, son journal le dit (`Cannot read private key file …
Permission denied`), et il retient l'ancienne sécurité pour toute connexion.
Le remède est côté serveur (`adduser xrdp ssl-cert`, puis redémarrer xrdp) ;
à défaut, Avash sait parler cette sécurité, en la traitant pour ce qu'elle
est.

#### Ce que ce mode ne protège pas

Rien ici ne peut le réparer, et la boîte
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

#### Ce qu'Avash fait pour que ce mode ne serve que là où il est inévitable

- *refus par défaut, et une question à laquelle la page ne peut pas répondre.*
  Le processus RDP remonte un marqueur (`[AVASH_RDP_SECURITE_STANDARD]`),
  reconnu seulement en tête de son message d'erreur et pour une ouverture
  RDP (un texte du serveur qui le reprendrait ne pose aucune question) ; la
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
  « sans NLA » et de « TLS hérité » : aucun n'en donne un autre. Ces deux
  derniers se demandent encore par une boîte de la page ;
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
  connexion, sans rien réécrire. Un serveur reconfiguré, qui passe de RC4 à
  TLS, est refusé lui aussi tant que l'ancienne épingle est là, mais le message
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
  d'utilisateur, ni le mot de passe, ni le nom de la machine cliente, et aucun canal
  n'y est annoncé. (La première tentative ordinaire, elle, a déjà envoyé le
  nom d'utilisateur dans son témoin, comme pour toute connexion RDP.) Un
  accord **mémorisé** ne vaut que si une épingle `rsa:` existe pour l'hôte et
  concorde : sans elle (ligne retirée, fichier perdu, fiche recopiée
  ailleurs), la question est reposée, et jamais une clé nouvelle n'est
  épinglée sous un accord mémorisé. « Toujours pour cet hôte » ne s'inscrit
  dans la fiche (`securite_standard: true` dans `rdp.yaml`) qu'une fois la
  session effectivement ouverte sous cette clé, sur l'annonce du processus
  RDP ;
- *une clé courte se dit.* En dessous de 1024 bits (512 pour le certificat
  propriétaire d'un Windows), la boîte dit que le trafic enregistré pourra
  être déchiffré plus tard, mot de passe compris, et que l'épinglage n'y
  change rien ;
- *RC4 à 128 bits seulement.* Le client n'annonce que cette méthode. Un
  serveur qui impose 40 ou 56 bits (`crypt_level=low` ou `medium` sur xrdp),
  aucun chiffrement (`none`), un niveau où il ne chiffre pas ce qu'il envoie,
  ou la variante FIPS (3DES, non éprouvée et donc non livrée), est refusé
  avec le réglage à changer ;
- *en session,* toute donnée reçue en clair ou dont la signature est fausse
  ferme la connexion. Seule exception, l'échange de licence du début, que
  les serveurs envoient en clair : dès la première donnée chiffrée du
  serveur, plus rien n'est admis en clair, même sous le drapeau de licence.
  Une redirection de serveur est refusée sous ses deux formes (le paquet
  `SEC_REDIRECTION_PKT` et le PDU de partage de type 0x0A) ;
- *le nom d'utilisateur n'est pas protégé,* ni dans ce mode ni dans les
  autres : il part en clair dans la requête X.224 (témoin `mstshash`), avant
  toute négociation. En sécurité standard, il part aussi dans la demande de
  licence du client quand le serveur en réclame une (licence RDS côté
  Windows ; xrdp n'en réclame pas), en clair si le serveur n'annonce pas
  savoir la lire chiffrée, annonce que quelqu'un sur le réseau peut
  effacer. Le nom de la machine cliente n'y figure pas (un identifiant matériel nul en
  tient lieu). Le mot de passe, lui, ne part que chiffré ;
- *à l'écran,* l'onglet porte la marque « RC4 » tant que la session vit. Elle
  vient du processus RDP, d'après le transport effectivement monté : un
  serveur revenu à TLS n'est pas marqué, même sous un accord mémorisé.

#### Risques résiduels, assumés

Le premier contact n'est protégé par rien :
quelqu'un placé sur le réseau à ce moment peut présenter sa propre clé, que
l'utilisateur acceptera et qu'Avash épinglera. Un accord « toujours pour cet
hôte » laisse quelqu'un qui tient le réseau intercepter les connexions
suivantes **s'il présente la clé épinglée**, ce qu'il ne peut faire qu'en
ayant cassé ou volé la clé du serveur (réaliste pour 512 bits, et la boîte
le dit). Si le serveur passe un jour à TLS sans que l'accord soit retiré, la
sonde le rejoint en TLS tant que personne ne falsifie sa réponse ; s'il la
falsifie, il lui faut encore la clé épinglée. Quelqu'un qui peut écrire dans
`rdp_known_hosts` ou `rdp.yaml` peut tout défaire, comme pour le TOFU SSH :
ces fichiers sont au compte, en 0600.

L'accord se retire dans la fiche du bureau, qui le montre par une case
cochée (la décocher puis enregistrer). Il porte sur un trio (hôte, port,
utilisateur) : le retirer d'une fiche le retire des autres fiches de ce
même trio, par lesquelles il vaudrait encore. Il tombe aussi de lui-même si
l'hôte, le port ou l'utilisateur de la fiche changent. Ce mode est à réserver
à un réseau de confiance ; hors de là, passer par un tunnel SSH vers le
serveur.

Vérifié contre des xrdp en conteneurs à chaque passage de la conformité
(`scripts/conformite.sh standard` et `xfce`) : refus par défaut, connexion
sur accord, épinglage sous `rsa:`, refus sans question d'un hôte connu en
TLS, accord mémorisé lié à l'épingle, refus de RC4 à 40 bits,
renouvellement des clés tous les 4096 paquets, et non-abaissement d'un
serveur capable de TLS. La boîte native ne se pilote pas par WebDriver : ses
textes, ses issues et l'accord qu'elle donne sont éprouvés côté Rust.

### Le lecteur partagé ne sort pas de son dossier

Partager un dossier avec un bureau RDP (fiche du bureau, « Dossier partagé »)
donne au serveur un lecteur qu'il pilote entièrement : c'est lui qui nomme les
chemins à ouvrir, lire, écrire ou supprimer. Un serveur hostile, ou compromis,
nommerait `..\..\.ssh\id_ed25519`. Chaque chemin est donc ramené sous la
racine partagée **avant toute ouverture** (`rdp-sidecar/src/disque.rs`) : les
composants `.` et `..`, les préfixes de disque et les flux ADS sont refusés,
et un lien symbolique en dernier composant n'est pas suivi (un lien vers `/etc`
déposé dans le dossier ne donne rien).

Le contrôle à l'ouverture ne suffit pas : une poignée sert ensuite à énumérer,
renommer, supprimer, et le serveur peut renommer entre-temps un dossier parent
pour que l'ancien chemin désigne un lien vers l'extérieur. Tout accès, à
l'ouverture comme à chaque usage d'une poignée, se fait donc **relativement au
descripteur de la racine**, ouvert une fois pour toutes (`cap-std` :
`openat2` avec `RESOLVE_BENEATH` sous Linux, résolution pas à pas ailleurs) :
un chemin qui sortirait de la racine, lien compris, est refusé par le système
au moment même de l'accès. Un dossier renommé fait suivre les poignées ouvertes
en dessous, un nom supprimé périme les autres poignées qui le désignaient, et
remplacer ce qu'une autre poignée tient ouvert est refusé : une poignée ne
désigne jamais autre chose que ce qu'elle a ouvert. L'attribut « lecture
seule » n'est appliqué qu'aux fichiers, par leur descripteur : posé sur un
dossier, racine comprise, il est ignoré (sous Windows, il n'empêche pas d'y
créer ; sous Unix, il interdirait toute écriture dans le dossier partagé).

Rien n'est partagé sans un dossier renseigné, et rien d'autre que ce dossier ne
l'est ; le reste de la machine n'existe pas pour le serveur. Les accès sont ceux
de l'utilisateur qui lance Avash, ni plus ni moins.

### Le presse-papiers n'est partagé que sur décision

Partager le presse-papiers avec un bureau distant revient à confier son contenu,
souvent un mot de passe qu'on vient de copier, à un serveur qui peut le
réclamer dès qu'on le lui annonce. Avash ne l'annonce donc pas au simple retour
sur sa fenêtre : le presse-papiers ne part que depuis la session active, sur un
geste dans le bureau distant, un clic ou une touche de collage (`Ctrl+V`,
`Maj+Inser`) tapée dans le bureau. Le partage est révocable (`Ctrl+K`, « Ne
plus partager le presse-papiers avec les bureaux RDP »), et le choix est
retenu d'un lancement à l'autre.

Le réglage vaut dans les **deux** sens : un bureau distant qui remplacerait en
boucle le presse-papiers local ferait coller dans un terminal local la
commande de l'attaquant au lieu de celle qu'on vient de copier. Refusé, le
partage n'est ni annoncé ni réclamé au serveur : le processus RDP en est
informé, pas seulement l'interface, et une offre de fichiers déposée pendant
que le partage est coupé ne part pas (pas même la liste des noms).

Un bureau en arrière-plan ne change pas le presse-papiers du poste : ce qu'il
copie attend qu'on y revienne, et ne s'applique pas si le poste a copié autre
chose entre-temps. Seule exception, les trois secondes qui suivent un geste dans
ce bureau (clic, `Ctrl+C`, `Entrée`), pour qui copie puis change d'onglet aussitôt.

Un fichier que le serveur offre sans en donner la taille est reçu sous un
accord donné pour une taille inconnue, que la boîte de consentement dit telle
(« taille inconnue », ou « au moins » la somme des tailles connues) plutôt
que 0 o : la taille qu'il annonce ensuite doit laisser au moins 1 Gio libre
sur le volume du dossier de réception, sinon le fichier est refusé avant le
premier octet. Le fichier de travail (`.part`) d'une réception interrompue
est retiré, y compris quand le processus sort à la fin de son entrée
standard : fermer l'onglet ferme cette entrée et laisse une seconde au
processus pour sortir de lui-même, avant de le tuer.

**Le codage du texte en VNC est deviné, pas négocié.** RFB 3.8 transporte le
presse-papiers en Latin-1 (RFC 6143), mais la plupart des serveurs actuels y
mettent de l'UTF-8. Avash lit un `ServerCutText` en UTF-8 quand ses octets
forment de l'UTF-8 valide avec au moins une séquence multi-octets, ou quand
leur seule faute est une séquence coupée à la fin après de l'UTF-8 (un serveur
qui tronque à une borne d'octets ; la séquence coupée devient « � ») ; sinon en
windows-1252, sur-ensemble du Latin-1 que parlent UltraVNC et TightVNC sous
Windows (« ’ », « “ », « € », « – »). Une fois l'UTF-8 vu, la session écrit
aussi ses `ClientCutText` en UTF-8 ; jusque-là en windows-1252, sauf un texte
que 1252 ne sait pas écrire (un idéogramme), envoyé en UTF-8 plutôt
qu'amputé : un serveur strictement Latin-1 en affichera les octets (« 漢 »
devient « æ¼¢ »). Le texte reçu est borné à 16 Mio avant toute allocation.
Au-delà, jusqu'à 256 Mio, il est lu et jeté par petits morceaux : l'interface le
dit dès l'annonce et la session continue, l'image attendant derrière lui puisque
RFB n'a qu'un flux. Plus long encore (le protocole va jusqu'à 4 Gio), la session
se ferme aussitôt en le disant. Un serveur qui annonce un texte sans l'envoyer
fige sa propre image, pas l'application : l'onglet se ferme toujours. Un
collage de plus de 16 Mio n'est pas envoyé, en RDP non plus : l'interface le
dit, et la session continue. Limites connues : un texte
1252 qui se trouve former de l'UTF-8 valide (« Ã© ») est relu à tort ; un
serveur UTF-8 qui n'a encore rien envoyé d'accentué reçoit le premier collage
accentué en 1252, que certains serveurs (dont rustvncserver) écartent sans
rien dire. Le pseudo-encodage « Extended Clipboard » (UTF-8 compressé,
négocié) réglerait ces deux cas pour les serveurs qui le connaissent ; il n'est
pas implémenté : ce serait un second parseur, compressé, sur une entrée non
fiable. Le décodage a sa cible de fuzz (`vnc_texte_coupe`).

## Journaux et documents

### Le journal des commandes : coupé par défaut, et ce qu'il garde

Le journal des commandes note sur le disque ce que l'on fait sur des serveurs :
c'est une trace d'audit, et donc une donnée sensible. Il est **coupé par
défaut** et s'allume à la palette (`Ctrl+K`, « Activer le journal des
commandes en clair ») ; une connexion peut en être exclue, ou être la seule
journalisée, par son menu. Un onglet journalisé porte un repère. Une console
série ne l'est jamais, un terminal local non plus.

Sa fenêtre lit **aussi** les commandes des journaux de session, coupés par
défaut et chiffrés (plus bas) : l'interrupteur ne commande que ce journal en
clair, un fichier par jour, qu'on peut laisser coupé. Ce que la fenêtre tire
des sessions est déchiffré hors du fil de l'interface et passe par les mêmes
règles que les documents : jamais les frappes, jamais une commande dont la
ligne touche un secret tapé, et la commande comme le répertoire masqués avant
d'atteindre la page.

**Ce qui est noté** : la ligne de commande telle qu'elle était à l'écran quand
elle est partie, avec l'heure, le libellé de la connexion et sa cible
(`utilisateur@adresse:port`), et son code de retour quand le shell distant envoie
les marqueurs OSC 133. Sans ces marqueurs (bash ou zsh non préparés, fish 3,
PowerShell, cmd), il n'y a pas de code de retour, et une commande sur
plusieurs lignes (continuation par `\`, here-doc) est notée ligne par ligne.
Ce ne sont pas les frappes : ce qui ne s'affiche pas n'est pas noté. Un mot de
passe tapé à l'invite de `sudo`, de `passwd` ou d'un `read` après `stty -echo`
ne s'écrit pas à l'écran et n'entre donc pas dans le journal ; un scénario bout
en bout le vérifie sur une session SSH. Quand les frappes ne sont que des
caractères ordinaires, la ligne qu'elles donnent doit se lire à l'écran, au
bout d'une ligne affichée depuis la frappe, faute de quoi rien n'est noté : la
sortie d'un programme écrite sur la ligne d'un secret n'est pas prise pour une
commande. Un programme qui réaffiche lui-même ce qu'on a tapé sans écho le met
à l'écran, et donc dans le journal.

**Ce qui n'est pas noté** : ce qui se tape en plein écran (`vim`, `less`,
`top`, et le shell lancé dans tmux ou screen, qui tiennent l'écran alterné :
seule la commande `tmux` est notée, le repérage des mots de passe, lui, y
reste actif), une ligne qui commence par une espace (comme
`HISTCONTROL=ignorespace`, c'est le moyen de passer une commande sans trace),
avec les marqueurs OSC 133 les lignes suivantes de la même commande (suite par
`\`, here-doc) jusqu'à son lancement, une invite, une fin ou Ctrl+C, et ce
qu'on répond à un programme qui tourne.

**Serveur SSH de Windows Server 2022.** Son pseudo-terminal (ConPTY) transmet
un marqueur OSC 133 dès qu'il le lit, avant le texte qu'il tient encore en
attente : la fin d'une commande brève peut arriver avant sa sortie. Dans un
document généré, cette sortie manque alors sous la commande ; la commande et
son code de retour restent justes. Windows Server 2025 transmet le tout dans
l'ordre.

**Une commande tapée en avance** (pendant que la précédente tourne) est notée,
et elle seule. Un shell qui annonce la fin de ses commandes sans leur début (bash
avant 4.4, dont celui de macOS, n'a pas de quoi) se lit comme un shell sans
marqueur ; dans un document, sa commande d'avance retrouve sa sortie et son code
par la ligne que le shell réaffiche, et une ligne écartée entre les deux arrête
cette recherche. Avec les marqueurs OSC 133, une ligne validée pendant qu'une
commande tourne va soit au programme (un mot de passe, une réponse), soit au
shell, qui la lira à son retour : on ne le sait qu'après. Le relevé garde donc
ces lignes en mémoire dans la page (les seize dernières, 4096 caractères
chacune au plus), et n'en note une que si le shell la réaffiche à son invite,
après la fin de la commande, puis annonce qu'il la lance. L'écho brut que le
terminal distant écrit pendant la frappe ne compte pas : la réponse tapée avec
écho à la question d'un programme n'est pas une commande. Ce qui n'a pas été
repris est oublié au lancement suivant, à Ctrl+C, à l'entrée en plein écran,
et au plus tard 1,5 s après la fin de la commande. Une ligne validée avant
que l'écho de la précédente ne soit revenu (liaison lente, `make` Entrée puis
une seconde ligne et Entrée) suit la même règle : elle attend le lancement de
la précédente, puis n'est notée que si le shell la réaffiche à son invite et
la lance. Une telle ligne faite de touches d'édition (rappel de l'historique
par les flèches) ne se déduit pas des frappes : elle n'est pas notée, et le
document de session la compte parmi les commandes lancées sans relevé. Limite assumée : pendant
qu'une commande tourne, un mot de passe tapé pour elle reste dans la mémoire
de la page jusque-là (il y passe déjà frappe par frappe ; le journal de
session, lui, le retire s'il le repère) ; il n'est jamais écrit au journal des
commandes. Un serveur qui réafficherait lui-même, après la fin de la commande
et dans ce délai, le texte exact qu'on vient de lui taper sans écho, puis
annoncerait un lancement, le ferait noter : c'est le cas déjà dit du programme
qui met à l'écran ce qu'on a tapé.

**Les secrets écrits dans la commande elle-même** sont masqués avant
l'écriture, par le cœur : `NOM=valeur` quand le nom désigne un secret
(`PGPASSWORD`, `GITHUB_TOKEN`…), où que l'affectation soit dans le mot
(`--set auth.postgresPassword=…`, `--from-literal=password=…`,
`-Ddb.password=…`, `--env=NOM=…`, `$env:NOM=…`, chaîne de connexion
`"host=… password=…"`), les jetons au format connu (GitHub, GitLab, Vault,
AWS, Slack…) où qu'ils soient, les options `--password=…`, `--token …` et
apparentées, à un seul tiret aussi (`-storepass …`, `-Password …`), les valeurs
d'un corps JSON (`"password":"…"`), `-pSECRET` des outils MySQL et MariaDB (`mariadb-check`,
`mysqlbinlog`…, noms en `.exe` et chemins Windows compris), `sshpass -p`, `curl -u
utilisateur:motdepasse`, `-U` et `--proxy-user` (formes collées et groupées
comprises : `-pSECRET`, `-vpSECRET`, `-su u:p`), les en-têtes `Authorization:`,
`PRIVATE-TOKEN:`, `X-Vault-Token:`, `Cookie:`, le mot de passe d'une URL
`schéma://utilisateur:motdepasse@hôte`, celui de `docker login -p`,
`redis-cli -a` et `htpasswd -b` (pris par rang : fichier, utilisateur, mot de
passe, ou utilisateur et mot de passe avec `-n` ; redirections et leur cible
ignorées, opérateurs du shell collés à un mot coupés comme le fait bash), et
ce qui précède dans une commande passée entre guillemets à un programme qui
l'exécute (`ssh hôte '…'`, `sh -c '…'`, `bash -c`, `su -c`, `sudo sh -c`),
masquée comme une commande. Guillemets et barres obliques inverses n'y
changent rien : `my\sql -pSECRET` et `export "DB_PASSWORD"="…"` se lisent
comme le shell les lit.
Sont aussi masqués : `NOM = "…"` avec des blancs (`$password = "…"` de
PowerShell), `ConvertTo-SecureString "…"`, la valeur d'un nom de secret après
`set` ou `setx`, `IDENTIFIED BY '…'` et `PASSWORD '…'` en SQL, une variable en
capitales finissant par `_KEY`, et l'option de mot de passe de `plink`, `pscp`,
`ldapsearch`, `sqlcmd`, `smbclient` et `xfreerdp`. De même, chez le programme que
la commande lance et chez lui seul (`-p` est un port pour `ssh` et `docker run`) :
`mongo -p`, `twine -p`, `psexec -p`, `az login -p`, `zip -P`, `7z -pX`,
`ipmitool -P`, `ssh-keygen -N` et `-P`, `mysqladmin password`, `enable secret`,
`wmic /password:`, `cmdkey /pass:` et les cookies de `curl -b`.
C'est une heuristique, et elle a des limites : un secret passé sans nom qui le
désigne (argument positionnel, `echo motdepasse | sudo -S …`) ressemble à
n'importe quel mot et reste dans le journal, comme il reste déjà dans
l'historique du shell sur le serveur. Une commande qui doit porter un secret se
tape précédée d'une espace.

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
journal de l'application : jamais dans `AppData\Roaming`, qu'un profil
itinérant ou une redirection de dossiers recopierait hors de la machine (des
fichiers trouvés sous `AppData\Roaming` y sont déplacés au lancement, sans
écraser ce qui s'y trouve). Les bits 0600 et 0700 n'existent pas sous
Windows : ces fichiers prennent les droits hérités du profil de l'utilisateur
(`AppData\Local` n'est ouvert qu'à lui, au système et aux administrateurs),
sans ACL propre à Avash. Les jours au-delà de la durée de conservation
(90 jours par défaut, réglable de 30 jours à 2 ans dans la fenêtre du journal)
sont effacés au démarrage ; seuls les fichiers qui portent un nom de jour sont
touchés. Cette purge ne part que si la durée se relit : un stockage de la page
perdu ou refusé n'applique pas la durée par défaut à sa place. Un journal
dont la durée n'a jamais été touchée, même éteint depuis, suit celle que montrent
les réglages.
Raccourcir la durée se confirme d'abord, en disant ce qui va être effacé. L'export passe par la boîte « Enregistrer sous » native, jamais par un
chemin venu de la page. Les caractères de contrôle sont retirés avant
l'écriture, et la fenêtre affiche les commandes en texte : une commande relue
ne peut jouer ni séquence de terminal ni HTML.

### Le journal des sessions : coupé par défaut, chiffré, et ce qu'il garde

Avash peut enregistrer chaque session **SSH et série** sur la machine, pour
relire une période passée et en tirer une procédure, un compte rendu ou un
audit (voir « Les documents tirés du journal » ci-dessous). L'enregistrement
est **coupé par défaut** : rien n'est écrit tant que vous ne l'avez pas activé
dans les Réglages. Chaque onglet porte un voyant qui dit s'il est
enregistré. Les bureaux RDP et VNC ne sont pas enregistrés.

Un journal qui existait avant ce défaut garde les siens : si des sessions
sont déjà enregistrées, l'enregistrement reste actif et la conservation reste
d'un an, et Avash l'écrit dans `journal.yaml` au lancement. Changer de version
ne coupe pas un enregistrement en place et ne purge rien de plus. Un
`journal.yaml` présent mais illisible ne dit plus ce que vous aviez coupé : rien
ne s'enregistre, et Avash ne le réécrit pas.

#### Activer et couper l'enregistrement

L'enregistrement s'active et se coupe pour toutes les sessions (case
« Enregistrer les sessions SSH et série » des Réglages) ; activé, il se
coupe aussi pour un hôte (son menu, « Ne pas enregistrer les sessions de cet
hôte »). Coupé, **rien** de la session n'est
écrit, pas même son ouverture, et le voyant de l'onglet devient un trait :
« Session non enregistrée ». Le réglage vit dans `journal.yaml`, côté natif
(`record_sessions`, `unrecorded_hosts`, par alias), et non dans le stockage de
la page. Il vaut pour les sessions qui s'ouvrent **ensuite** : une session
déjà ouverte garde l'état de son ouverture, enregistrée ou non, jusqu'à sa
fermeture.

Couper ne demande rien. **Activer ou reprendre** l'enregistrement, pour tous
ou pour un hôte, se confirme dans une **boîte native**, que la page ne peut ni accepter
seule ni faire paraître en boucle (un refus récent écarte la question) : un
script de la page n'allume pas en silence l'enregistrement des frappes. Pour la même raison, une exception ne disparaît que par
cette boîte : un hôte renommé la garde sous ses deux noms, et un hôte supprimé
puis recréé sous le même alias reste non enregistré.

#### Ce qu'il garde, et le mot de passe tapé qu'il n'écrit pas

La sortie affichée (`out`), les frappes et les collages (`in`), les commandes
lues à l'écran avec leur répertoire courant (`cmd`), leur code de retour
(`exit`), les redimensionnements, l'ouverture (hôte, port ou débit,
utilisateur, alias, empreinte de la clé d'hôte, version d'Avash, heure UTC et
décalage local) et la fermeture.

**Un mot de passe repéré à la frappe n'est pas écrit.** La saisie reconnue
comme secrète (à l'invite de `sudo`, de `passwd` ou d'un `ssh` en rebond,
voir « Le repérage des mots de passe tapés » plus bas) est **retirée avant
l'écriture** : à sa place, le journal ne garde qu'un remplissage de la même
longueur (un `*` par octet) et un événement `secret` qui dit où elle était,
d'où venait le verdict, et qu'elle a été retirée (`removed`). Son texte n'est
dans aucun octet du fichier, même déchiffré ; sa longueur, elle, se lit, et
**le rythme de sa frappe** aussi : chaque frappe est notée à son heure, à la
milliseconde, avant que le verdict ne tombe, et ces heures ne sont pas
retouchées quand la saisie est retirée. Qui déchiffre le journal lit donc le
nombre d'octets d'un mot de passe tapé touche par touche et l'intervalle
entre ses touches, pas son texte.

Le verdict du repérage tombe après la frappe (à l'Entrée, à la frappe
suivante, ou quelques kilooctets de sortie plus loin), et un fichier chiffré
et chaîné ne se réécrit pas. Les frappes sont donc **retenues en mémoire**
jusqu'à leur verdict : le journal note d'abord qu'elles ont eu lieu, à leur
place (`in_held` : l'heure et la longueur), puis leur texte une fois jugé
(`in_text`), la saisie secrète déjà remplacée. La sortie n'est jamais
retenue. La relecture, les documents et l'export rassemblent les deux et
lisent des frappes ordinaires, à leur place.

**Ce que l'écran a montré se juge avant le retrait.** Les documents doivent
savoir si une saisie secrète a été affichée (une invite qui renvoie l'écho),
pour retirer la sortie ou la commande qui la montre ; une fois le texte
retiré, plus rien ne permet de le chercher. Juste avant de le retirer, Avash
compare donc le texte, encore en mémoire, à ce que l'écran affiche dans sa
**zone d'écho** (de la première frappe à la première ligne affichée après
l'Entrée, 4 Kio au plus), avec les règles des documents. Si aucune ligne ne
finit par lui ni ne le contient, le `secret` le dit (`not_shown`). Dans tous
les autres cas (saisie affichée, texte que les frappes ne disent pas, saisie
qui ne commence pas sa ligne, zone jamais close, session coupée avant), rien
n'est dit, et les documents tiennent la saisie pour un secret au texte
inconnu (voir « Ce qui ne sort jamais »). Pour ce jugement, le texte d'une
saisie retirée et la sortie reçue depuis sa première frappe restent en
mémoire jusqu'à la clôture de sa zone, effacés ensuite.

Ce que cela ne couvre pas :

- **le repérage est une heuristique.** Un secret qu'il ne reconnaît pas (ses
  faux négatifs, plus bas : un code tapé avec écho à une invite d'une langue
  inconnue, un jeton collé à une invite qui l'affiche) est écrit comme une
  frappe ordinaire. À l'inverse, ce qu'il marque à tort (ses faux positifs :
  une touche tapée dans vim ou `less`, une frappe en avance sur son écho, une
  édition au milieu de la ligne) est retiré comme un secret, et ces frappes
  ne se retrouvent plus, pas même dans l'audit ;
- **ce que l'écran affiche reste enregistré.** Un secret que le serveur
  renvoie en écho (une invite `PIN:` qui affiche la saisie), que l'interface
  relève alors comme une commande, ou qu'une commande affiche (`cat .env`,
  `history`), est dans la sortie (`out`) ou dans la commande (`cmd`). Un
  secret écrit dans une commande (`mysql -pSECRET`) est une frappe ordinaire,
  vue en écho : il est enregistré ;
- **un arrêt brutal d'Avash** perd les frappes qui attendaient encore leur
  verdict (la ligne en cours de frappe, la dernière ligne validée sans
  écho) : elles se relisent comme une saisie retirée, de leur longueur. Une
  ligne tapée reste en mémoire tant qu'elle n'est pas validée ; à la
  fermeture de la session, ce qui reste est jugé puis écrit. Pour la même
  raison, un export ou un document tiré d'une **session encore ouverte**
  montre comme une saisie retirée ce qui n'est pas encore jugé : la ligne en
  cours de frappe, et la dernière ligne validée dont l'écho n'avait pas été
  vu à l'Entrée, qui attend son verdict jusqu'à la frappe suivante (ou 4 Kio
  de sortie). Refait plus tard, le même document les montre telles qu'elles
  ont été jugées ;
- **la retenue est bornée** : 8 Mio de texte et 4 096 entrées en attente de
  verdict. Une ligne qui les dépasse (un collage de plusieurs mébioctets sans
  retour à la ligne, des milliers de touches tapées une à une sans Entrée)
  ne fait rien jeter : le verdict est forcé sur ce qui est retenu, comme à
  la fermeture de la session (sans écho vu, c'est un secret, retiré ; vu en
  écho, c'est du texte ordinaire, écrit), et la suite de la ligne est jugée
  comme une ligne nouvelle. Une très longue ligne peut donc être coupée en
  morceaux jugés chacun pour lui ;
- **les journaux écrits par une version antérieure** gardent le texte des
  mots de passe tapés, seulement marqué (`secret` sans `removed`). Ils ne
  sont pas réécrits : ils se relisent comme avant, jusqu'à leur purge. Les
  sessions aux frappes retenues portent la version 2 du format ; les index,
  qui n'ont pas changé, restent en version 1. Une version antérieure
  d'Avash ne relit pas une session en version 2 : elle refuse le fichier
  dès son en-tête (« version 2 du format de journal inconnue »), et la
  vérification d'intégrité, qui ne connaît que trois états, la range parmi
  les sessions altérées avec cette raison. Elle relit toujours ses index et
  ses propres sessions.

Le journal garde ce que l'écran a montré et ce qui a été tapé : c'est une
donnée plus sensible que le journal des commandes, et c'est pourquoi rien n'y
est jamais écrit en clair.

#### Où il vit

`<config>/avash/journal-sessions/` (`~/.config` sous Linux ;
`%LOCALAPPDATA%\avash\journal-sessions\` sous Windows, jamais sous
`AppData\Roaming`), un fichier par session, `AAAA/MM/AAAAMMJJ-HHMMSS-<id>.avj`, né en
0600 dans des répertoires 0700. Le nom ne dit que l'heure d'ouverture (UTC) et
un identifiant tiré au hasard : ni l'hôte ni l'utilisateur. À la racine :
l'index (`index.avj` et ses prédécesseurs `index-AAAAMMJJ.avj`), le verrou
d'instance (`journal.lock`), les réglages (`journal.yaml`) et, sans trousseau
seulement, `keys.avk`. La conservation est de **30 jours** par défaut, réglable
dans les Réglages jusqu'à 10 ans ; la purge passe peu après le lancement puis toutes les
24 heures, et ne retire que des sessions que l'index connaît, à l'âge qu'il a
noté à leur ouverture, jamais une session encore en cours d'écriture.

#### Le chiffrement

Chaque session a sa clé de fichier (256 bits tirés au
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

#### Les clés maîtresses

Elles naissent au premier lancement et vivent dans
le **trousseau du système** (compte `journal-keyring` du service `avash`),
qui garde le jeu de clés en JSON : le trousseau est le coffre, et sa
protection est celle de votre session ouverte. Au-delà d'une dizaine de clés,
le JSON est coupé en parties de 1 000 caractères au plus, chacune sous son
entrée (`journal-keyring.<génération>.<n>`), que l'entrée principale nomme :
le Gestionnaire d'identification de Windows refuse un secret de plus de
1 280 caractères. « Renouveler la clé » (après
une fuite) en crée une courante neuve et garde les anciennes pour relire.
« Exporter la clé » écrit le jeu chiffré par une phrase de passe d'au moins
12 caractères (format `AVK1` : Argon2id à 64 Mio, 3 passes, puis
AES-256-GCM ; à la lecture, des paramètres sous ce plancher ou au-delà d'un
plafond sont refusés avant toute dérivation) ; « Importer » **ajoute** les
clés d'un export, sans jamais en remplacer une ni changer la courante. Les
deux passent par les boîtes natives, jamais par un chemin venu de la page.
Sans la clé, l'historique est illisible : Avash le dit (« chiffrée par une
clé que cet ordinateur n'a pas ») au lieu d'échouer en silence.

**Sans trousseau** (Linux sans Secret Service, trousseau qui refuse) :
Avash propose une **phrase de passe du journal** (12 caractères au moins,
saisie deux fois) et range le jeu dans `keys.avk`, au même format, en 0600 ;
la phrase reste en mémoire le temps du lancement. Tant qu'aucune phrase
n'existe, rien n'est demandé au lancement : elle se définit dans
Réglages › Journal des sessions, et la première session enregistrée le
rappelle par un avis. Aux lancements suivants, Avash demande la phrase de
`keys.avk` à l'ouverture. Un jeu né sous phrase
pendant une panne du trousseau se fusionne au retour de celui-ci
(« Récupérer les sessions sous phrase de passe ») ; de même, la phrase
saisie pour ouvrir `keys.avk` quand le trousseau répond mais est vide fait
passer le jeu dans le trousseau. Dans les deux cas, `keys.avk` devient
`keys.avk.fusionne`, toujours chiffré par sa phrase, et n'est retiré qu'au
premier lancement où le trousseau a tenu le jeu trente jours : un trousseau
qui rend le jeu aussitôt mais l'oublie à la déconnexion (collection de
session) ne coûte pas les clés, la copie reprend son nom et le jeu se
rouvre par la phrase. Sans phrase, définie ou saisie, les sessions s'enregistrent sous une
**clé éphémère**, chiffrées, mais illisibles dès la fermeture d'Avash, dans
un répertoire à part (`<config>/avash/journal-ephemere/`), et l'onglet le
signale. **Le mode éphémère n'a ni index, ni intégrité au-delà de chaque
fichier, ni verrou d'instance** ; ses fichiers de plus de 24 heures sont
retirés au lancement.

#### Ce que l'intégrité garantit

« Vérifier l'intégrité » (Réglages ›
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
clôture et sa purge. Une session close n'est plus scellée : seule une session
qui a avancé depuis son dernier sceau en reçoit un neuf.

**Un index par lancement** : l'ancien n'est jamais rouvert (réécrire un lot
sous la même clé et le même nonce livrerait de quoi forger des lots), il est
renommé `index-AAAAMMJJ.avj` et le nouveau commence par `index_opened`, qui
cite son prédécesseur et son sceau final ; les index tournés forment une
chaîne. Avec le trousseau, la **tête** de cette chaîne (identifiant de l'index
courant et son sceau) y est rangée (compte `journal-index-head`) à chaque
clôture de session, à chaque rotation et à l'arrêt : un index supprimé ou
raccourci pendant qu'Avash était arrêté se voit, et l'ouverture suivante le
consigne (`head_mismatch`) avant de remplacer la tête.

#### L'élagage de la chaîne

Pour qu'elle ne grossisse pas sans fin, la purge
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
sceau, il n'est pas reconnu et se signale « hors de la chaîne ». **Tout
`head_mismatch`, comme toute autre alerte d'index, suspend l'élagage entier** :
rien n'est plus retiré, la chaîne regrossit d'un petit fichier par lancement,
jusqu'à la remise à zéro décrite plus bas. La vérification n'accepte une
chaîne qui s'arrête sur un index manquant que s'il est noté ainsi, à ce
sceau : la note est chiffrée et chaînée sous la clé, et qui ne la détient pas
ne peut pas en forger une pour couvrir une suppression.

**Ce qu'elle ne garantit pas** :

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

#### La tête après un effacement voulu

La tête de l'index reste dans le
trousseau quand on efface le dossier `journal-sessions/` : au lancement
suivant, l'index absent ne l'atteint plus, l'ouverture le consigne
(`head_mismatch`) et « Vérifier l'intégrité » le signale **pour toujours**
(un index qui porte cette alerte n'est jamais élagué, et sa présence suspend
tout élagage de la chaîne). C'est voulu : rien ne distingue cet effacement de
celui d'un attaquant. Pour repartir de zéro en connaissance de cause : quitter
Avash, supprimer `journal-sessions/` **et** l'entrée `journal-index-head` du
service `avash` dans le trousseau (Seahorse ou KWalletManager sous Linux,
Gestionnaire d'identification sous Windows, Trousseaux d'accès sous macOS),
puis relancer. Garder l'entrée `journal-keyring` permet de relire une
sauvegarde des anciennes sessions ; la supprimer aussi fait naître une clé
neuve.

#### Une seule instance enregistre

L'index tient un verrou exclusif sur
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
intelligence artificielle, qui préfère retirer trop que pas assez. Une
saisie validée par Entrée dont le texte ne revient pas en écho au bout de la
ligne affichée, ou tapée à une invite reconnue (`password`, `passphrase`,
`mot de passe`, `passwort`, `contraseña`, `PIN`, suivie de `:`), est un
`secret` : elle est retirée du journal avant l'écriture (voir « Ce qu'il
garde » plus haut) ; un mot de passe qu'Avash injecterait lui-même le serait
d'office (aucun chemin d'injection n'existe aujourd'hui).

- **Ce qui blanchit une ligne**, en plus de son écho en bout de ligne : son
  écho de part et d'autre d'un repli de ligne (readline et zsh replient une
  commande plus large que le terminal par une espace suivie d'un retour
  chariot), et, sous fish 4, la ligne de commande que le shell joint à son
  marqueur de lancement (`OSC 133 ; C ; cmdline_url=…`), si elle est
  exactement celle qui a été tapée. Les deux viennent du serveur, comme
  l'écho : ils ne blanchissent que ce qu'un serveur pourrait de toute façon
  faire passer pour un écho. Une invite du shell (OSC 133 `A`, `B`, `D`) clôt
  la ligne en cours comme une Entrée, verdict différé compris : elle ne
  blanchit rien.
- **Positionnement absolu.** Les serveurs SSH Windows (ConPTY) posent chaque
  invite par `CSI l;1 H` et PSReadLine repeint la ligne tapée par `CSI l;c H` ;
  tmux pose son invite par `CSI 1;1 H`. Le détecteur suit la rangée de la
  ligne affichée : un positionnement sur la même rangée (ou, rangée inconnue,
  à une colonne au-delà de la première et au plus juste après la ligne
  affichée) ramène la ligne à cette colonne ; sans frappe en cours, une
  colonne dite sur une autre rangée commence une nouvelle ligne (l'invite) ;
  sinon, pendant une saisie, le texte est dessiné ailleurs (barre d'état,
  message du noyau) et n'est jamais un écho. Ce qui manque à gauche d'une
  colonne est comblé par des NUL, qu'aucune frappe ne produit. Seul du texte
  dessiné par le serveur **depuis le début de la saisie** peut finir la ligne,
  en écho direct comme en écho tardif : une invite qui montre déjà le code
  attendu (« Code 4242 : ») ne blanchit pas un `4242` tapé sans écho. Un code
  tapé sans écho, ou en étoiles (`Read-Host -AsSecureString`), reste un
  secret, invite connue ou non (rejeux ConPTY du dépôt, PowerShell 5.1 et
  cmd.exe).
- **La ligne qu'un CR a quittée** ne revient (fish, `CR` puis `CSI n C`) que
  si l'avance suit le CR immédiatement, si rien ne l'a effacée entre les deux
  (`CSI K`, positionnement absolu), et si elle portait, à gauche du curseur,
  du texte dessiné depuis la dernière frappe : une invite qui montre déjà le
  code attendu, suivie de `CR CSI 12 C`, ne blanchit donc pas un code tapé
  sans écho.
- **Les réponses du terminal** (fish 4 l'interroge à chaque invite : couleur,
  position, attributs) ne comptent pas comme tapées. Elles ne sont avalées que
  sous leurs formes exactes, sans texte libre (chiffres, `;`, et chiffres
  hexadécimaux d'une couleur) : un code fait de chiffres tapé juste après
  Alt+[ ou Alt+] sous l'une de ces formes le serait aussi, comme une touche
  de fonction. L'en-tête de chaque document dit combien d'étapes il omet.
- **L'écran alterné reste jugé.** Ce qu'on tape pendant qu'une application
  plein écran tient l'écran alterné (vim, less, htop, et surtout tmux et
  screen, qui y font tourner le shell entier) est jugé comme ailleurs : un
  `read -s` ou un `sudo` dans tmux est retiré. Quand l'écran alterné est pris
  ou rendu, ce qui a été tapé et n'est pas encore jugé est tranché tout de
  suite (sans écho vu, c'est un secret), et la ligne repart de zéro ; le
  modèle des documents clôt la ligne au même endroit. Un secret tapé tout
  entier dans l'écran alterné garde les règles qui cherchent son texte (une
  commande qui finit par lui, une sortie qui le montre plus tard) quand le
  journal a ce texte, celui d'une version antérieure ; mais un
  texte inconnu (flèches de `less`, réponse du terminal à vim) ne retire pas
  la commande tapée ensuite au shell : ce que l'écran alterné montre n'entre
  dans aucun document (la commande est résumée, « Application plein écran »),
  sa ligne est close quand l'écran alterné est rendu, et aucune commande n'y
  est notée qui pourrait être la sienne. Le modèle suit l'écran alterné avec
  le même analyseur que le détecteur, d'une sortie à l'autre : une bascule
  coupée entre deux blocs (`ESC [ ? 10` puis `49 l`) ne les fait pas
  diverger. Un serveur peut annoncer l'écran alterné à tort, mais il reçoit
  déjà tout ce qui est tapé.

Limites connues :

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
- **faux positifs** (voulus ; leurs frappes sont retirées du journal comme
  celles d'un secret) : une frappe en avance sur son écho ou corrigée
  avant lui, une édition au milieu de la ligne, la barre d'état de tmux qui
  se redessine, une touche envoyée sans Entrée à un programme qui dessine
  sur l'écran normal (le `q` qui quitte `top`, tranché comme un secret d'un
  caractère à l'invite suivante) ou dans l'écran alterné (le `q` qui quitte
  `less`, tranché quand l'écran alterné est rendu), le `q` qui quitte `less`
  **dans tmux**, collé à la commande tapée ensuite (tmux redessine le volet
  sans rendre l'écran alterné ni annoncer d'invite), et un repeint par
  positionnement absolu que le détecteur ne sait pas rattacher à la ligne
  tapée ; sous fish, la commande qui suit un code tapé à une invite
  inconnue (`read -s -P 'Clé : '`) part du compte rendu : fish demande la
  position du curseur à cette invite, et la réponse du terminal (`CSI l;c
  R`) a les octets de Maj+F3, qui rendent le texte du code inconnu.

Le journal retire la saisie repérée et garde tout le reste, chiffré. Les
documents se servent des événements `secret`, et refont le repérage à la
génération (voir « Les documents tirés du journal ») : sur un journal dont la
saisie a été retirée, le rejeu passe sur le remplissage comme sur des
frappes et retrouve les mêmes lignes.

**L'export asciicast** (menu du terminal) relit le journal de l'onglet. Sans
les frappes, il écrit un `.cast` **en clair** : tout ce qui s'est affiché y
figure, y compris un secret affiché (`cat .env`, un mot de passe réaffiché
par un programme), et l'interface le dit avant d'écrire. Avec les frappes
(les saisies retirées du journal y sont des `*` ; celles d'un journal écrit
par une version antérieure y sont en clair), il ne sort que dans une
**archive zip chiffrée en AES-256** (WinZip AE-2), lisible par 7-Zip, PeaZip ou le gestionnaire
d'archives de GNOME, mais ni par l'Explorateur de Windows ni par l'Utilitaire
d'archive de macOS. Ce format, choisi pour s'ouvrir sans Avash,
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

### Les documents tirés du journal : procédure, compte rendu, audit

La fenêtre « Générer un document » (Réglages › Journal des sessions, ou la
palette) tire des sessions choisies sur une période trois documents en
Markdown, sans intelligence artificielle et sans rien envoyer hors de la
machine.
La procédure et le compte rendu sont des fichiers Markdown ; l'audit est
complet et ne sort que chiffré. Les bureaux RDP et VNC n'y entrent pas encore.

#### Ce que chaque document contient

- **Procédure** : une section par machine dans l'ordre de sa première
  activité, une étape par commande (sous le repère posé par `Ctrl+Maj+M`
  qui la précède), sa sortie entière (tronquée à 20 lignes si « Sorties
  complètes » est décochée), le répertoire annoncé par le serveur. Le
  nettoyage, coupé par défaut pour la procédure, retire les fautes de frappe
  suivies de leur correction réussie (une commande voisine où seuls des
  chiffres changent, `app1` puis `app2`, vise une autre cible : l'échec
  reste) et les doublons, et met dans « Problèmes
  rencontrés » une commande en échec sans reprise ; coupé, tout reste à sa
  place, dans l'ordre. En option, la **procédure réutilisable**
  remplace les hôtes, alias, adresses IP et utilisateurs par `<SERVER_1>`,
  `<IP_1>`, `<USER_1>`…, avec la table de correspondance en tête : cette
  table remet dans le document les noms qu'elle remplace.
- **Compte rendu** : le même nettoyage, sans les commandes de pure
  consultation (`ls`, `cd`, `cat` sans redirection…), sorties tronquées à
  5 lignes. Il ne s'écrit qu'après l'écran de relecture (plus bas), et
  n'accepte jamais les mots de passe en clair.
- **Audit** : tout ce que le journal garde, dans l'ordre, sans nettoyage,
  **secrets en clair** compris (jetons des commandes, secrets affichés), sous
  un avertissement en tête. Les saisies repérées sont listées à part : une
  saisie retirée du journal y est dite retirée, avec sa longueur ; celle d'un
  journal écrit par une version antérieure, qui en gardait le texte, y est en
  clair. Il ne sort que dans une archive chiffrée.

#### La procédure peut contenir les mots de passe en clair

La case « Inclure les mots de passe (en clair) » est décochée par défaut.
Cochée, la procédure garde alors les étapes qui
touchent un secret, ne masque pas les sorties et liste les saisies repérées,
comme l'audit (le texte de celles d'un journal antérieur, la seule mention du
retrait pour les autres), mais dans un fichier Markdown **en clair** sur le disque (0600
sous Unix, `create_new`, dans le dossier choisi par la boîte native), lisible
par quiconque y accède. **Ce qui passe en clair n'est pas que les mots de passe
tapés** (ceux qu'un journal antérieur gardait, et ceux que l'écran a
affichés) : les jetons et mots de passe écrits dans les commandes (le masquage des
commandes est coupé) et les secrets affichés dans les sorties y sont aussi ; la
case, la boîte et la documentation le disent. Une boîte **native** le rappelle
et le fait confirmer à chaque génération : un script de la page ne peut pas
l'accepter seul, ni relire une telle procédure (son aperçu passerait par la
page, qui ne voit jamais un secret en clair ; le natif refuse). Le natif
refuse aussi, **avant** toute boîte, une demande de mots de passe en clair pour
le compte rendu ou l'audit : une requête forgée ne fait pas paraître la
confirmation. « Réutilisable » et les mots de passe en clair restent
combinables ; cochés ensemble, la boîte ajoute que les hôtes, adresses et
utilisateurs sont remplacés par des marques, mais pas les secrets. La suite
bout en bout, qui ne pilote aucune boîte native, passe cette confirmation sous
`AVASH_E2E_DOSSIER_DOC` (voir plus bas). **Case décochée, le défaut**, tout ce qui suit (« Ce qui ne sort jamais »)
s'applique. Par défaut aussi, la procédure n'est pas nettoyée (case
« Nettoyer ») et ses sorties sont entières (case « Sorties complètes ») ; le
compte rendu est nettoyé et tronqué.

Une session tronquée ou altérée reste dans les documents, signalée en tête
de sa section : un document ne fait pas d'une session abîmée une session
intacte.

#### Les couleurs (case « Couleurs », cochée par défaut pour la procédure)

Une
sortie colorée sort en bloc HTML `<pre>` : seules la couleur du texte (SGR
30 à 37, 90 à 97, `38;5;n`, `38;2;r;g;b`) et le gras sont rendus, le reste
des séquences est retiré. Le masquage passe d'abord sur le **texte brut**, avec
les mêmes règles ; les couleurs sont ensuite reposées sur le texte masqué en ne
gardant que le début et la fin restés identiques : un masque `••••` ou une
marque `<SERVER_1>` n'a jamais de style et n'est jamais coupé par un
changement de couleur. Un style ne porte qu'une couleur calculée par Avash
(`#rrggbb`) et un gras, jamais du texte du serveur. Le texte est échappé (`&`,
`<`, `>`, `"`, `'`), ni un caractère de contrôle, ni un contrôle bidirectionnel
(U+202A à U+202E, U+2066 à U+2069…), ni un non-caractère n'y passent (cible
cargo-fuzz `journal_couleurs`), et un bloc `<pre>` ne se ferme qu'à une ligne `</pre>`,
qu'une sortie échappée ne peut pas écrire. GitHub retire les attributs
`style` : la sortie y reste lisible, sans couleurs. L'audit n'a pas de
couleurs.

**Ce qui ne sort jamais du compte rendu, ni de la procédure sans mots de
passe**, fermé par défaut (chaque étape retirée est comptée dans l'en-tête,
« Étapes omises ») :

- une commande dont la ligne touche un secret tapé. Les plages sont celles
  du journal **et** celles que la génération recalcule en rejouant le
  repérage sur les frappes et la sortie relues : un mot de passe tapé juste
  avant un plantage, dont le verdict n'a jamais été écrit, est retiré quand
  même. Un faux positif du repérage retire une commande légitime : c'est
  voulu. **Autour d'une saisie retirée du journal**, dont le texte n'est plus
  là pour être cherché, la génération s'en remet au jugement fait à
  l'écriture (`not_shown`, plus haut). Dite non montrée, la saisie ne retire
  que sa propre ligne ; par précaution, la commande notée juste après elle
  ne reste que si elle est exactement une ligne tapée, relue en clair (une
  commande rappelée de l'historique ou complétée par Tab juste après un mot
  de passe part donc). Sans ce jugement, la saisie est un secret au texte
  inconnu : la commande notée juste après elle part, et celle dont la sortie
  a pu porter son écho (la première ligne affichée après son Entrée) aussi.
  **Ce qui se perd avec le texte** : un secret réaffiché plus tard, hors de
  sa zone d'écho (`history`, la sortie d'une commande suivante), n'est plus
  reconnu comme celui qui a été tapé ; seul le masquage des sorties, plus
  bas, s'y applique. Sur un journal écrit par une version antérieure, qui
  garde le texte, la commande qui le montre part toujours, où qu'elle soit ;
- les secrets écrits dans une commande (règles du journal des commandes,
  plus haut) et ceux qu'une sortie affiche : `NOM=valeur` et `nom: valeur`
  quand le nom évoque un secret, étiquettes de plusieurs mots (`Unseal Key
  1: …`, `Password for ada: …`, `Clé de chiffrement : …`, et les mots
  courants d'autres langues), jetons au format connu (GitHub, GitLab,
  AWS, Slack, Stripe, Google, Vault, JWT…), blocs de clé privée PEM,
  OpenSSH et PuTTY, en-têtes `Authorization`, mot de passe d'une URL,
  `.netrc`, `.pgpass`, scalaires YAML d'un nom secret, y compris coupés par
  le retour à la ligne du terminal. Le titre d'un repère et le répertoire
  passent par les deux masques ; un repère dont le titre montre un secret
  garde sa place, titre remplacé par « titre masqué ».
- ce que montre une ligne tapée précédée d'une espace (son écho, sa sortie,
  jusqu'à la commande notée suivante) : elle n'est la sortie d'aucune
  étape, ni dans l'audit. Sans les marqueurs OSC 133, la sortie de l'étape
  d'avant s'arrête à la première frappe de cette ligne, même tapée
  en avance pendant que la commande tournait (la suite de cette sortie
  manque alors) ; avec eux, son lancement n'est donné à aucune commande,
  et son écho, écrit par le terminal distant au milieu d'une sortie, en est
  retiré quand il occupe sa propre ligne. Un texte collé dont une ligne
  commence par un blanc (contenu en retrait collé dans un here-doc) est
  traité de même. L'export asciicast d'une session, lui, rejoue l'écran
  tel qu'il a été : il la montre.

#### Le masquage est une heuristique, et il a des limites

Il reconnaît des
formes, pas une intention : un secret passé sans nom qui le désigne
(argument positionnel, `echo motdepasse | sudo -S …`), un mot de passe dans
un format maison ou dans une langue que les noms ne couvrent pas peut rester
en clair. Ce qu'il couvre en plus des formes simples :

- une commande passée à un programme qui l'exécute (`ssh hôte '…'`,
  `sh -c`, `bash -c`, `su -c`, `sudo sh -c`, `eval`) se masque comme une
  commande. Une chaîne simple (`'…'`, ou `"…"` sans échappement) se masque
  en place, jusqu'à quatre niveaux d'emboîtement (au-delà, elle part
  entière). Toute autre écriture (segments collés `'a'"b"c`, `'\''`,
  `$'…'`, guillemet ouvert en milieu de mot ou jamais fermé, texte collé
  après le guillemet fermant) est lue pour sa **valeur pour le shell** ; si
  cette valeur cache un secret, le mot entier part ; les mots d'une commande
  `ssh` recollés par le shell distant (`ssh h "my"'sql' -p…`) se relisent
  ensemble ;
- une chaîne laissée ouverte à la fin d'une ligne de sortie (historique ou
  `set -x` coupé par le terminal après un lanceur, valeur secrète entre
  guillemets coupée) est masquée sur les lignes suivantes jusqu'au guillemet
  qui la ferme (32 lignes au plus). Une chaîne n'est poursuivie sur la ligne
  suivante qu'après un lanceur, après la valeur secrète entre guillemets
  elle-même ou au bout d'une ligne pleine, jamais pour une apostrophe de
  prose ; une ligne qui commence par un guillemet orphelin (fin d'une chaîne
  sur plusieurs lignes, guillemet égaré) se lit aussi guillemets blanchis ;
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
JSON, `mysql -p'…'`) : aucune fuite sur 63 314 coupures. Un mot de passe à
espaces **sans** guillemets n'est pas couvert : pour le shell comme pour le
lecteur, ses mots suivants sont d'autres mots. Le coût assumé : après une
ligne pleine masquée, le premier mot de la ligne suivante part (un JSON
compact, toute la ligne), et une valeur secrète entre guillemets jamais fermée
emporte les lignes qui suivent jusqu'au guillemet.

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
guillemet) ; la poursuite d'une valeur secrète entre guillemets se décide par
la place du guillemet ouvert dans la ligne, et quand un autre secret masqué la
précède, elle a lieu par défaut. Le texte que le serveur affiche (sortie,
répertoire annoncé par OSC 7) n'est pas fiable : un serveur hostile peut
cacher ou déguiser ce qu'il veut, et le répertoire n'est jamais employé comme
chemin local, seulement affiché. Le masquage en fait trop plutôt que pas assez
(`•••• saved to disk`), mais rien ne garantit qu'il prend tout.

#### L'écran de relecture est le dernier filet

Avant le compte rendu, Avash
montre chaque élément qui va sortir, étape, repère, répertoire et problème,
**déjà masqué** : la page ne reçoit jamais rien d'autre. On en retire d'un
clic ce qui ne doit pas sortir. Le natif refuse un compte rendu sans
l'empreinte d'un aperçu qu'il a calculé : il ne sait pas si l'écran a été
lu, seulement que l'aperçu des mêmes sessions, avec les mêmes options, a été
calculé et rendu à la page ; il refuse aussi si les sessions ont changé
depuis (une session encore ouverte qui a écrit) : les éléments retirés
pourraient alors viser d'autres étapes. La procédure passe par le même écran
et la même empreinte quand la case « Relire la procédure » est cochée ;
sinon, relisez son `.md` avant de le diffuser : il est fait pour être lu et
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

#### L'audit ne sort que chiffré

Il est construit en mémoire et écrit dans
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

#### L'écriture

Les chemins viennent des boîtes natives, jamais de la page.
La procédure et le compte rendu prennent chacun un dossier neuf sous le
dossier choisi (`-2`, `-3`… si le nom est pris), leurs fichiers naissent par
`create_new` en 0600 dans des répertoires 0700 : rien n'est jamais écrasé.
Les noms sont assainis, et ceux des images ne peuvent sortir de `images/`.
Les sessions sous clé éphémère ne se documentent que pendant le lancement
qui les a écrites.

**Le bandeau du document** est un texte libre facultatif (« Brouillon »,
« Version 2 »…) de 60 caractères au plus, rendu en image SVG (texte échappé
pour le XML) en tête du document. Le natif borne ce
texte, le titre et l'auteur (60 et 200 caractères), refuse dans le texte du
bandeau les caractères de contrôle, les contrôles bidirectionnels (U+202A à
U+202E, U+2066 à U+2069, U+200E, U+200F, U+061C : ils retournent à
l'affichage le texte qui suit) et les non-caractères U+FFFE et U+FFFF, et les
neutralise partout ailleurs dans le document (texte, blocs de code, SVG).

## Interface, environnement et diagnostic

### Le terminal local : un shell du poste, choisi dans la liste du cœur

Le terminal local ouvre un shell de l'ordinateur dans un onglet. Ce shell
tourne avec les droits de l'utilisateur, comme dans un terminal du système :
Avash ne l'isole pas et ne lui donne aucun droit de plus.

- **Accord dans une boîte native.** Le premier terminal local d'un lancement
  d'Avash demande « Ouvrir un terminal sur cet ordinateur ? » dans une boîte
  native, refus par défaut, que la page ne peut ni ouvrir en silence ni
  remplir. L'accord vaut jusqu'à la fermeture d'Avash et n'est écrit nulle
  part ; sans lui, le cœur refuse toute ouverture, quel que soit l'appelant.
  Un script qui aurait pris la page ne peut donc pas, à lui seul, obtenir un
  shell du poste. **Risque résiduel** : une fois l'accord donné, et jusqu'à la
  fermeture d'Avash, ce même script pourrait ouvrir un shell et y écrire, avec
  les droits de l'utilisateur. Qui n'ouvre jamais de terminal local n'y est pas
  exposé ; fermer Avash retire l'accord.
- **L'interface ne désigne pas un programme.** Le cœur dresse la liste des
  shells : `$SHELL` et `/etc/shells` sous Linux et macOS ; sous Windows,
  PowerShell, l'invite de commandes, Git Bash et les distributions WSL, à
  partir du répertoire système que Windows donne et non d'une variable
  d'environnement. La page ne rend que l'identifiant d'un de ces shells, que le
  cœur recherche dans cette même liste : aucun chemin, aucun argument ne vient
  d'elle, et un identifiant hors liste est refusé.
- **Chemin absolu, sans recherche.** Le shell est lancé par son chemin absolu :
  rien ne le cherche dans `PATH`, dans le dossier courant ni, par son seul
  nom, dans le dossier de l'application. Sous
  Windows, la ligne de commande est composée argument par argument, selon les
  règles de lecture de Windows.
- **Environnement.** Le shell reçoit celui de l'utilisateur, sans les variables
  qu'Avash pose pour lui-même, sans aucune variable `AVASH_…` (réglages
  d'Avash et variables de test : un Avash lancé depuis ce shell n'en hérite
  pas) ni, depuis une AppImage, celles de son lanceur
  (bibliothèques et modules de l'image, `LD_PRELOAD`) ; les listes de dossiers
  (`PATH`, `LD_LIBRARY_PATH`, `XDG_DATA_DIRS` et leurs semblables) perdent les
  entrées qui pointent dans l'image : un programme du système lancé depuis ce
  shell ne charge pas les bibliothèques de l'image.
- **Aucun descripteur hérité.** Sous Linux et macOS, le shell ne reçoit que
  son terminal : les fichiers et les connexions ouverts par Avash (sessions,
  trousseau, journaux) sont fermés avant qu'il ne démarre. Le marquage
  parcourt les numéros de descripteurs jusqu'à la limite du processus, sans
  dépasser 65 536.
- **Fin.** Fermer l'onglet raccroche le shell et son groupe (`SIGHUP`), puis
  les arrête de force s'ils tournent encore deux secondes après ; sous
  Windows, la pseudo-console est fermée, ce qui arrête les programmes qui y
  sont attachés, et le shell est arrêté. Un collage en cours ou un programme
  qui ne lit plus n'empêche pas la fermeture. Le shell démarre avec le
  comportement par défaut de chaque signal, même si Avash a été lancé en
  ignorant le raccrochage (`nohup`). Comme dans tout terminal, un
  programme que l'on a détaché exprès (`nohup`, `setsid`, `disown` ; sous
  Windows, un programme à fenêtre ou lancé dans sa propre console) survit à
  l'onglet. De même une tâche de fond (`&`) d'un shell qui ne lui relaie pas
  le raccrochage : `dash`, `ash`, ou le shell d'une distribution WSL, dont
  Avash ne tient que le lanceur.
- **Shell livré avec Avash (Windows).** Les paquets Windows posent
  `avash-shell.exe` à côté de l'application : le shell `brush`, compatible
  bash, et les commandes d'uutils dans un seul binaire. Le cœur ne le propose
  que s'il est à cet endroit, par le chemin de l'application elle-même ; ni
  variable d'environnement ni dossier courant ne le désignent. Il tourne avec
  les droits de l'utilisateur, comme les autres shells, lance les programmes
  du poste et n'est pas isolé. Avash le lance sans fichier de démarrage
  (`--norc`, `--noprofile`, `--no-config` : ni `~/.bashrc`, qui est sous
  Windows celui de Git Bash, ni profil, ni configuration) et avec un
  `HISTFILE` vide : il ne lit aucun fichier de démarrage ni de configuration
  et n'écrit pas d'historique, qui reste en mémoire le temps de l'onglet. Le
  binaire se garde lui-même de trois écarts, quelle que soit la façon de le
  lancer. Ses commandes prennent leurs messages dans le binaire : celles
  d'uutils les chercheraient d'abord sur le disque, jusque dans un dossier
  voisin de celui de l'application (`..\share\locales`), sous leur nom ou
  sous celui de leurs messages d'erreur communs (`uucore`), et une commande
  qui en trouverait refuse de démarrer. Un plantage du shell s'affiche sans
  écrire de rapport dans le dossier temporaire. Les entrées vides ou
  relatives de `PATH`, qui désignent le dossier courant, sont retirées au
  démarrage : un programme posé dans un dossier que l'on visite ne passe pas
  pour une commande. `xargs`, `find -exec` et `env` lancent les commandes du
  binaire avant un programme du poste du même nom, comme le shell. Un
  programme lancé depuis ce shell hérite de son invite, du `HISTFILE` vide
  et de `RUST_BACKTRACE=0`. Ses
  dépendances ont leur propre verrou, à versions exactes, passé par
  `cargo audit` et `cargo deny` à chaque changement et avant chaque
  publication ; une commande dont une dépendance est signalée non sûre n'est
  pas livrée (`factor`). Tout y est en Rust, sauf le moteur
  d'expressions rationnelles Oniguruma (C), qu'emploient `grep` et `find`. Le
  binaire passe les mêmes contrôles de durcissement que les deux autres et
  figure dans les paquets attestés. **Risque résiduel** : qui peut écrire
  dans le dossier de l'application peut y remplacer ce shell, comme
  l'application elle-même. Le refus des messages posés sur le disque précède
  leur lecture : d'un instant pour ceux de la commande, lus à son démarrage,
  et du temps qu'elle tourne pour les messages d'erreur communs, lus à la
  première erreur. Un autre compte qui créerait le dossier voisin dans cet
  intervalle changerait ce qu'une commande affiche (messages, aide,
  questions), pas ce qu'elle exécute. Décompresser la version portable dans
  un dossier dont le parent n'est ouvert qu'à soi l'écarte ; une installation
  y est déjà.
- **Nombre borné.** Au plus 32 terminaux locaux ouverts à la fois : au-delà,
  le cœur refuse l'ouverture.
- **Liste des shells.** Elle se lit sans accord : elle ne dit que quels shells
  le poste propose. Sous Windows, la question posée à WSL n'est renouvelée
  qu'au bout de quelques secondes, une à la fois.
- **Aucun journal.** Un terminal local n'entre ni dans le journal des
  commandes ni dans le journal des sessions, qui notent ce que l'on fait sur un
  serveur ou un équipement. L'enregistrement d'un terminal, lancé à la demande
  depuis son menu, vaut aussi pour un terminal local : il écrit alors, dans le
  dossier des enregistrements, ce que le shell affiche.
- **Paquet Flatpak.** Isolé du système, il ne voit que les shells de son bac à
  sable, pas ceux de l'ordinateur : aucun n'est proposé.

### Les traductions échappent leurs valeurs pour le HTML

`t()` (`web/i18n.ts`) remplace les `{variables}` d'un texte traduit par des
valeurs **échappées** (`&`, `<`, `>`, `"`, `'`) : un nom de fichier, un alias ou
un message venu d'un serveur peut rejoindre un `innerHTML` par ce chemin sans
y devenir du balisage. Là où rien n'est interprété (`textContent`, boîtes
de dialogue, notifications, terminal), `tTexte()` rend les valeurs brutes,
pour qu'un « & » ne s'affiche pas « &amp; ». Les valeurs passent par une
fonction de remplacement : `$&`, `$'` ou `$$` dans une valeur restent du texte.
Une garde de `./check.sh` (`scripts/tests/i18n-html-echappe.test.mjs`) tient
une liste blanche : un `t()` à variables n'est permis que dans l'expression
même d'un puits HTML (`innerHTML`, `outerHTML`, `srcdoc`, `insertAdjacentHTML`,
`setHTMLUnsafe`, `parseFromString`, `document.write`, sous toutes leurs
formes d'écriture), et `tTexte()` n'y paraît jamais. Limite : un `tTexte()`
rangé d'abord dans une variable puis injecté échappe à la seconde règle.

Plus largement, `innerHTML`, `outerHTML`, `srcdoc` et `insertAdjacentHTML` ne
reçoivent que du HTML écrit dans le code : des gabarits fixes, des icônes
(`ic()`) et des textes traduits (`t()`). Un nom, un identifiant ou un nombre
reçu passe par `textContent` ou par des nœuds créés à la main, pour qu'un
oubli d'échappement ne puisse pas ouvrir d'injection ; les autres puits
(`setHTMLUnsafe`, `document.write`, `parseFromString`,
`createContextualFragment`) ne sont pas employés. Garde :
`scripts/tests/innerhtml-sans-valeur.sh`, qui prouve d'abord qu'elle refuse
ses échantillons fautifs.

### La politique de sécurité du contenu de la page

La page d'Avash s'exécute sous une politique de sécurité du contenu (CSP,
`crates/avash-ui/tauri.conf.json`) qui n'admet que ses propres fichiers :
aucun script en ligne ni évalué (`script-src 'self'`), aucun style en ligne
(`style-src 'self'`, auquel Tauri ajoute à l'exécution le nonce du seul
élément `<style>` de la page), aucun cadre, aucun objet, aucun formulaire
envoyé ailleurs, et pour seules connexions la page et le WebSocket local du
processus RDP (`ws://127.0.0.1`). La page ne porte aucun attribut `style` ;
les éléments `<style>` que xterm.js crée passent par des feuilles construites
(`web/styles-xterm.ts`), que la CSP ne régit pas, et seul le CSS qu'il génère
à partir des options d'Avash y entre. Gardes :
`scripts/tests/csp-directives-fermees.sh` (directives, aucun style en ligne,
avec ses contrôles négatifs) ; la suite bout en bout relève chaque violation
de la CSP et fait échouer le scénario qui l'a provoquée
(`e2e/csp-violations.mjs`). Seul refus admis : les `<style>` de xterm.js dans
son terminal, que la CSP bloque comme les autres et dont le texte passe par
les feuilles construites ; tout `<style>` inséré ailleurs fait échouer le
scénario.

### Variables d'environnement de test

Cinq variables changent le comportement d'Avash pour les suites de tests
(les autres variables lues par un binaire publié sont listées plus bas). Un
binaire publié les lit aussi, et ne doit jamais les voir posées. Qui peut poser
une variable d'environnement au lancement d'Avash contrôle déjà le compte
(précharger une bibliothèque, détourner le `PATH`) : elles sont écrites ici pour
qu'un réglage de test laissé dans un lanceur ou un service ne passe pas
inaperçu. Le diagnostic et le rapport de « Signaler un problème… » nomment
celles qui sont posées.

**`AVASH_HOME` : où Avash cherche votre configuration.** Par défaut, Avash lit
`~/.ssh` et sa propre configuration à l'emplacement que le système désigne
comme répertoire personnel. Posée, `AVASH_HOME` prend le pas : c'est ce qui
permet aux tests de s'isoler du profil de l'utilisateur, y compris sous Windows
où le remplacement de `HOME` n'a aucun effet.

**`AVASH_TROUSSEAU` : un trousseau de test.** Elle remplace le trousseau du
système, parce que sous Linux `keyring` interroge le Secret Service à chaque
accès et que l'isolation de `~/.ssh` ne suffit pas à tenir les tests à l'écart
du trousseau de la machine. Les utilitaires de test la posent en même temps
qu'`AVASH_HOME`. Ses valeurs :

- `memoire` : un trousseau tenu en mémoire, cloisonné par `AVASH_HOME`, vide à
  chaque lancement. Dans un binaire publié, les mots de passe enregistrés et le
  jeu de clés du journal mourraient avec le processus, alors que les onglets se
  disent « actifs » et que la clé semble venir du trousseau : **toutes les
  sessions écrites deviendraient illisibles à la fermeture**, sans alerte ;
- `panne` : chaque accès échoue, comme un Secret Service absent ; le journal
  demande alors la phrase de passe, ou passe en clé éphémère ;
- `oublieux` : chaque écriture est acceptée puis perdue ; le journal le voit
  en relisant le jeu qu'il vient de ranger, et se comporte comme en panne.

**`AVASH_E2E_DOSSIER_DOC` : le dossier des documents pour la suite bout en
bout.** « Générer un document » écrit la procédure et le compte rendu dans un
dossier choisi par une boîte native, et aucun pilote WebDriver ne sait conduire
cette boîte. Posée à un dossier absolu existant, et seulement sous le pilotage
de la suite (voir plus bas), la variable la remplace, ainsi que la
confirmation des mots de passe en clair : le document y prend son
dossier neuf, sans écrasement, comme sous la boîte, et le journal de
l'application note un avertissement à chaque usage. Elle n'existe que pour la
suite bout en bout (`e2e/wdio.conf.js` la pose sur le bac à sable). Ses bornes :

- elle ne vaut **jamais pour l'audit**, dont l'archive chiffrée passe
  toujours par sa boîte ;
- une valeur vide, relative ou qui ne désigne pas un dossier existant est
  refusée avec une erreur, plutôt que d'ouvrir la boîte en silence ;
- ce qu'elle permet à un script de la page, une fois posée, se borne à
  écrire une procédure ou un compte rendu dans ce dossier-là, sans geste de
  l'utilisateur.

**Les variables `AVASH_E2E_…` n'agissent que sous le pilotage de la suite.**
Sous Windows et macOS, la suite pilote un binaire construit avec la
fonctionnalité `webdriver`, jamais publiée : dans un binaire publié, ces
variables sont sans effet. Sous Linux, la suite joue le binaire publié tel
quel, par `WebKitWebDriver` : elles n'y agissent que si
`TAURI_WEBVIEW_AUTOMATION=true` est posée aussi, comme le fait le pilote. Hors
pilotage, la boîte native s'ouvre comme d'habitude et le journal de
l'application note que la variable a été ignorée : une variable de test restée
dans un lanceur ne remplace aucune boîte. Qui peut poser les deux variables
sous Linux peut déjà charger du code (`LD_PRELOAD`).

**`AVASH_E2E_TERMINAL_LOCAL` : l'accord au terminal local pour la suite bout
en bout.** Un terminal local ne s'ouvre qu'après un accord donné dans une boîte
native, qu'aucun pilote WebDriver ne conduit. Posée à `1`, et seulement sous
le pilotage de la suite, la variable tient lieu de cet accord, et le journal de l'application le note par un
avertissement, une fois par lancement ; toute autre valeur est refusée avec
une erreur, plutôt que d'ouvrir la boîte en silence. La suite ne la pose que
pour le fichier de scénarios qui ouvre un shell (`e2e/wdio.conf.js`) ; les
autres jouent l'application sans elle, et celui qui suit vérifie que la
variable n'y est plus et que le cœur refuse alors l'ouverture. Ce qu'elle
permet à un script de la page, une fois posée sous pilotage : ouvrir un shell
du poste sans geste de l'utilisateur. Le shell ne la reçoit pas, comme aucune
variable `AVASH_…`. Elle ne doit jamais se trouver dans un lanceur ou un
service.

**`TAURI_WEBVIEW_AUTOMATION` : le pilotage WebDriver.** Au lancement, Avash
retire de son environnement les variables qui ouvriraient un débogueur sur la
webview : `WEBKIT_INSPECTOR_SERVER` et `WEBKIT_INSPECTOR_HTTP_SERVER` sous
Linux, et sous Windows toute valeur héritée de
`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` (`--remote-debugging-port`, par
exemple), remplacée par la sienne en session distante. Sous Linux,
`TAURI_WEBVIEW_AUTOMATION=true`, que pose `tauri-driver`, garde
`WEBKIT_INSPECTOR_SERVER` : c'est le canal par lequel la suite bout en bout
pilote le binaire publié, et Tauri ouvre alors l'automatisation de la
webview. Sous Windows, seul un binaire construit avec la fonctionnalité
`webdriver` (jamais publiée) en tient compte : le binaire publié retire la
valeur héritée quoi que dise la variable.

**Les autres variables lues par un binaire publié.** `AVASH_LANGUE` (`fr` ou
`en`) fixe la langue de l'interface, `AVASH_SSH_DELAI` le délai de connexion
SSH en secondes (le double pour ouvrir un canal), `AVASH_JOURNAL` le niveau du journal de l'application,
`AVASH_RDP_BIN` (chemin absolu seulement) le processus de bureau distant,
`AVASH_RDP_LAYOUT` la disposition du clavier annoncée et `AVASH_EGFX` la
politique du canal graphique. Quatre servent au diagnostic :
`AVASH_RDP_TRACE` (voir plus bas), `AVASH_RDP_STANDARD_TRACE`,
`AVASH_EGFX_TRACE` et `AVASH_RDP_JOURNAL_EGFX`. `AVASH_RDP_ENREGISTRER`
désigne un fichier où le processus de bureau distant **écrit tout ce que le
serveur envoie** après l'activation : l'affichage, mais aussi le texte du
presse-papiers distant, le contenu des fichiers reçus et les PDU de
redirection avec leurs identifiants. Borné par `AVASH_RDP_ENREGISTRER_PLAFOND`,
il naît neuf et en 0600 (un fichier existant n'est pas repris, un lien n'est
pas suivi : le nom suivant libre, `<fichier>.1`, est pris). Comme les traces,
elle ne doit jamais rester posée dans un lanceur ou un service.

### Aucune télémétrie

Avash **ne collecte et n'envoie aucune donnée d'usage**. Les seules connexions
réseau sont celles que vous initiez (SSH, RDP, VNC, SFTP, tunnels) et la
vérification de mise à jour, qui lit le manifeste publié sur GitHub
(`latest.json` de la dernière release, dont les artefacts sont signés) : elle part quand vous cliquez sur la
pastille de version ou sur « Vérifier les mises à jour » des Réglages, et
à chaque lancement tant qu'une mise à jour reportée au prochain lancement
attend (Windows), pour l'installer. La sonde de santé des hôtes ouvre une
connexion TCP vers chaque hôte enregistré quand vous la demandez, et à chaque
lancement seulement si vous avez activé ce réglage, coupé par défaut ; un hôte
derrière un rebond (`ProxyJump`) ou un `ProxyCommand` n'est pas sondé, ce qui
ferait résoudre et joindre en direct une adresse qui ne l'est pas. Rien
d'autre ne part en arrière-plan.

### Les traces de diagnostic ne contiennent pas le mot de passe

Le processus RDP sait raconter la séquence de connexion, pour localiser une
connexion qui reste suspendue. Ces traces **ne contiennent pas le mot de
passe**, quel que soit le filtre demandé, `trace` compris. Trois barrières le
garantissent :

- la bibliothèque d'authentification (`sspi`), qui trace les identifiants
  encodés avant leur chiffrement (le mot de passe en UTF-16) et les tampons
  qu'elle scelle, est rendue muette : aucune directive du filtre ne rouvre
  ses traces ;
- d'une requête CredSSP, seule la forme est écrite (version, taille des
  champs) : ni l'échange NTLM ou Kerberos, qui permettrait d'éprouver hors
  ligne un mot de passe deviné, ni les identifiants délégués, même chiffrés.
  Les structures qui portent le mot de passe ne le décrivent pas ;
- en dernier filet, l'écriture du fichier retire toute ligne où le mot de
  passe saisi serait reconnu : tel quel, en UTF-16, en liste d'octets ou en
  hexadécimal. Une ligne retirée laisse une mention à sa place.

Un test lance le processus au filtre le plus bavard contre un serveur NLA,
vérifie que le serveur a bien reçu le mot de passe, et cherche celui-ci dans
le fichier sous chacune de ces formes.

Les secrets de l'échange de licence (secret prémaître, clés, licence) suivent
la même règle : les traces n'en gardent que la longueur. Le cookie de
reconnexion automatique n'y paraît pas du tout.

Ces traces ne sont pas anonymes pour autant. Elles **nomment** l'adresse du
serveur, le compte et le domaine, et décrivent la session : capacités,
canaux, disposition du clavier, géométrie de l'affichage. Le filet ne connaît
que le mot de passe saisi : celui qu'un serveur remet lors d'une redirection
est couvert par les deux premières barrières, pas par la troisième. Elles
sont écrites dans un fichier du répertoire temporaire
(`avash-rdp-trace-<pid>-<aléa>.log`, créé en 0600, jamais à travers un lien
symbolique), dont seul le chemin paraît sur la sortie d'erreur. D'où deux
règles, qui demeurent :

- elles ne s'activent **pas** sur `RUST_LOG`, que beaucoup exportent
  globalement, mais sur `AVASH_RDP_TRACE`, propre à Avash : ce qui sert à
  trouver un défaut ne doit pas s'allumer par accident ;
- leur activation affiche un avertissement sur la sortie d'erreur, pour que
  personne ne colle une trace dans un ticket sans l'avoir relue.

Le diagnostic exportable (« Exporter un diagnostic… » dans la palette) suit
la même ligne : il rapporte des versions, le système, la configuration en
nombre (jamais un alias ni une adresse de `~/.ssh/config`), l'état du
trousseau sondé sur une entrée inexistante, les variables d'environnement qui
changent son comportement (avec leur valeur : `AVASH_HOME`, `AVASH_LANGUE`,
`AVASH_TROUSSEAU`, `TAURI_WEBVIEW_AUTOMATION`, celles du bureau graphique… ;
par leur nom seul : toute autre `AVASH_*`, `LD_PRELOAD`, `SSLKEYLOGFILE`, les
variables d'inspection de la webview), le canal de mise à jour, les dernières
lignes du journal de l'application et celles du processus de bureau distant
de chaque session ouverte : ces lignes peuvent citer l'adresse d'un serveur,
ce que son en-tête dit. Il est écrit en 0600,
là où l'utilisateur l'a demandé, et nulle part ailleurs.

« Signaler un problème… » (Réglages, ou palette) prépare un rapport fait pour une
page publique. **Il n'y entre aucun texte libre** : ni message d'erreur, ni ligne de
journal, ni chemin, qui citent tôt ou tard un serveur, un compte ou un fichier.
Seulement des versions, des nombres, et des mots tirés de listes fermées : la
distribution et la valeur d'une variable suivie n'y paraissent que si elles y
figurent. Les derniers messages du journal n'y laissent que leur âge, leur niveau,
le module et la ligne du code qui les a écrits, relevés en mémoire et fixés à la
compilation : rien n'est relu du fichier, où un serveur pourrait placer un mot. Remplacer les noms connus dans un texte libre ne
suffirait pas : il en resterait toujours une forme imprévue. Ce que
l'utilisateur écrit lui-même part tel quel, ce que la fenêtre rappelle.

**Avash ne l'envoie pas** : il le copie dans le presse-papiers et ouvre, si on le
demande, la page des signalements, dont l'adresse est fixe et ne porte aucun mot
du rapport.

## Chaîne d'approvisionnement

`cargo audit` ne voit que ce qui est déclaré dans la base RustSec. Le projet
embarque du code tiers modifié (`rdp-sidecar/vendor`), et trois autres risques
sont couverts :

- **licences** : une dépendance transitive sous une licence incompatible ;
- **dépendances en joker** (`version = "*"`) : elles rendent la construction
  non reproductible, deux compilations du même commit pouvant embarquer des
  codes différents ;
- **sources** : une dépendance tirée d'ailleurs que le registre officiel doit
  être un choix explicite, jamais une surprise.

`cargo deny --locked check advisories licenses bans sources` couvre les trois,
avis de sécurité en plus, sur les **deux**
arbres de dépendances (espace de travail et processus RDP), dans `check.sh`
comme dans la chaîne d'intégration continue (GitHub Actions). La politique est dans
`deny.toml` et `rdp-sidecar/deny.toml`, et chaque exception y est justifiée
en clair.

**Nomenclature logicielle.** Chaque release joint un SBOM au format SPDX 2.3
(`avash-vX.Y.Z.spdx.json`), calculé par syft sur les fichiers de verrouillage
de ce qui est livré (`.syft.yaml` exclut les serveurs de test, le fuzzing et
la suite bout en bout) et attesté par Sigstore, lié aux binaires : on peut
vérifier que ce document décrit bien ces fichiers, puis le confronter à une
base de vulnérabilités (`grype sbom:avash-vX.Y.Z.spdx.json`) sans reconstruire
quoi que ce soit. Sa limite est celle de `Cargo.lock`, qui ne distingue pas les
dépendances de développement : elles y figurent.

**Rapport de vérification.** Chaque release joint un rapport
(`avash-vX.Y.Z-verification.md`, et le même en JSON) qui dit ce que la chaîne
de publication a contrôlé sur les fichiers de cette version :

- **les binaires de chaque paquet**, ouvert tel qu'il se télécharge : adresses
  aléatoires, pile non exécutable, RELRO complet et recherche de bibliothèques
  sûre sous Linux ; ASLR à haute entropie et DEP sous Windows ; glibc maximale
  exigée ; absence du serveur WebDriver. Une protection absente arrête la
  publication. Ce qui n'est pas exigé est relevé tel quel (canaris de pile,
  Control Flow Guard, runtime durci de macOS) ;
- **les avis de sécurité des dépendances**, rejoués à la date de la
  publication (`cargo audit`, `cargo deny`, `npm audit`) ;
- **l'analyse de code** : aucune alerte CodeQL ouverte, et le nombre de
  celles classées après examen (code de test, faux positifs, choix
  documentés ici) ;
- **les secrets et le fuzzing**, joués avant toute signature ;
- **une analyse antivirus** de chaque paquet par VirusTotal, donnée telle
  quelle, avec le lien pour la rouvrir. Elle informe et ne bloque pas : un
  binaire neuf sans signature d'éditeur attire des détections heuristiques.

Les avis acceptés (`scripts/avis-acceptes.json`, tenu égal aux listes des
outils par `scripts/tests/avis-acceptes-alignes.sh`) sont publiés au format
OpenVEX (`avash-vX.Y.Z.openvex.json`), chacun avec la raison pour laquelle il
n'atteint pas le code livré : un scanner qui lit le SBOM peut les écarter sans
nous croire sur parole. Le rapport et ce document figurent dans `SHA256SUMS`
et sont attestés par Sigstore comme les binaires.

Ce rapport prouve que ces contrôles automatiques ont tourné sur ces fichiers.
Ce n'est pas un audit indépendant, et il ne remplace pas la lecture du code.
Garde : `scripts/tests/release-rapport-verification.sh`.

**Fuzzing.** Ce que le cœur lit depuis un fichier écrit par quelqu'un d'autre
(`~/.ssh/config`, sessions PuTTY et MobaXterm, registre, enregistrements
asciicast) passe sous cargo-fuzz (génération guidée par la couverture, sur
nightly) dans `fuzz/`, à chaque poussée et chaque semaine. La règle est la
même que pour le processus RDP : aucune entrée ne doit faire paniquer, et ce
qui est accepté doit rester cohérent (alias non vide, port non nul, rebond
rogné). Voir `fuzz/README.md`.

**Ce que dit Scorecard.** L'OpenSSF Scorecard, joué chaque semaine, compte
comme vulnérabilités les avis RustSec *non maintenu* de la pile GTK 3 (`atk`,
`gdk-sys`, `gdkwayland-sys`… : RUSTSEC-2024-0411 à 0418) que Tauri embarque
sous Linux. Ce ne sont pas des failles, et le correctif viendra avec le passage
de Tauri à GTK 4. `cargo deny` les connaît (« unmaintained = workspace » ne
bloque que les dépendances directes) et l'alerte reste ouverte à dessein plutôt
que masquée. Les autres avis examinés et acceptés sont déclarés à Scorecard
par `osv-scanner.toml` et `rdp-sidecar/osv-scanner.toml`, chacun avec sa
raison. Ses autres contrôles relèvent des réglages du dépôt, pas du code.
La branche `main` est protégée : ni poussée forcée ni suppression, et elle
n'avance que sur un commit dont les contrôles requis de la chaîne ont réussi.

**Qui peut publier une mise à jour.** La clé privée qui signe les mises à jour
intégrées est la pièce la plus précieuse de la chaîne : toutes les
installations acceptent ce qu'elle signe, et aucune ne sait la révoquer. Elle
n'entre donc jamais dans l'environnement de `cargo tauri build`, qui exécute le
code de chaque dépendance du build (`beforeBuildCommand`, `build.rs`, macros
procédurales). Les bundles sont construits sans aucun secret, et un job
`signer`, qui ne compile ni n'installe rien et dont l'outil de signature est
construit à part, signe les artefacts. `signer` et `publier` tournent dans
l'environnement GitHub `release`, protégé par une approbation manuelle que
chacun des deux attend. La version sort en préversion ; la proposer à tous
(`promouvoir.yml`) attend une troisième approbation et revérifie tous ses
fichiers. Les versions publiées depuis le 25 décembre 2026 sont immuables chez
GitHub (« immutable releases ») : ni leurs fichiers ni leur étiquette ne se
remplacent. Limite : un jeton qui a le droit d'écrire dans le dépôt peut rendre
publique une préversion sans passer par ce workflow. Il ne peut ni en changer les
fichiers, ni signer une mise à jour, ni faire accepter à Avash un fichier que la
clé n'a pas signé. Toutes les commandes cargo des chaînes sont en
`--locked` (sauf `cargo fuzz`, qui n'a pas l'option : son verrou est contrôlé
avant la campagne) et les outils de la chaîne en version exacte : le graphe construit
est celui du `Cargo.lock` commité, que décrit le SBOM attesté.

**Une mise à jour ne fait pas revenir en arrière.** Le manifeste
`latest.json` n'est pas signé : seuls les artefacts le sont. Qui pourrait
réécrire les fichiers d'une release sans détenir la clé servirait sinon un
ancien artefact, authentiquement signé, sous un numéro de version plus haut.
Avash n'accepte donc une version annoncée que si elle est plus récente que
la sienne **et** que chaque signature du manifeste la porte : le commentaire
de confiance de minisign, couvert par la signature, nomme le fichier signé
(`Avash_0.21.3_amd64.AppImage`), et un numéro qui diffère de l'annonce fait
refuser la mise à jour (`mise_a_jour_acceptable`, comparateur du greffon).
L'archive macOS porte elle aussi sa version dans son nom
(`Avash_<version>_aarch64.app.tar.gz`).

**Ce que `signer` et `publier` acceptent.** Les artefacts d'une exécution
GitHub sont modifiables par tout job de cette exécution : une dépendance
compromise dans un job sans secret pourrait remplacer l'outil de signature
ou un paquet par un fichier du même nom. Chaque job qui produit un fichier
consommé plus loin en publie donc l'empreinte SHA-256 par une **sortie de
job**, que les autres jobs ne peuvent pas modifier ; `signer` compare l'outil
et les paquets reçus à ces empreintes avant d'exécuter quoi que ce soit, et
`publier` fait de même pour les paquets, les signatures, le rapport de
vérification, le verdict antivirus et le SBOM, avant toute autre étape. Un
fichier inconnu, substitué ou manquant arrête la publication. `publier`, qui
peut écrire la release et attester, n'exécute que des actions de GitHub
(`actions/*`), `gh` préinstallé et les scripts du dépôt : le SBOM est calculé
dans un job sans aucun droit d'écriture, car l'action qui le produit
télécharge son outil à l'exécution. La publication part d'un tag de version
finale (`vX.Y.Z`) posé sur un commit de `main`, dont les emplacements de
version disent tous ce numéro (`scripts/verifier-tag.sh`, joué avant toute
signature), et le manifeste de mise à jour n'annonce que des fichiers
réellement construits qui portent la version du tag. Seuls l'AppImage, le
setup NSIS et l'archive macOS sont signés pour la mise à jour intégrée : un
`.deb` ou un `.rpm`, qu'aucun dépôt ne sert, ne se met pas à jour seul ; Avash
y signale une nouvelle version et renvoie vers la page de la release. Les
compilateurs de la publication sont en version exacte (Rust stable donné, et
une nightly datée pour le fuzzing). Gardes :
`scripts/tests/release-empreintes-transmises.sh`,
`scripts/tests/workflows-moindre-privilege.sh`,
`scripts/tests/release-tag-accorde-aux-versions.sh`,
`scripts/tests/manifeste-maj.sh`.

**Les gardes de la chaîne tournent à distance.** Les gardes de
`scripts/tests/` sont rassemblées dans `scripts/gardes.sh`, joué par
`check.sh`, par le job `gardes` de la CI (en `--strict` : une garde qui ne
peut pas tourner est un échec) et, pour celles de la publication, par le job
`securite` de `release.yml` avant toute signature. Une modification d'un
workflow qui retire l'environnement protégé, ajoute un cache au build publié
ou relâche une permission rougit donc sur la PR, et à défaut à la
publication. `scripts/tests/mutations-chaine.sh` vérifie que chaque
neutralisation connue de la chaîne fait rougir sa garde.

**Pré-versions.** Plusieurs dépendances livrées sont des versions
candidates, toutes dans le processus RDP : picky, `rsa` et les courbes
elliptiques de RustCrypto. Une pré-version reçoit
rarement un avis RustSec : un défaut corrigé entre deux candidates n'est
signalé ni par `cargo audit` ni par `cargo deny`. La liste,
`scripts/pre-versions-acceptees.txt`, dit ce qui se suit à la main jusqu'à
la version stable ; une pré-version qui n'y figure pas fait rougir
`scripts/tests/pre-versions-listees.sh`.

**Ce que l'AppImage embarque.** L'AppImage contient WebKitGTK, GTK,
GStreamer et leurs dépendances, copiés de l'image Ubuntu 22.04 du jour de la
construction : ce moteur web ne reçoit plus de correctif de sécurité avant la
version suivante d'Avash, contrairement au `.deb` et au `.rpm`, qui
utilisent les bibliothèques du système et suivent ses mises à jour. Le SBOM,
calculé sur les fichiers de verrouillage, ne liste pas ces bibliothèques.
Les outils qui assemblent l'AppImage (linuxdeploy, ses greffons et le
lanceur `AppRun`) sont téléchargés par tauri-cli pendant la construction,
sans empreinte que ce dépôt contrôle ; la relecture des paquets ne porte que
sur les binaires d'Avash. Ces deux limites sont acceptées pour l'instant :
qui veut un moteur web tenu à jour par sa distribution prend le `.deb` ou le
`.rpm`.

**Les bundles publiés sont construits sans cache.** Le job qui construit les
binaires publiés (`build` de `release.yml`, et l'installeur d'essai
d'`essai-windows.yml`) ne restaure aucun cache d'Actions, ni Rust ni npm, et
installe tauri-cli dans un dossier à lui avant de l'appeler par ce chemin. Tout
code qui tourne dans un job de `main` peut écrire une entrée de cache sous
n'importe quelle clé : une dépendance de développement compromise n'importe où
dans la chaîne suffirait sinon à faire signer un binaire piégé, des
bibliothèques compilées ou un `cargo-tauri` déposés dans le cache étant repris
tels quels. La construction à froid coûte dix à vingt minutes par plateforme et
par publication, rien à l'exécution. Le job `securite` de la publication garde
son cache de fuzzing : il ne produit rien de livré. Garde :
`scripts/tests/release-construit-sans-cache.sh`, jouée par `./check.sh`, la CI
et la publication.

**Compilation répétable, niveau SLSA.** Sous Linux, deux compilations du même
commit au même emplacement donnent les mêmes binaires, octet pour octet : la
seule date inscrite vient de `SOURCE_DATE_EPOCH`, fixée à celle du commit
(RELEASE.md, « Compilation répétable »). L'attestation de provenance, produite
par le workflow de publication sur un exécuteur hébergé, correspond au niveau 2
de SLSA Build ; le niveau 3 demanderait d'isoler la construction dans un
workflow réutilisable.

**Le serveur WebDriver n'entre pas dans un binaire publié.** La suite bout en
bout pilote l'application, sous Windows et macOS, par un serveur WebDriver
qu'elle embarque (fonctionnalité cargo `webdriver`) ; il écoute sur la boucle
locale et donnerait à tout processus de la machine le pilotage complet d'Avash.
La publication ne pose jamais cette fonctionnalité (la garde ci-dessus refuse
toute option `--features` dans les jobs qui livrent), et elle cherche dans le
binaire assemblé deux littéraux propres au greffon
(`scripts/verifier-sans-webdriver.sh`) et échoue s'il en porte un, avant
d'envoyer quoi que ce soit à signer. Les jobs bout en bout qui construisent
avec `webdriver` jouent le contrôle inverse : leur binaire doit porter ces
littéraux, sans quoi une montée du greffon rendrait la garde muette.

**Vérifier la provenance d'un fichier.** Chaque release est attestée par
Sigstore depuis le job `publier`. La vérification doit imposer le workflow
signataire et le tag, pas seulement le dépôt :

```bash
gh attestation verify <fichier> --repo AdrienAvalon/avash \
  --signer-workflow AdrienAvalon/avash/.github/workflows/release.yml \
  --source-ref refs/tags/vX.Y.Z --deny-self-hosted-runners
```

Avec `--repo` seul, gh vérifie le dépôt inscrit dans le certificat, ni le
workflow qui a signé ni la référence. Or plusieurs jobs du dépôt peuvent obtenir
un jeton OIDC (Scorecard, la publication du site et `publier`) : le
chemin hors ligne (`--bundle`, lot `.intoto.jsonl` joint à la release)
accepterait alors un lot signé par n'importe lequel d'entre eux. Le chemin en
ligne est mieux tenu (seul `publier` a `attestations: write`), mais la commande
ci-dessus vaut pour les deux. La même règle s'applique à l'attestation du SBOM
(`--predicate-type https://spdx.dev/Document/v2.3`).
