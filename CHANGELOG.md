# Journal des modifications

Toutes les modifications notables d'Avash sont consignées dans ce fichier.

Le format s'inspire de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/),
et le projet suit le [versionnage sémantique](https://semver.org/lang/fr/).

## [Non publié]

### Modifié

- **Journal des sessions : plus de boîte de phrase de passe au premier
  lancement sans trousseau.** Quand le trousseau du système manque et
  qu'aucune phrase n'a encore été définie, l'accueil s'ouvre sans rien
  demander. La première session enregistrée signale par un avis qu'elle est
  sous clé éphémère, et la phrase se définit dans Paramètres › Journal des
  sessions. Une phrase déjà définie reste demandée au lancement.

### Sécurité

- **SFTP : « Aller ici dans le terminal » ne tape plus un nom de dossier
  piégé.** L'action tapait `cd` suivi du chemin dans le terminal. Un dossier
  dont le nom porte un caractère de contrôle (Ctrl+C, retour chariot), créé
  par un autre utilisateur du serveur, faisait exécuter la suite du nom comme
  une commande. Un tel chemin n'est plus tapé, et le panneau le signale ;
  vers un hôte Windows, un chemin à métacaractère du shell est refusé de
  même.
- **RDP : la poignée de main TLS prouve désormais que le serveur possède la
  clé de son certificat.** Sur le chemin TLS par défaut, la signature de la
  poignée de main n'était pas vérifiée. Quelqu'un placé sur le réseau pouvait
  présenter le certificat d'un serveur déjà connu sans en avoir la clé :
  l'épinglage le reconnaissait, et la session passait par lui (écran,
  frappes, presse-papiers, lecteur partagé ; mot de passe compris sur un
  bureau sans NLA). La signature est maintenant vérifiée avant l'épinglage,
  comme elle l'était déjà en VNC sous TLS ; une signature fausse refuse la
  connexion. Le chemin TLS hérité n'était pas concerné. Mise à jour
  recommandée à tous ceux qui ouvrent des bureaux RDP.
- **RDP : la variable `SSLKEYLOGFILE` n'est plus honorée par les binaires
  publiés.** Posée dans l'environnement, elle faisait écrire les secrets des
  sessions TLS dans un fichier. Seul un binaire de développement l'honore
  encore, pour le diagnostic.

## [0.21.3] - 2026-12-11

### Corrigé

- **Bureau en sécurité RDP standard : l'avis ne s'intitule plus « Échec ».**
  La session ouverte sous accord a réussi ; l'avis qui rappelle son
  chiffrement faible s'intitule « Attention », comme celui d'une session VNC
  non chiffrée.
- **SSH : les serveurs qui n'offrent que l'échange de clés ECDH sur courbes
  NIST sont joignables** (`ecdh-sha2-nistp256`, `nistp384`, `nistp521`).
  Avash ne proposait pas ces échanges ; il les range désormais après
  Curve25519 et avant Diffie-Hellman, comme OpenSSH.
- **VNC : la fermeture de session par le serveur ne s'affiche plus en
  erreur.** Une frappe ou un mouvement de souris au moment où le serveur
  fermait pouvait faire apparaître « Connexion VNC fermée » avec un détail
  technique, au lieu de la fin de session ordinaire.
- **VNC : un serveur TigerVNC en réglage par défaut est joignable.**
  Il annonce l'authentification VNC classique et VeNCrypt en TLS anonyme ;
  Avash choisissait VeNCrypt puis refusait la connexion, faute de certificat.
  Il se replie désormais sur l'authentification classique, en clair, aux
  mêmes conditions qu'un serveur sans VeNCrypt (voir « Sécurité »). Un
  serveur déjà connu sous TLS avec certificat n'est jamais rétrogradé.

### Sécurité

- **VNC : une session sans chiffrement demande un accord explicite.** Un
  serveur VNC sans VeNCrypt avec certificat était joint en clair sans
  question. Avash refuse désormais avant d'envoyer quoi que ce soit qui
  dépende du mot de passe, puis demande, dans une boîte du système, en
  disant que ni l'image, ni les frappes, ni le presse-papiers ne seront
  chiffrés et que le mot de passe n'est protégé que par un DES faible.
  L'accord vaut pour la connexion, ou se retient pour un bureau enregistré
  et se retire dans sa fiche. Tant que la session dure, l'onglet porte la
  marque « CLAIR » et la barre de sécurité le rappelle. Une connexion à
  `127.0.0.1` ou `::1` (tunnel SSH, la voie recommandée) n'est pas
  concernée. Les serveurs sous VeNCrypt avec certificat ne changent pas.

## [0.21.2] - 2026-12-10

### Ajouté

- **Rapport de vérification joint à chaque version**
  (`avash-vX.Y.Z-verification.md`, et le même en JSON) : ce que la chaîne de
  publication a contrôlé sur les fichiers publiés. Durcissement des binaires
  de chaque paquet, glibc exigée, avis de sécurité des dépendances, analyse
  de code, analyse antivirus par VirusTotal. Les avis acceptés sont publiés
  au format OpenVEX. Le rapport figure dans `SHA256SUMS` et il est attesté
  comme les binaires.
- **Durcissement des binaires exigé à la publication** : adresses aléatoires,
  pile non exécutable et RELRO complet sous Linux, ASLR à haute entropie et
  DEP sous Windows. Une protection absente arrête la publication.

### Modifié

- **Barre d'état SSH : le chiffrement est relevé pour chaque sens.** Quand un
  serveur négocie deux chiffrements différents, la barre montre les deux avec
  leur sens (`C→S`, `S→C`). Dans le cas ordinaire, rien ne change.

### Corrigé

- **Journal : une commande tapée sous fish pouvait manquer au compte
  rendu.** Quand la suggestion grisée de fish arrivait après la frappe
  suivante, la commande passait pour une saisie sans écho : elle était
  comptée comme touchant un secret et retirée du compte rendu. Rien n'était
  divulgué ; une étape légitime manquait.
- **Journal : le code de retour d'une commande qui échoue aussitôt pouvait
  manquer.** La commande et son code partaient au cœur par deux envois
  séparés ; pour une commande finie dans l'instant (`ls` sur un chemin
  absent), le code pouvait arriver le premier et n'être rattaché à rien.
  Les annotations d'un onglet partent désormais l'une après l'autre.

### Sécurité

- **Signature ECDSA P-521 : bibliothèques corrigées** (`ecdsa` 0.17.1,
  `p521` 0.14.1, avis RUSTSEC-2026-0662). Le défaut touche la signature
  d'un condensé de 66 octets ou plus. Une session SSH signe un condensé
  SHA-512 de 64 octets : les clés P-521 utilisées avec Avash n'ont pas à
  être remplacées.
- **russh 0.66.1.** La version corrige deux défauts qu'Avash ne déclenche
  pas : il refuse les serveurs qui présentent un certificat, et il n'embarque
  pas le serveur d'agent de russh. Les algorithmes proposés ne changent pas :
  leur liste est désormais explicite et gardée par un test.

## [0.21.1] - 2026-12-09

### Corrigé

- **Linux, Debian 12 et Ubuntu 22.04** : le processus RDP et VNC démarre de
  nouveau. Il exigeait une glibc 2.38 : la fenêtre s'ouvrait, mais aucune
  connexion RDP ni VNC n'aboutissait. Les paquets Linux sont construits sur
  la base la plus ancienne annoncée et vérifiés avant publication.
- **GNOME Remote Desktop en ouverture de session à distance** : après la
  redirection vers la session d'accueil, la connexion reprend avec le canal
  graphique au lieu de s'arrêter sur « Le serveur a fermé la connexion ».
- **RDP vers xrdp 0.10** : une session neuve redimensionnée à l'ouverture
  s'affiche de nouveau, au lieu de rester figée sur l'ancienne taille avec des
  bandes vertes et un fond noir.

## [0.21.0] - 2026-12-09

### Modifié

- **Fin de session imposée par le serveur** (administrateur, inactivité, durée
  limite, autre connexion du même compte, fermeture sans raison) : la cause
  s'affiche en clair dans le bandeau au lieu du message brut du serveur. Une
  empreinte changée et une liaison perdue en cours de session y sont dites
  en premier.
- **Bureau distant fermé** : un bandeau en bas du bureau remplace la boîte qui
  le masquait. Son titre nomme le protocole (« Connexion VNC fermée »), la
  cause vient en clair, le détail technique reste replié dessous ; boutons
  dans l'ordre commun, « Reconnecter » en dernier. L'échec n'est plus notifié
  en double.
- **Fin de session voulue** (fermeture de session ou déconnexion Windows, fin
  de flux propre en VNC) : aucune erreur affichée ; l'onglet passe « terminé »
  avec une ligne qui rappelle « Entrée : se reconnecter · Ctrl+W : fermer
  l'onglet », et Entrée reconnecte depuis le bureau. Le processus RDP l'annonce
  par un message dédié.
- **Terminal** : une fin normale (`exit`) s'écrit atténuée, plus en rouge ;
  plus d'emoji ni de filets autour des messages de fin.

### Corrigé

- **xrdp et serveurs sans NLA** : le mot de passe saisi ouvre la session
  directement, au lieu de l'écran de connexion du serveur.
- **SSH, mot de passe refusé** : l'onglet ou le tunnel redemande la saisie
  (« Mot de passe refusé »), trois essais au plus, au lieu de se fermer. Un
  mot de passe mémorisé refusé laisse place à la saisie, qui le remplace au
  trousseau si « mémoriser » reste coché.
- Encre lisible sur les fonds rouges pleins (bouton destructif, entrée de menu
  destructive, croix d'onglet et de fenêtre au survol) : 6,6:1 en sombre au
  lieu de 2,99:1.
- Menus contextuels : plus de séparateur en tête, en fin ni en double quand
  un groupe est masqué (menu SFTP).
- Code dans les boîtes détaché du fond en thème clair ; guillemets insécables
  dans la question de fermeture d'onglet.
- États vides des Enregistrements et du Journal stylés comme les autres.
- Bouton indisponible : curseur « interdit », l'attente restant aux actions
  en cours.
- VNC : une connexion réinitialisée n'est plus confondue avec une fermeture
  propre du serveur.

## [0.20.0] - 2026-12-08

Avash 0.20.0, gestionnaire de connexions au cœur
en Rust et à l'interface légère (Tauri 2, front TypeScript) pour Linux, Windows
et macOS.

- **SSH** : terminal xterm.js en onglets, `~/.ssh/config` lu et écrit tel quel,
  `ProxyJump` en chaîne, agent, génération et déploiement de clés, barre d'état
  qui affiche la clé d'hôte et les algorithmes réellement négociés.
- **RDP** (IronRDP) : bureaux Windows, xrdp et GNOME Remote Desktop,
  redimensionnement natif, presse-papiers et fichiers dans les deux sens,
  dossier local servi comme lecteur, son du distant ; serveurs sans NLA, aux
  suites TLS anciennes ou en sécurité RDP standard joignables sur accord exprès.
- **VNC** : ZRLE, clavier en keysyms, presse-papiers, VeNCrypt quand le serveur
  l'offre, certificat épinglé au premier contact.
- **SFTP**, **console série** et **tunnels** `-L`, `-R`, `-D` avec leur état.
- **Organisation** : dossiers, étiquettes, recherche, palette de commandes,
  snippets, santé des hôtes, enregistrement asciicast, journal des commandes,
  journal des sessions chiffré et documents générés (procédure, compte rendu,
  audit).
- **Import** des sessions PuTTY et MobaXterm, bureaux RDP compris.
- **Sécurité** : secrets dans le trousseau du système, clés d'hôte vérifiées en
  SSH, RDP et VNC avant tout identifiant, aucune télémétrie, binaires signés
  pour la mise à jour intégrée, attestation de provenance et SBOM.
- **Traçabilité**, deux choix à connaître : le journal des sessions est
  toujours actif et garde les frappes, mots de passe tapés compris (chiffré au
  repos) ; la procédure générée inclut par défaut les mots de passe en clair,
  pour se rejouer telle quelle (case décochable, confirmée à chaque
  génération).

[Non publié]: https://github.com/AdrienAvalon/avash/compare/v0.21.3...HEAD
[0.21.3]: https://github.com/AdrienAvalon/avash/releases/tag/v0.21.3
[0.21.2]: https://github.com/AdrienAvalon/avash/releases/tag/v0.21.2
[0.21.1]: https://github.com/AdrienAvalon/avash/releases/tag/v0.21.1
[0.21.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.21.0
[0.20.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.20.0
