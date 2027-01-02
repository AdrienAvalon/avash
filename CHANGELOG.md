# Journal des modifications

Toutes les modifications notables d'Avash sont consignées dans ce fichier.

Le format s'inspire de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/),
et le projet suit le [versionnage sémantique](https://semver.org/lang/fr/).

## [Non publié]

### Sécurité

- `zbus` passe en 5.19.3 (RUSTSEC-2026-0752). L'avis vise les services
  D-Bus ; Avash n'en publie aucun et n'y était pas exposé.

## [0.27.2] - 2026-12-30

### Sécurité

- `zbus` passe en 5.19.2 et `zvariant` en 5.15.2 (RUSTSEC-2026-0724,
  RUSTSEC-2026-0740, RUSTSEC-2026-0741) : sous Linux, un message D-Bus ne peut
  plus couper Avash du trousseau du système ni lui faire occuper des
  gigaoctets de mémoire.

### Corrigé

- Dans une fenêtre étroite, un avis ne couvre plus le bas de la colonne de
  gauche (boutons Réglages et Thème).

## [0.27.1] - 2026-12-29

Version étiquetée sans être diffusée : ses changements sortent en 0.27.2.

## [0.27.0] - 2026-12-26

### Ajouté

- Terminal local : un shell de votre ordinateur dans un onglet, depuis
  « + nouvelle » (mode Local) ou la palette. Sous Linux et macOS, les shells du
  système ; sous Windows, PowerShell, l'invite de commandes, Git Bash et chaque
  distribution WSL installée (Windows 10 1809 ou Windows Server 2019 au
  moins). Avash demande votre accord une fois par lancement, dans une boîte du
  système. Il n'entre dans aucun journal.
- Shell Avash, sous Windows : un shell Unix livré avec l'application, proposé
  dans la liste du terminal local. Compatible bash, avec les commandes
  courantes (`ls`, `cat`, `grep`, `sed`, `find`, `sort` et les autres), sans
  rien installer. Ce n'est pas un Linux : il lance les programmes de Windows
  et lit ses chemins (`C:/Users/…`) ; `find` affiche les siens avec `/`, pour
  que `find … | xargs …` fonctionne. Il ne lit aucun fichier de démarrage,
  ne garde pas d'historique sur le disque et ne prend pas pour une commande
  un programme du dossier courant.

### Sécurité

- Les variables de test `AVASH_E2E_…` sont sans effet hors de la suite bout en
  bout : laissée dans un lanceur, aucune ne remplace plus une boîte du système.

## [0.26.0] - 2026-12-25

### Ajouté

- « Signaler un problème… », dans les Réglages : un rapport de versions et de
  nombres, sans nom de serveur ni de compte, que vous complétez et collez
  vous-même. Avash n'envoie rien.

### Corrigé

- Un message en bas à droite ne recouvre plus les boutons d'une fenêtre ouverte :
  la fenêtre se décale au-dessus de lui, et garde une hauteur utile quand on
  réduit l'application. Un message caché faute de place attend d'être visible
  avant de disparaître.
- Document tiré d'une session : avec un bash ancien (celui de macOS), une
  commande tapée pendant que la précédente tournait perdait sa sortie, et son code
  de retour allait à une autre.
- Un clic dans une fenêtre qui défile ne se perd plus : elle bougeait sous le
  pointeur au moment de l'appui, dans « Déplacer » par exemple.

### Modifié

- Terminal : un gros volume de texte s'affiche environ trois fois plus vite, et
  Ctrl+C l'interrompt plus tôt.
- Bureau RDP plus fluide quand tout l'écran change : une image n'attend plus que
  la précédente soit peinte pour partir, et son décodage prend moitié moins de
  temps processeur (12 à 19 images par seconde sur une machine sans carte
  graphique).
- Chaque version sort d'abord en préversion, à l'essai pendant au moins cinq
  jours, avant que la mise à jour intégrée ne la propose.
- La question de mise à jour donne l'adresse des nouveautés de la version, au
  lieu d'une phrase restée en français dans l'interface anglaise.

## [0.25.3] - 2026-12-24

### Sécurité

- La clé convertie d'un import PuTTY ne s'écrit plus à travers un lien
  symbolique sans cible posé sous son nom dans `~/.ssh`.
- Un `UserKnownHostsFile` qui remplace `~/.ssh/known_hosts` l'emporte sur lui,
  comme avec `ssh` : une clé que seul `known_hosts` connaît se refuse si une autre
  est épinglée, ou sous `StrictHostKeyChecking yes`.
- La mise à jour intégrée ne prend plus une préversion signée pour la version
  finale du même numéro.
- **La copie directe entre deux hôtes n'écrit que sur la machine de l'onglet
  choisi.** L'hôte source pouvait joindre une autre machine à la même adresse.
  Avash lui donne maintenant la clé d'hôte vérifiée, et il n'en accepte pas
  d'autre ; il lui faut OpenSSH 8.5 ou suivant. Sinon, ou vers une adresse locale,
  elle se refuse et propose la copie par le poste.
- **Accepter la nouvelle clé d'un serveur n'accepte que celle dont vous avez vu
  l'empreinte.** Après l'oubli de l'ancienne, n'importe quelle clé était apprise.
  Sous `StrictHostKeyChecking yes`, elle se remplace à la main.
- L'accord de prêt de l'agent SSH vaut pour une machine, rebonds et `HostKeyAlias`
  compris : deux serveurs de même adresse privée se demandent chacun le leur.
- Un téléchargement en cours ou interrompu n'est lisible que de votre compte, comme
  le fichier fini quand l'original est privé.
- Un envoi ne crée plus la cible d'un lien symbolique posé sous le nom du fichier :
  il se refuse.
- « Aller ici dans le terminal » cite les noms à apostrophe d'une façon que
  PowerShell et Nushell sous Linux lisent aussi, et refuse les autres.
- Journal des commandes : les mots de passe de `wmic`, `cmdkey`, `mongo`, `zip`,
  `7z`, `ssh-keygen -N`, `az login`, `twine`, `psexec`, `ipmitool`, `mysqladmin`,
  `enable secret`, `curl -b` et `--authkey` se masquent.
- **Un hôte sous `ProxyCommand` n'est plus joint en direct** quand la commande suit
  un `ProxyJump none`, se trouve sous un `Host` entre guillemets, ou vient d'un
  `Include` à crochets (`[0-9]*.conf`) ou d'un fichier en Latin-1.
- **Un `Include` qui lit plusieurs fichiers applique chacun à l'hôte qu'il faut** : un
  `ProxyCommand`, un compte ou un port écrit en tête du deuxième n'allait qu'au
  dernier hôte du premier, et les autres se joignaient en direct.
- Un fichier inclus par `~/.ssh/config` qu'Avash ne peut pas lire est nommé sous la
  liste, et les hôtes qu'il peut concerner sont refusés : leur route s'y trouve
  peut-être.
- Une copie cachée (`.web.conf.sauve`) n'est plus lue par un `Include` à joker : elle
  l'emportait sur le vrai fichier.
- Connexion directe : l'onglet ne prend plus le nom, le dossier et la protection
  d'une première adresse tapée puis corrigée.
- Un dossier protégé qui garde un hôte d'un bloc à plusieurs noms reste protégé
  après avoir été renommé ou supprimé, et Avash nomme ces hôtes.

### Ajouté

- **Un hôte renommé emmène ce qui le cite** : rebonds des autres hôtes et des
  dossiers, `Host * !nom`, tunnels, onglets ouverts. « Annuler » remet tout. Les lignes
  d'un fichier inclus, qu'Avash ne réécrit pas, sont données.
- Supprimer un hôte dit d'abord quels hôtes, dossiers et tunnels passent par lui.
- Une valeur saisie qu'un réglage lu plus haut remplace est signalée, avec celle qui
  vaut. Un hôte ajouté se place devant un `Host *` de tête, qui l'emportait sur lui.

### Corrigé

- **Fermer un onglet pendant que le trousseau demande son mot de passe annule la
  connexion**, au lieu de la laisser ouverte sans onglet. De même pour un tunnel
  arrêté ou supprimé à ce moment, ou relancé pendant qu'il tourne.
- **Un serveur qui n'ouvre pas le terminal, le panneau des fichiers ou un tunnel
  distant ne fait plus attendre sans fin** : l'échec se dit au bout d'une minute, et
  fermer l'onglet déconnecte tout de suite.
- Un serveur sans SFTP se dit aussitôt, et non au bout de 30 s comme une session
  tombée.
- **Un dossier de petits fichiers dont le téléchargement a été coupé net se
  reprend**, au lieu d'échouer à chaque relance.
- Télécharger le même dossier de deux serveurs de même adresse, derrière deux
  bastions, ne mêle plus leurs fichiers. Un transfert coupé en 0.25.2 peut repartir
  de zéro (serveur déclaré deux fois, connexion directe, envoi depuis macOS).
- Une seconde copie directe dans le même onglet n'est plus refusée au motif que le
  serveur n'accepterait pas l'agent.
- Copier un dossier d'un hôte à l'autre continue quand la cible refuse un
  sous-dossier, et le dit.
- Tunnel distant : une destination qui ne répond pas ne fige plus les autres
  connexions du tunnel.
- Une clé d'hôte épinglée par le fichier commun du poste ne propose plus un
  remplacement sans effet : le message nomme ce fichier.
- Un commentaire en Latin-1 dans `~/.ssh/known_hosts` n'empêche plus toutes les
  connexions, et ne fait plus ignorer le fichier commun du poste. Une clé que
  PowerShell y a ajoutée en UTF-16 compte.
- Un nom de fichier distant ne change plus l'état affiché de son transfert, et le
  bilan d'un transfert se lit entièrement en anglais dans l'interface anglaise.
- Envoyer un dossier là où Avash ne peut pas lire ce qui existe déjà demande avant
  de fusionner.
- Installer une clé avec un mauvais mot de passe le dit clairement.
- Windows : un réglage s'enregistre même si l'antivirus ou une synchronisation tient
  le fichier un instant.
- macOS : deux Mac du même compte ne partagent plus le fichier provisoire d'un
  même envoi.
- **Enregistrer une fiche ne réécrit plus les lignes qu'on n'a pas changées** : clé
  écrite `~/ma\ cle`, chemin réseau, guillemets, valeur répétée.
- `Host "web"` et `Host web` sont le même hôte, partout.
- Sans trousseau, ou avec un `folders.yaml` illisible, un hôte écrit n'est plus
  annoncé comme un échec : la fiche se ferme et un avis dit ce qui n'a pas suivi.
- « Supprimer le dossier et ses hôtes » n'oublie plus un hôte dont le bloc porte un
  `Include` : l'opération est refusée et nomme la ligne.
- Renommer un dossier refuse quand un fichier inclus y range un hôte aussi déclaré
  dans `~/.ssh/config`, au lieu de lui retirer ses réglages.
- Supprimer ou renommer un hôte aussi nommé avec d'autres (`Host web db`) est refusé,
  au lieu de laisser un hôte sans adresse.
- Changer la casse d'un nom ne fusionne plus deux hôtes (`prod` et `Prod`).
- `Port https` n'est plus ignoré ni effacé : Avash demande un numéro. `User %u-adm` se
  développe comme avec `ssh`.
- `ProxyJump ssh://compte@hôte:port` se lit comme avec `ssh`.
- La fiche d'un hôte écrit en plusieurs blocs montre l'adresse de la connexion, et
  l'enregistrer n'en écrit plus une autre.
- Annuler une suppression garde un mot de passe mémorisé depuis, et un seul bouton
  « Annuler » se montre, celui de la dernière opération.
- Vider la clé d'un hôte ou d'un dossier dit laquelle prend sa place.
- Deux enregistrements simultanés (bureaux, dossiers, snippets, tunnels) ne
  s'effacent plus l'un l'autre.
- Un fichier qui commence par une marque d'ordre (BOM) ne cache plus son premier
  hôte ; une note dit que `ssh` le refuse.
- **Modifier un hôte dont le bloc contient un `Include` n'efface plus les lignes
  écrites après lui** (compte, port, clé, dossier). La fiche montre le bloc tel
  qu'il est écrit, et l'`Include` garde sa place : ce qu'un enregistrement ne
  change pas garde son effet.
- Modifier un hôte déclaré dans plusieurs blocs part du bloc réécrit, et ne perd
  plus le dossier écrit dans un autre.
- Choisir comme première clé d'un hôte celle qui suivait ne l'écrit plus deux fois.
- Journal des commandes : une valeur JSON masquée qui finit par `\\n` ou `\\t`
  n'emporte plus la suite de la commande.
- **En anglais, les messages d'erreur s'affichent en anglais** (connexion,
  transferts, trousseau, tunnels, bureaux distants, journaux) ; ils restaient en
  français.
- **En vue partagée, un fichier déposé va au volet sous le pointeur**, qui devient
  l'actif. Il partait à l'autre session, bureau ou serveur SSH. Il arrive dans le
  dossier de cette session, même si son panneau SFTP n'a jamais été ouvert.
- **Un très grand texte dans le presse-papiers ne ferme plus un bureau distant**,
  RDP ou VNC. Copié sur le poste (plus de 16 Mio), il n'est pas transmis ; copié
  là-bas (plus de 8 Mio), il n'est pas repris. Avash le dit, et la session
  continue, sauf en VNC au-delà de 256 Mio.
- Copier dans un bureau puis changer d'onglet aussitôt donne bien ce texte à
  coller ailleurs, et revenir sur ce bureau n'écrase plus un texte copié depuis.
- Copier d'autres fichiers sur un bureau distant n'interrompt plus la réception
  en cours : ils se proposent quand elle est finie.
- Ctrl+V transmet le texte du poste aussi en bépo, en Dvorak et sur les autres
  claviers où le V n'est pas à sa place habituelle.
- **RDP, poste Linux : la variante du clavier compte** (bépo, Dvorak, Colemak,
  tchèque QWERTY, turc F). Le serveur la prenait pour de l'AZERTY ou du QWERTY,
  mot de passe compris. Sans équivalent sous Windows, Avash le dit.
- Un serveur RDP qui limite la définition ne reçoit plus de demandes de
  redimensionnement sans fin.
- VNC : un grand collage pendant une grande image ne fige plus le bureau.
- Bureau RDP au-delà de la 4K : des zones pouvaient rester à l'ancienne image.
- Lecteur partagé : un fichier temporaire que le bureau ouvre pour le supprimer à
  la fermeture ne reste plus dans le dossier.
- Déposer un fichier sur un bureau VNC dit que ce n'est pas possible, et la
  palette ne le propose plus.
- Ce qu'on tape pendant la reprise d'une connexion RDP ne se rejoue plus dans la
  session qui s'ouvre, et Ctrl ou Maj enfoncé avant de cliquer dans un bureau
  accompagne le clic.
- À la connexion d'un bureau RDP, un presse-papiers vide sur le poste ne s'annonce
  plus comme un texte : il pouvait vider celui d'une session xrdp reprise.
- **Un nom ou une adresse écrits en entier ouvrent cet hôte**, et non un autre qui
  a servi plus récemment, dans la recherche comme dans la palette.
- La ligne que `F2`, `F6`, `F8`, la barre du bas et, dès qu'on cherche, `Entrée`
  visent se voit dans le tableau des hôtes, et c'est la même pour tous.
- **Le terminal suit la place qu'il a** quand le panneau des fichiers s'ouvre avec
  les animations réduites, et dans les deux volets de la vue partagée.
- Le bouton « ··· » d'un hôte ouvre son menu.
- Sous Linux, `Ctrl+Maj+Tab` revient à l'onglet précédent.
- Un double-clic sur un hôte épinglé n'ouvre plus deux sessions, ni deux `Entrée`
  rapprochées deux demandes de mot de passe pour un même bureau.
- Le tableau des hôtes ne remonte plus en haut à chaque vérification d'état ou
  suppression.
- **Au clavier, une fenêtre qui s'ouvre prend la main** (tunnels, snippets, clés,
  import, enregistrements) : les touches n'agissent plus sur la liste restée
  derrière. `Maj+Tab` n'en sort plus sous Linux.
- Le clavier ne se perd plus après une connexion directe refusée, l'ouverture d'un
  dossier distant, le choix d'une étiquette ou « Ignorer », et les sessions
  restent atteignables par `Tab` quand on ferme l'active depuis l'écran des hôtes.
- `Ctrl+Maj+E` et `Ctrl+Maj+M` n'agissent plus sur une session que l'écran des
  hôtes cache.
- Dans une petite fenêtre, l'erreur d'une fiche se montre au lieu de rester sous le
  bord, et les lecteurs d'écran l'annoncent.
- Envoyer un snippet sans session ouverte le dit, au lieu de ne rien faire.
- Un snippet ou un tunnel supprimé pendant qu'on le modifie ne revient plus à
  l'enregistrement.
- Un clavier suisse sans variante s'annonce aux bureaux distants comme suisse
  allemand, et non romand.
- Changer de langue traduit aussi l'accueil sans hôte et le bandeau d'un bureau fermé.
- Connexion directe : une nouvelle clé d'hôte acceptée qui n'a pas pu être
  enregistrée dit pourquoi.
- Beaucoup d'étiquettes ne cachent plus les dossiers : elles défilent dans leur barre.
- Dans une fenêtre étroite, l'en-tête garde le nom du serveur et le mot
  « protégé » quand la connexion passe par un rebond.
- Raccourcir la conservation du journal des sessions se confirme d'abord, comme
  celle du journal des commandes.
- La fiche d'un nouveau bureau prend le port d'usage du protocole choisi, garde un
  port saisi à la main, et permet de revenir à SSH.
- « Reconnecter » un bureau en vue partagée lui rend son volet.
- Changer de langue retraduit aussi l'état des sessions, le chemin, la barre de
  sécurité, les épinglés et le panneau des fichiers, et n'efface plus les icônes
  des boutons.
- Contrastes relevés dans les deux habillages : bord des champs, anneau de focus,
  croix des onglets, notes sous la liste et messages gris du terminal.

## [0.25.2] - 2026-12-24

### Corrigé

- **L'écran des hôtes répond de nouveau quand une session est ouverte.** Sous
  Windows et macOS, une couche invisible du terminal prenait les clics et le
  clavier à sa place. Les bandeaux d'un bureau distant ne passent plus devant
  lui non plus.
- **Toutes les clés déclarées d'un hôte s'essaient**, pas seulement la première,
  même derrière un mot de passe mémorisé qui n'est plus le bon.
- **Sans clé déclarée, Avash essaie `id_rsa`, `id_ecdsa` et `id_ed25519` de
  `~/.ssh`**, comme `ssh`, avant de demander un mot de passe. Un mot de passe
  mémorisé passe devant elles.
- `IdentitiesOnly yes` sans `IdentityFile` s'en tient à ces clés, comme `ssh`.
- Un agent SSH chargé de nombreuses clés n'empêche plus de se connecter par mot
  de passe, ni des clés déclarées en nombre devant un serveur qui coupe vite.
- Un mot de passe mémorisé qu'un serveur refuse alors qu'une clé ouvre la session
  se signale, et ne lui est plus envoyé à chaque connexion.
- La fenêtre s'ouvre dans la place libre d'un petit écran, sans cacher la barre
  du bas derrière celle du système, et une boîte trop haute défile.
- **Ce que vous tapez ne part plus vers une session cachée** : ni pendant qu'un
  bureau distant se connecte, ni depuis l'écran des hôtes, ni quand « Rouvrir »
  rétablit vos onglets un par un, derrière le premier.
- **AZERTY : Ctrl+1 à Ctrl+9 changent d'onglet.** Ctrl+4 partait au serveur, où
  il pouvait tuer le programme en cours.
- **macOS : `|`, `{`, `[`, `\` et `~` se tapent dans un terminal** sur un clavier
  français, allemand ou espagnol.
- Dans un bureau distant, Ctrl+W, Ctrl+Tab et Ctrl+1 à 9 n'agissent plus aussi
  là-bas ; Ctrl+K y va, la palette passe à Ctrl+Maj+K.
- F11 sort toujours du plein écran, et les bords de l'écran y répondent.
- **VNC : coller dans le bureau n'écrase plus ce que vous venez d'y copier.**
- **Une console QEMU ou libvirt reçoit la touche, pas le caractère** : réglée sur la
  même disposition que votre clavier, elle ne tape plus « q » pour « a », et les
  touches mortes passent. Un système resté en QWERTY tape en QWERTY.
- Le texte copié entre un poste Linux ou macOS et un bureau Windows garde ses
  fins de ligne, dans les deux sens, quand le serveur demande l'authentification
  réseau (NLA), le réglage d'origine de Windows.
- Un bureau RDP passé sur un écran agrandi garde la taille de son texte.
- Un identifiant `alicia@example.com` part entier au serveur RDP, même quand son
  suffixe n'est pas le nom du domaine, et `AzureAD\alicia@example.com` se connecte.
- Sous macOS, dans un bureau distant : Verr. Maj, le pavé numérique, Option et
  les raccourcis avec Cmd font ce qu'ils disent. En VNC, Option vaut AltGr et Cmd
  gauche vaut Alt, sauf vers une console QEMU ou libvirt.
- Copier un fichier au clavier dans un bureau n'est plus annulé par le clic
  suivant ; les touches propres aux claviers brésiliens et japonais y passent.
- VNC : macOS et RealVNC se joignent en RFB 3.8.
- **`HostName` suit `ssh`** : posé par un bloc à motif, avec `%h`. Avash joignait
  sinon le nom de l'hôte, peut-être une autre machine.
- **Quitter Avash demande quand des sessions sont ouvertes**, avec le même
  réglage que la fermeture d'un onglet. Si la fenêtre ne répond plus, la fermer une
  seconde fois la ferme.
- Sous Windows, Alt+F4 ferme aussi la fenêtre quand un terminal a le clavier.
- Une mise à jour sous Windows propose au retour les onglets qu'elle a fermés.
- Un snippet à plusieurs lignes inséré « sans exécuter » prévient quand le serveur
  les exécuterait quand même.
- Changer le compte d'un bureau n'oublie plus le mot de passe d'un autre bureau
  du même compte ; supprimer un dossier oublie aussi les traces de ses hôtes.
- Sur une fenêtre basse, la colonne de gauche défile sans couvrir ses boutons.
- `IdentityAgent`, `PubkeyAuthentication no`, les jetons d'`IdentityFile` (`%h`,
  `%r`, `${VARIABLE}`…), `Port "2222"` et un même `Include` sous plusieurs hôtes
  se lisent comme `ssh`.
- La boîte « Mot de passe » dit quand une clé a une phrase de passe.
- **Reprendre un dossier garde les fichiers que vous y avez modifiés**, et les
  nomme.
- **Copier un dossier vers un autre hôte garde les droits, le propriétaire et les
  liens** des fichiers qu'il remplace.
- **L'envoi d'un nouveau fichier, coupé, ne laisse plus un fichier tronqué** sous
  son nom : il s'écrit en `….avash-part`, renommé une fois complet, et reprend là où
  il s'était arrêté. Un fichier remplacé, ou petit dans un dossier, s'écrit toujours
  sur place.
- Un fichier transféré garde ses droits, dans les deux sens : une clé en 0600
  n'arrive plus lisible par tous, un script reste exécutable.
- Un élément refusé n'arrête plus tout un dossier. La ligne dit « incomplet » et
  nomme ce qui manque, liens symboliques compris, jusqu'à ce que vous l'effaciez.
- Une copie d'hôte à hôte coupée se relance, une copie directe s'annule, et un
  dossier déjà là y fusionne au lieu de se ranger dedans.
- Déposer ou copier un dossier déjà présent chez la cible demande avant de
  remplacer.
- « Annuler » une copie directe arrête aussi `scp` sur le serveur.
- Deux envois vers le même nom ne se mêlent plus, et les noms très longs passent.
- **Un fichier copié par un bureau RDP garde sa date**, dans les deux sens, et les
  liens laissés de côté se disent.
- Une adresse IPv6 filtrée par un pare-feu n'empêche plus d'essayer l'IPv4.
- L'écran des hôtes nomme les directives SSH qu'Avash n'applique pas
  (`CertificateFile`, `AddressFamily`…) et prévient quand la configuration commune
  de l'ordinateur en impose d'autres.
- Modifier un hôte garde le retrait de son bloc et, sous Windows, les droits de
  `~/.ssh/config`.
- Sous Windows, une mise à jour prévient avant de fermer une autre fenêtre
  d'Avash.
- La recherche du terminal ne couvre plus le panneau SFTP, et se ferme en
  changeant d'onglet.
- **Une boîte ou un avis qui s'ouvre pendant que vous êtes dans une autre fenêtre se
  voit.** Il restait invisible jusqu'à votre retour, demande de mot de passe
  comprise.
- La fenêtre se réduit jusqu'à 640 × 380, et le tableau des hôtes y garde les noms
  et les adresses. La barre du bas ne perd plus le début de son message.
- Fermer un onglet depuis l'écran des hôtes y reste, en vue partagée aussi.
- Tab ne passe plus par le panneau de fichiers quand il est caché.
- Dans un bureau distant, Ctrl+Tab et Ctrl+chiffre vont au bureau quand Avash n'a
  pas d'onglet à montrer.
- macOS : les touches `<` et `@` d'un clavier européen ne s'échangent plus dans un
  bureau RDP.

### Sécurité

- **Un dossier distant au nom piégé n'exécute plus de commande** par « Aller ici
  dans le terminal » ou la copie directe, sous fish et sous Windows.
- Une clé révoquée, une autorité de certification ou une ligne illisible dans un
  fichier de `UserKnownHostsFile` refuse la connexion, comme dans `known_hosts`.
- **Deux machines de même adresse derrière deux bastions ne partagent plus leur
  mot de passe** quand un `HostKeyAlias` les distingue. Il se redemande alors une
  fois ; un bastion dans ce cas s'ouvre d'abord directement.
- Un fichier de `UserKnownHostsFile` présent mais impossible à lire refuse la
  connexion, au lieu d'être ignoré.
- **Le journal des commandes masque aussi** `$password = "…"`,
  `ConvertTo-SecureString`, `set -gx` et `setx`, `IDENTIFIED BY '…'`, les
  variables en `_KEY`, et les mots de passe de `plink`, `ldapsearch`, `sqlcmd`,
  `smbclient` et `xfreerdp`.

## [0.25.1] - 2026-12-23

### Ajouté

- **Une recherche se garde.** « Garder cette vue… », à côté des filtres de
  l'écran des hôtes, range la recherche en cours dans la colonne de gauche, sous
  le nom de votre choix. Une vue compte ses hôtes au fil des changements : « web
  prod » suit les serveurs ajoutés depuis.
- **Une connexion coupée dit pourquoi.** Le terminal écrit la date, l'heure et
  la raison (serveur muet, fermeture par le serveur avec son message, réseau
  tombé, port série débranché), et l'onglet dit « coupée » au lieu de
  « terminée ». Les bureaux distants montrent aussi l'heure de la fin.

### Corrigé

- Dans l'écran des hôtes, « Injoignable » n'est plus coupé.
- Le nom d'une session terminée se lit de nouveau sur la ligne active.
- **`~/.ssh/config` garde tout ce que vous y avez écrit.** Modifier un hôte ne
  perd plus ses clés supplémentaires, un `Port 22` explicite, l'ordre d'un
  `ProxyCommand` et d'un `ProxyJump`, ni un second bloc du même nom. Le ranger
  puis le supprimer n'emporte plus le commentaire de l'hôte suivant.
- Supprimer un hôte ou un dossier ne fait plus disparaître les hôtes d'un
  `Include` écrit dessous : Avash refuse et dit quelle ligne déplacer.
- Un dossier se renomme entièrement ou pas du tout, et un ajout interrompu ne
  peut plus laisser une ligne tronquée dans `~/.ssh/config`.
- **Un gros collage ne gèle plus le terminal**, et fermer l'onglet coupe la
  session même si le serveur ne lit plus rien.
- **Plus de fausse alerte « la clé d'hôte a changé »** quand `known_hosts` ne
  porte qu'une clé RSA ou ECDSA d'un serveur qui en offre aussi une Ed25519.
- Une session quittée par `exit` ne se dit plus « coupée » si le serveur ferme
  la connexion sans fermer d'abord le terminal.
- **Un mot de passe tapé reste dans sa boîte.** Un bureau distant qui finit de
  se connecter derrière elle ne prend plus le clavier, et l'onglet affiché ne
  change plus sous vos doigts.
- **L'envoi d'un snippet nomme toujours sa cible**, « protégé » compris, même
  quand une seule session est ouverte ; il ne la coche que si vous la regardez.
- **Bureau distant : ce que vous y copiez y reste.** Un clic n'y réannonce plus
  le texte du poste s'il n'a pas changé.
- **Des fichiers envoyés à un bureau RDP gardent leur contenu.** Un chemin de
  plus de 259 caractères décalait tous les suivants ; il est écarté, et Avash le
  dit.
- **Vos fichiers vont où vous regardiez.** « Envoyer… » garde la session du
  clic même si vous changez d'onglet ; un fichier déposé sur l'écran des hôtes ou
  sur une boîte ne part plus vers la session cachée derrière.
- **Écran des hôtes** : les touches du bas agissent sur la sélection, même après
  un tri ; Maj+F10 donne le clavier au menu, épinglés compris ; après une
  suppression, le clavier passe à la ligne voisine.
- **Renommer un dossier** du nom d'un autre est refusé au lieu de les mêler, et
  sa protection le suit toujours.
- « Se reconnecter » suit la fiche corrigée entre-temps. Créer un bureau n'oublie
  plus le mot de passe d'un autre.
- Un bureau dont la fiche est supprimée garde son cadre rouge ; « Produits »
  n'est plus peint en rouge de production.
- Un envoi SFTP terminé n'efface plus le chemin que vous tapez.
- **Une reprise d'envoi ne se greffe plus sur un autre fichier.** Si celui du
  serveur a été remplacé entre-temps, Avash refuse et le dit. Une copie d'un hôte
  à l'autre ne supprime plus un fichier apparu pendant la copie.
- **Un rebond à mot de passe fonctionne** : il prend celui que vous avez mémorisé
  en ouvrant une session sur lui. Sans cela, Avash le nomme au lieu de demander
  trois fois le mot de passe de la cible.
- La clé déclarée d'un hôte passe avant les autres clés de l'agent : un agent bien
  garni n'épuise plus les essais permis par le serveur.
- Un panneau SFTP dont le serveur a coupé le canal se rouvre tout seul ; un tunnel
  dont la destination meurt rend la main au programme qui s'en sert.
- **Bureau distant** : un son ou une copie pendant un redimensionnement ne ferme
  plus la session ; un gros fichier arrive aussi sur une liaison lente ; un
  fichier reçu incomplet se dit ; une réception s'arrête si vous copiez autre
  chose là-bas et que le serveur ne protège pas sa liste.
- Lecteur partagé : changer seulement la casse d'un nom n'est plus refusé sous
  Windows et macOS.
- Un glissé relâché hors du bureau distant s'y termine aussi ; la molette compte
  des crans, et un défilement horizontal ne fait plus monter la page.
- Un équipement qui refuse un second canal ne retient plus le panneau SFTP.
- Les `Include` entre guillemets, à motif de répertoire ou écrits dans un
  fichier inclus se lisent comme `ssh` les lit.

### Sécurité

- **Le journal des commandes masque deux formes de plus** : un secret nommé dans
  un corps JSON (`"password":"…"`) et après une option à un seul tiret
  (`-storepass …`, `-Password …`).
- **Il s'efface enfin comme annoncé.** Allumé sans que sa durée ait été touchée,
  il n'effaçait jamais rien ; les 90 jours affichés s'appliquent au prochain
  lancement.
- Un `journal.yaml` mal écrit ne rallume plus l'enregistrement des sessions et
  n'efface plus vos exceptions.
- Sans dossier de téléchargements, un fichier SFTP va dans `Downloads`, jamais à
  la racine de votre répertoire personnel.
- Sous macOS, une ancienne archive signée ne passe plus pour une mise à jour.
- `HostKeyAlias`, `StrictHostKeyChecking yes`, `UserKnownHostsFile` et
  `IdentitiesOnly yes` de `~/.ssh/config` sont honorés.
- Un serveur RDP ou VNC ne peut plus occuper votre processeur par des copies
  d'écran sans fin.
- Une adresse, un compte ou un rebond qu'un shell exécuterait (`x$(…)`) est
  refusé, à la saisie comme à l'import : `ssh` les passe au shell quand un
  `ProxyCommand` emploie `%h` ou `%r`.

## [0.25.0] - 2026-12-23

### Ajouté

- **Un dossier porte ses réglages SSH.** Utilisateur, clé et rebond se donnent
  une fois, par « Réglages SSH… » dans le menu du dossier ; ses hôtes les
  reprennent quand leur fiche les laisse vides. Ils sont écrits dans
  `~/.ssh/config` : `ssh`, `scp` et `git` les suivent aussi.

- **La production se protège.** Un dossier nommé « prod » ou « production »,
  ou celui que vous choisissez, donne à ses sessions un cadre rouge et le mot
  « protégé ». Avash y demande confirmation, serveur nommé, avant de coller
  plusieurs lignes ou d'envoyer une commande à plusieurs sessions.

- **Une nouvelle interface, « Console »**, dans l'esprit d'un terminal Linux.
  Les sessions ouvertes passent à gauche, au-dessus des hôtes épinglés et des
  dossiers, chacun à sa couleur. « Encre », l'habillage d'avant, reste au
  choix dans les réglages, en sombre comme en clair.

- **Le chemin de la session, en tête** : de votre ordinateur au serveur, rebond
  par rebond, avec le verdict de chaque clé.

- **Une barre de touches** rappelle en bas ce que fait l'écran affiché ; dans
  une session, les touches de fonction restent au serveur.

- **Épingler** un hôte le garde sous la main dans la barre latérale.

- **Menus et fenêtres harmonisés** : mêmes mots, même ordre et touches rappelées
  d'un menu à l'autre ; mêmes boutons, titres et tailles de texte partout.

- Le panneau de fichiers se lit comme `ls -l` : droits, taille, date, couleurs.

- **Un écran des hôtes, tenu pour des centaines de serveurs.** Il remplace
  l'accueil : une recherche sur le nom, l'adresse, le dossier et les
  étiquettes à la fois (« web prod »), des filtres, un tri par colonne, les
  derniers utilisés en tête. Une adresse inconnue s'y joint directement. Tout
  se fait au clavier, et « Tous » le ramène pendant une session.

- **Gérer plusieurs hôtes à la fois.** `Ctrl+clic`, `Maj+clic` ou `Ctrl+A`
  choisissent des hôtes et des bureaux ; ils se déplacent ou se suppriment
  ensemble, par la barre qui apparaît, le clic droit, `Suppr` ou le
  glisser-déposer.

- **Annuler** une suppression ou un déplacement : le fichier de configuration
  et les mots de passe reviennent comme avant.

- « Nouvel hôte » ajoute un hôte ou un bureau sans s'y connecter, y compris depuis
  le menu d'un dossier ; `F2` ouvre la fiche de l'hôte.

- Un dossier se range dans un autre, et se supprime au choix avec ou sans ses
  hôtes.

### Sécurité

- **Documents générés : davantage de secrets affichés sont masqués.** Les
  étiquettes de plusieurs mots (`Unseal Key 1:` de Vault, `Password for
  ada:`, `New password (again):`, `Clé de chiffrement :`) et les mots
  courants d'autres langues (`contraseña:`) perdent leur valeur, comme les
  mots de passe à espaces d'un fichier de variables (`db_pwd=…`).

- **Journal des commandes : un secret écrit avec des guillemets ou des
  barres obliques inverses est masqué** : `my\sql -p…`, `mysql -"p…"`,
  `export "DB_PASSWORD"="…"`. Les commandes déjà notées ne sont pas
  réécrites.

### Corrigé

- **Un rebond à plusieurs sauts ne rend plus `~/.ssh/config` illisible.** Saisi
  comme l'exemple de la fiche, « bastion, relais:2200 », il était écrit avec
  l'espace, et `ssh` refusait alors tout le fichier. Il s'écrit sans ; un port
  impossible ou un maillon incomplet est refusé. Pour un hôte déjà enregistré
  ainsi, ouvrez sa fiche et enregistrez-la.

- Un compte qui contient `@` (`ada@domaine@bastion`) est lu en entier dans un
  rebond, et `ProxyCommand none` écarte le rebond qui le suit, comme avec `ssh`.

- Une chaîne de rebonds dont le deuxième maillon a son propre rebond est
  acceptée : `ssh` la suit de la même façon.

- Un hôte ajouté à un `~/.ssh/config` qui finit par `Host *` s'écrit avant ce
  bloc : après lui, son utilisateur, son port et sa clé étaient ignorés.

- La liste des hôtes montre l'utilisateur et le port que donne un bloc à motif
  (`Host *`), et un mot de passe tapé pour un tel hôte se retrouve à la
  connexion suivante.

- Journal et documents : une redirection juste après une option de mot de
  passe garde le nom de son fichier, et une ligne citée par un compilateur ou `grep -n`
  (`auth.go:42: …`) reste lisible.

- Lecteur partagé RDP : un fichier dont le nom commence par `*` n'est plus
  absent de la liste.

- Sécurité RDP standard : un envoi trop long pour le protocole est refusé au
  lieu de partir sous une longueur fausse.

## [0.24.1] - 2026-12-18

### Sécurité

- **RDP : un serveur ne peut plus arrêter la session en annonçant une image
  immense.** Une mise à jour bitmap de quelques octets, aux dimensions
  annoncées de 65 535 pixels de côté, faisait réserver plusieurs gigaoctets
  au processus RDP, qui s'arrêtait avec la session. Ces dimensions sont
  désormais refusées avant toute réservation.

- RDP : un certificat de licence au module RSA nul ou trop court est
  refusé ; un module nul arrêtait la connexion.

- Les traces de diagnostic RDP (`AVASH_RDP_TRACE`) ne contiennent plus les
  secrets de l'échange de licence ni le cookie de reconnexion automatique :
  des premiers elles ne gardent que la longueur, le second n'y paraît plus.

## [0.24.0] - 2026-12-15

### Modifié

- Le journal des sessions est coupé par défaut : une installation neuve
  n'enregistre rien tant qu'on ne l'a pas activé dans les Paramètres, et la
  conservation par défaut passe d'un an à 30 jours. Un journal qui porte déjà
  des sessions garde l'enregistrement actif et sa conservation d'un an.

### Sécurité

- **RDP : les traces de diagnostic ne contiennent plus le mot de passe.**
  Activées par `AVASH_RDP_TRACE` au filtre `debug` ou `trace` global, elles
  écrivaient dans leur fichier les identifiants remis au serveur par NLA,
  avant chiffrement. La bibliothèque d'authentification n'y écrit plus rien,
  une requête CredSSP n'y est décrite que par sa forme, et toute ligne où le
  mot de passe serait reconnu est retirée à l'écriture. Le filtre conseillé
  pour suivre une connexion, `ironrdp_connector=debug`, n'écrivait pas le mot
  de passe ; il n'écrit plus non plus l'échange NTLM. Ces traces nomment
  toujours le serveur et le compte : elles restent à relire avant d'être
  transmises.

- Un mot de passe tapé dans un terminal n'est plus écrit dans le journal des
  sessions. La saisie reconnue comme secrète (invite de `sudo`, de `passwd`,
  d'un `ssh` en rebond, saisie sans écho) était enregistrée, chiffrée, et
  seulement marquée ; elle est désormais retirée avant l'écriture, et le
  journal n'en garde que la place et la longueur. Les documents et l'export
  avec les frappes montrent des étoiles à sa place, et l'audit dit « saisie
  retirée ». Le repérage reste une heuristique : un secret qu'il ne reconnaît
  pas est toujours écrit, ce que l'écran affiche reste enregistré, et ce
  qu'il prend à tort pour un secret (une touche tapée dans vim, une commande
  tapée en avance sur son écho) n'est plus dans le journal. Les sessions
  déjà enregistrées ne sont pas réécrites : elles gardent leurs mots de
  passe marqués jusqu'à leur purge (voir `SECURITY.md`).

## [0.23.0] - 2026-12-14

### Ajouté

- Le journal des sessions se coupe, pour toutes les sessions (Paramètres) ou
  pour un hôte (son menu). Coupé, rien de la session n'est écrit, et le voyant
  de l'onglet le dit ; le reprendre se confirme dans une boîte du système. Le
  changement vaut pour les sessions ouvertes ensuite.
- Une note sous la liste des hôtes signale que `~/.ssh/config` contient des
  blocs `Match`, dont Avash n'applique pas les directives, ou un `Include`
  écrit sous un bloc `Host` qui déclare des hôtes que `ssh` ne connaît pas.

### Modifié

- La case « Inclure les mots de passe (en clair) » de la procédure est
  décochée par défaut : une procédure ne garde les secrets que si on la coche.

### Corrigé

- Un `.deb` ou un `.rpm` installé signale désormais une nouvelle version et
  renvoie vers la page des versions, au lieu de s'en remettre à un
  gestionnaire de paquets qui ne le mettrait jamais à jour.
- Windows : désinstaller avec « Supprimer les données de l'application »
  efface aussi la configuration, le journal des commandes et les
  enregistrements, et plus seulement les données de la webview. Le README
  dit comment effacer les mots de passe enregistrés, sur chaque système.

## [0.22.0] - 2026-12-12

Cette version corrige les défauts trouvés par une revue complète du code,
dont trois de sécurité graves : la poignée de main TLS du RDP, la lecture de
`known_hosts` haché et l'action « Aller ici dans le terminal » du panneau
SFTP. Mise à jour recommandée.

### Modifié

- **Journal des sessions : plus de boîte de phrase de passe au premier
  lancement sans trousseau.** Quand le trousseau du système manque et
  qu'aucune phrase n'a encore été définie, l'accueil s'ouvre sans rien
  demander. La première session enregistrée signale par un avis qu'elle est
  sous clé éphémère, et la phrase se définit dans Paramètres › Journal des
  sessions. Une phrase déjà définie reste demandée au lancement.
- **Les consentements qui exposent un secret se donnent dans une boîte du
  système** : oublier une clé d'hôte SSH changée (l'empreinte présentée y
  figure), laisser un mot de passe mémorisé suivre une fiche vers une autre
  adresse, prêter l'agent SSH pour une copie directe. Une seule boîte de
  consentement à la fois, avec un répit croissant après un refus.
- **Les confirmations attendent leur tour** au lieu de se remplacer ; un lien
  OSC 8 dont le texte n'est pas l'adresse demande confirmation ; une mise à
  jour reportée se redemande au lancement ; Échap pendant une connexion
  directe l'annule.
- **SFTP : les fichiers partiels se nomment `nom.avash-part`** ; un
  téléchargement interrompu avec une version précédente repart de zéro. Une
  copie de dossier d'hôte à hôte dit les entrées qu'elle a écartées.
- **Conservation du journal des commandes : jamais sous trente jours**, et la
  raccourcir demande confirmation, dans les Paramètres comme dans la fenêtre
  du journal.
- **Accessibilité** : la barre d'onglets suit le motif des onglets ARIA, la
  fin d'une session et sa cause sont annoncées hors du terminal, le panneau
  SFTP annonce ses résultats, et un réglage « Prise en charge des lecteurs
  d'écran dans les terminaux » expose leur texte (coupé par défaut).
- **Bureau distant** : le canal graphique n'annonce plus la version 10.3 ; un
  seul canal graphique vit à la fois.
- **Publication** : seuls les tags de version finale publient ; les paquets
  `.deb` et `.rpm`, mis à jour par leur gestionnaire, ne sont plus signés
  pour la mise à jour intégrée ; l'archive de mise à jour macOS porte sa
  version dans son nom. `CONTRIBUTING.md` permet de construire depuis un
  clone neuf.

### Corrigé

- **SSH** : une apostrophe ou un guillemet écrit dans `~/.ssh/config` ne fait
  plus rejeter tout le fichier par `ssh` ; les directives placées avant le
  premier `Host` ou après un `Include` s'appliquent comme chez OpenSSH ;
  ranger un hôte ne réécrit plus les fins de ligne du reste du fichier ; un
  dossier écrit à la main avec des espaces se renomme et se supprime.
- **SSH** : déployer une clé sur un serveur dont `authorized_keys` ne finit
  pas par un saut de ligne ne la colle plus à la précédente ; un tunnel local
  ou SOCKS ne s'arrête plus sur une erreur passagère et borne ses connexions ;
  la sonde de santé essaie toutes les adresses d'un nom ; fermer une console
  série libère le port même si l'équipement ne lit plus.
- **Import** : un alias qui ne diffère d'un existant que par la casse est
  renommé ; hors Windows, les sessions MobaXterm mal décodées sont ignorées ;
  un tube nommé ne bloque plus l'import. Sous Windows, la migration des
  données hors du profil itinérant aboutit entre deux volumes.
- **SFTP** : un dossier interrompu reprend dans le même dossier ; un nom
  contenant `\` ne fait plus échouer tout un dossier ; un fichier dont le
  serveur n'annonce pas la taille se copie entier ; des tailles aberrantes ne
  font plus déborder les calculs ; les noms distants piégés s'affichent
  neutralisés ; le nombre d'éléments s'accorde ; une adresse IPv6 passe à scp
  entre crochets.
- **Bureau distant** : un PDU de redirection court ne fait plus paniquer la
  session ; le codec progressif et le canal graphique ne bouclent plus ni ne
  dessinent de travers sur un flux malformé ; une réactivation muette du
  serveur ferme la session au bout de 25 s ; une taille de fichier que le
  serveur ne donne pas se dit « taille inconnue » ; fermer un bureau laisse au
  processus une seconde pour retirer ses fichiers temporaires.
- **VNC** : une touche relâchée après son modificateur est relâchée côté
  serveur ; une panique du décodeur ou un flux zlib tronqué arrivent en
  erreur ; une bannière qui n'est pas du RFB est refusée comme telle.
- **Journal des sessions** : sans OSC 133, une première ligne de sortie qui
  finit par le nom de la commande ne disparaît plus ; renouveler la clé sous
  phrase de passe est durable ; sous Windows, le jeu de clés tient au-delà de
  douze clés ; un disque qui ne répond plus ne fige plus les terminaux ; le
  masquage d'une longue ligne de JSON est linéaire ; une commande validée
  avant le retour de l'écho de la précédente garde son code de retour (#40,
  ligne tapée).
- **Interface** : renommer un bureau garde ses accords « sans NLA » et « TLS
  hérité » ; supprimer la définition d'un tunnel pendant son ouverture ne
  laisse plus de tunnel orphelin ; en vue partagée, le volet qui a le clavier
  est l'onglet actif pour toutes les actions ; le mot de passe d'un bureau
  n'est mémorisé qu'une fois accepté ; les frappes pendant la connexion d'un
  terminal ne partent plus ; un snippet garde `{{.Names}}` tel quel ; les
  avis restent tant qu'on les survole ; pluriels accordés selon la langue.
- **Import PuTTY par le registre Windows** : une session dont l'hôte, le
  compte ou la clé n'a pas pu être décodé est ignorée, au lieu d'être écrite
  avec des caractères de remplacement.
- **Journal sous PowerShell** : l'écho d'une commande repeinte à chaque
  frappe est retiré de la procédure.
- **Porte et CI** : `check.sh` ne dit plus « Tout est vert » quand des
  contrôles ont été sautés faute d'outil ; les gardes tournent en CI ; clippy
  bloque sous Windows et macOS ; des scénarios bout en bout qui ne pouvaient
  pas conclure se disent sautés ; la suppression du profil WebView2 et du bac
  à sable de la suite ne fait plus échouer une passe verte (#70).

### Sécurité

- **RDP : la poignée de main TLS prouve que le serveur possède la clé de son
  certificat.** Sur le chemin TLS par défaut, la signature de la poignée de
  main n'était pas vérifiée : quelqu'un placé sur le réseau pouvait présenter
  le certificat d'un serveur déjà connu sans en avoir la clé, l'épinglage le
  reconnaissait, et la session passait par lui (écran, frappes,
  presse-papiers, lecteur partagé ; mot de passe compris sur un bureau sans
  NLA). La signature est vérifiée avant l'épinglage, en RDP comme en VNC sous
  TLS ; une signature fausse refuse la connexion. `SSLKEYLOGFILE` n'est plus
  honorée par les binaires publiés.
- **SSH : `known_hosts` se lit comme OpenSSH le lit** : lignes hachées
  (`HashKnownHosts yes`, défaut de Debian et d'Ubuntu), motifs, négation,
  casse indifférente, fichier commun `/etc/ssh/ssh_known_hosts`. Un hôte
  épinglé par l'un de ces moyens passait pour un premier contact, et la clé
  présentée, quelle qu'elle soit, était apprise. `@revoked` et
  `@cert-authority` sont honorés jokers compris.
- **SFTP : « Aller ici dans le terminal » ne tape plus un nom de dossier
  piégé.** Un dossier dont le nom porte un caractère de contrôle, créé par un
  autre utilisateur du serveur, faisait exécuter la suite du nom comme une
  commande.
- **SSH : un hôte derrière un `ProxyCommand` est refusé** au lieu d'être joint
  en direct par une autre route ; `avash run` et la sonde de santé suivent
  `ProxyJump`.
- **SFTP : la copie directe d'un hôte à l'autre ne passe plus le chemin
  d'arrivée au shell de l'hôte cible** (scp historique) ; deux téléchargements
  de même nom ne se mélangent plus ; un téléchargement ne remplace plus un
  fichier présent ; sous macOS, deux noms qui ne diffèrent que par la casse ne
  s'écrasent plus ; les cartes de reprise d'un envoi ne sont plus écrites
  dans le dossier envoyé.
- **Interface : la page ne peut plus décider seule d'un consentement de
  sécurité.** Un mot de passe mémorisé ou un dossier partagé ne suit plus une
  fiche repointée vers un autre serveur ; la page ne peut plus effacer une
  ligne de `known_hosts`, naviguer hors de l'application, ni ouvrir la boîte
  de sélection de fichiers elle-même ; sous Windows, le binaire publié ignore
  `TAURI_WEBVIEW_AUTOMATION`.
- **Mise à jour intégrée : pas de retour en arrière.** Une version annoncée
  que les signatures du manifeste ne portent pas est refusée.
- **Lecteur partagé RDP confiné** : tout accès passe par le descripteur du
  dossier partagé ; un renommage de dossier parent ne fait plus sortir une
  poignée de la racine.
- **Entrées du serveur bornées** : canaux graphiques, réassemblage des canaux
  dynamiques (16 Mio), mises à jour fragmentées, file du lecteur partagé,
  codages VNC non annoncés, tailles et indices des décodeurs. Une coupure
  pendant NLA n'est plus présentée comme des identifiants acceptés ; une
  ligne illisible de `rdp_known_hosts` refuse la connexion ; un texte du
  serveur ne peut plus déclencher une question de repli.
- **Journal des sessions** : une commande tapée avec une espace en tête ne
  ressort plus nulle part, OSC 133 ou non ; une sortie distante ne peut plus
  faire allouer des centaines de mégaoctets à la génération d'un document ; un
  lot à longueur démesurée est refusé avant lecture ; `keys.avk` est conservé
  tant que le trousseau n'a pas tenu le jeu trente jours. Masquage étendu
  (affectations imbriquées, jetons connus, `X-Vault-Token:`, outils
  `mariadb-*`, noms en `.exe`).
- **Front** : une question de sécurité arrivée par le réseau ne remplace plus
  la question affichée sous le clic ; un collage de plusieurs lignes est
  montré avant d'être envoyé ; les mots de passe ne restent plus dans les
  champs cachés ; l'aperçu de l'import est construit en texte.
- **SSH** : un marqueur interne ne se reconstitue plus par imbrication dans une
  invite du serveur ; le mot de passe n'est plus envoyé à plus de deux invites
  masquées ; une clé ne peut plus être créée sous le nom d'un fichier
  qu'OpenSSH lit dans `~/.ssh`.
- **Chaîne de publication** : `signer` et `publier` refusent tout fichier dont
  l'empreinte ne correspond pas à celle transmise par le job qui l'a produit ;
  le job qui publie n'exécute plus d'outil tiers ; un tag hors de `main` ou en
  désaccord avec les versions déclarées est refusé ; une lecture en échec des
  alertes d'analyse de code arrête la publication ; compilateurs en version
  exacte.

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

[Non publié]: https://github.com/AdrienAvalon/avash/compare/v0.27.2...HEAD
[0.27.2]: https://github.com/AdrienAvalon/avash/releases/tag/v0.27.2
[0.27.1]: https://github.com/AdrienAvalon/avash/compare/v0.27.0...v0.27.1
[0.27.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.27.0
[0.26.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.26.0
[0.25.3]: https://github.com/AdrienAvalon/avash/releases/tag/v0.25.3
[0.25.2]: https://github.com/AdrienAvalon/avash/releases/tag/v0.25.2
[0.25.1]: https://github.com/AdrienAvalon/avash/releases/tag/v0.25.1
[0.25.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.25.0
[0.24.1]: https://github.com/AdrienAvalon/avash/releases/tag/v0.24.1
[0.24.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.24.0
[0.23.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.23.0
[0.22.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.22.0
[0.21.3]: https://github.com/AdrienAvalon/avash/releases/tag/v0.21.3
[0.21.2]: https://github.com/AdrienAvalon/avash/releases/tag/v0.21.2
[0.21.1]: https://github.com/AdrienAvalon/avash/releases/tag/v0.21.1
[0.21.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.21.0
[0.20.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.20.0
