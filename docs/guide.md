# Guide d'utilisation

Ce guide détaille l'usage d'Avash ; le [README](../README.md) en donne la vue
d'ensemble, [SECURITY.md](../SECURITY.md) le modèle de sécurité.

## Vos hôtes, tels quels

- **Rien à migrer.** Avash lit `~/.ssh/config` et y écrit ce que vous ajoutez, au
  format d'OpenSSH : vos hôtes apparaissent au premier lancement, et `ssh` en
  ligne de commande continue de voir la même chose. Quelques exceptions, chacune
  signalée par une note sous la liste des hôtes : les blocs `Match`, dont
  Avash n'applique pas les directives, `CertificateFile`, `AddressFamily` et
  quelques autres, un `Port` écrit en lettres (`Port https`) ou un fichier inclus
  illisible, dont Avash ne joint pas les hôtes, la configuration commune de l'ordinateur
  (`/etc/ssh/ssh_config`) quand elle change la route, et un `Include` écrit sous un bloc
  `Host`, que `ssh` n'applique qu'à l'hôte de ce bloc (placez-le en tête du
  fichier). Tant qu'il y est, Avash refuse de supprimer cet hôte.
- **Lisible.** En tête, le chemin va de votre ordinateur au serveur, rebond par
  rebond, avec le verdict de chaque clé. En bas, une ligne dit ce que la connexion a
  réellement négocié : clé d'hôte déjà connue ou apprise à l'instant, empreinte,
  échange de clés, chiffrement, méthode d'authentification. Rien n'est déduit
  de la configuration.

## Premier lancement

1. Vos hôtes de `~/.ssh/config` sont déjà dans la barre latérale ; **double-clic**
   pour ouvrir un terminal, `Ctrl+Maj+B` pour le panneau de fichiers.
2. **Connexion directe** (« + nouvelle ») pour un serveur SSH, un bureau RDP ou VNC, ou un
   port série qui n'y est pas encore ; cochez « enregistrer » et un hôte SSH
   (au format d'OpenSSH) ou un bureau y reste. Un port série ne s'enregistre pas.
   Le mode **Local** ouvre un shell de votre ordinateur dans un onglet : ceux du
   système sous Linux et macOS ; PowerShell, l'invite de commandes, Git Bash et
   vos distributions WSL sous Windows (à partir de Windows 10 1809 ou de
   Windows Server 2019). Sous Windows, la liste propose aussi le **Shell
   Avash**, livré avec l'application : un shell compatible bash et les
   commandes Unix courantes (`ls`, `grep`, `sed`, `find`…), sans rien
   installer. Il lance les programmes de Windows et lit ses chemins
   (`C:/Users/…`) : ce n'est pas un Linux. `find` y affiche ses chemins avec
   `/`, pour que `find … | xargs …` fonctionne ; les autres commandes gardent
   les `\` de Windows (derrière elles, `xargs -d '\n'` ou `xargs -0`) ; les
   messages d'erreur de la plupart de ses commandes commencent par
   `avash-shell.exe`. La palette (« Terminal local ») ouvre
   directement votre shell habituel. La première fois après chaque lancement,
   Avash demande votre accord dans une boîte du système. Un terminal local
   n'entre dans aucun journal.
3. `Ctrl+Maj+K` pour tout le reste : hôtes, bureaux, langue, santé des hôtes,
   enregistrements, journal, diagnostic, réglages. Le mot de passe, une seule fois : il va au trousseau.

## Au quotidien

| Raccourci | Action |
|---|---|
| `Ctrl+Maj+K` | Palette de commandes : hôtes, actions, langue, santé, enregistrements |
| `Ctrl+W` · `Ctrl+Tab` · `Ctrl+1`…`9` | Fermer (confirmation si la session est ouverte), suivant, aller à un onglet |
| `Ctrl+Maj+C` · `Ctrl+Maj+V` | Copier, coller dans un terminal ; sous Windows, `Ctrl+C` (avec une sélection) et `Ctrl+V` aussi, comme dans Windows Terminal |
| `Ctrl+Maj+B` | Panneau de fichiers (SFTP) |
| `Ctrl+Maj+E` | Vue partagée : deux onglets côte à côte ; le volet cliqué devient l'onglet actif (trait d'accent), et un fichier déposé va au volet sous le pointeur |
| `↑` `↓` `Entrée` `Maj+F10` | La barre latérale entière au clavier : sessions, épinglés, dossiers |
| `Ctrl+clic` · `Maj+clic` · `Ctrl+A` | Choisir plusieurs hôtes dans la barre latérale ; `Échap` désélectionne |
| `F2` · `Suppr` | Modifier l'hôte ; supprimer l'hôte ou la sélection |
| `F5` · `F6` · `F7` · `F8` | Écran des hôtes : vérifier leur état, déplacer, nouveau dossier, supprimer |

Hors d'un terminal, `Ctrl+K` et `Ctrl+B` suffisent ; dans un terminal, ils
restent au shell distant (préfixe tmux, effacement de fin de ligne readline).
La barre du bas rappelle les touches de l'écran affiché ; dans une session, les
touches de fonction vont au serveur, sauf `F11` sur un bureau distant (plein
écran).

Une console QEMU ou libvirt (VNC) reçoit la touche, pas le caractère : réglez le
système distant sur la même disposition que votre clavier. Vers les autres
bureaux VNC depuis un Mac, Option vaut AltGr et Cmd gauche vaut Alt.

Un bureau RDP traduit les touches selon la disposition qu'Avash lui annonce,
celle de votre poste. Sous Linux, la variante compte : le bépo et le Colemak se
reconnaissent à partir de Windows 11, le Dvorak sur tous les Windows. Une
variante que Windows n'a pas (Workman, Neo) se dit à la connexion : la variable
d'environnement `AVASH_RDP_LAYOUT` en annonce alors une autre, par son nom
(`fr`, `us(dvorak)`) ou par son identifiant Windows (`0x00010409`).

- **Réglages** : en bas de la barre latérale, une seule fenêtre pour la langue,
  l'habillage, le thème, la taille du texte, `Ctrl+C`/`Ctrl+V`, le presse-papiers
  et le son des bureaux distants, le journal des commandes et celui des sessions ;
  la palette les garde aussi. On y vérifie les mises à jour, comme d'un clic
  sur le numéro de version.
- Interface en **français** et en **anglais** : suit la locale, se change dans les
  réglages ou la palette, ou `AVASH_LANGUE=fr|en`.
- **Habillage** : « Console », dans l'esprit d'un terminal Linux, ou « Encre »,
  au choix dans les réglages ; chacun en **sombre ou clair**, d'un clic en bas
  de la barre latérale. Les polices sont embarquées, l'interface ne charge rien du réseau.
- **Trouver un hôte** : l'écran des hôtes cherche plusieurs mots à la fois dans
  le nom, l'adresse, le dossier et les étiquettes. Un nom ou une adresse écrits
  en entier passent devant, puis les noms qui commencent ainsi, puis les
  derniers utilisés ; la palette range pareil. Dès qu'on cherche, `Entrée` ouvre la
  ligne marquée, que visent aussi les touches de la barre du bas ; `↓` descend dans le tableau,
  où `Entrée` ouvre, `Espace` choisit, `F2` modifie, `Suppr` supprime et `/`
  revient à la recherche.
- **Garder une recherche** : « Garder cette vue… » retient les mots cherchés, le
  filtre et le dossier, sous un nom, dans la colonne de gauche ; la palette
  l'ouvre aussi. Son compte suit vos hôtes, et « Tous » en sort. Clic droit,
  `F2` ou `Suppr` pour la renommer ou la supprimer ; garder une vue sous le même
  nom la remplace.
- **Sessions et épinglés** : les sessions ouvertes sont en haut de la barre
  latérale, à la couleur de leur dossier. « Épingler », dans le menu d'un hôte,
  le garde juste en dessous.
- **Ranger ses hôtes** : « Nouvel hôte » en ajoute un sans s'y connecter, « + dossier »
  crée un dossier. Une sélection se déplace ou se supprime d'un coup, par la
  barre qui apparaît, le clic droit ou le glisser-déposer ; un dossier se range
  dans un autre par son menu. Après une suppression, un déplacement ou un
  renommage, « Annuler » remet tout comme avant, mots de passe compris.
- **Renommer un hôte** : les rebonds (`ProxyJump`) qui passent par lui, ses tunnels et
  ses onglets suivent son nouveau nom. Avash donne les lignes à corriger à la main,
  dans un fichier inclus par exemple. Avant une suppression, la question dit ce qui
  passe par l'hôte.
- **Régler un dossier entier** : « Réglages SSH… », dans le menu d'un dossier,
  donne à ses hôtes un utilisateur, une clé et un rebond. La fiche d'un hôte
  l'emporte, puis le sous-dossier, puis son parent ; l'hôte qui sert de rebond
  est laissé de côté. Avash écrit ces réglages dans un bloc de `~/.ssh/config`,
  que `ssh` suit aussi, et en refait la ligne `Host` à chaque changement ; vos
  autres lignes y restent. Après une retouche de `#Folder:` à la main, elle se
  met à jour au prochain changement fait dans Avash.
- **Protéger la production** : un dossier nommé « prod » ou « production » est
  protégé d'office ; « Protéger » et « Ne plus protéger », dans le menu d'un
  dossier, en décident autrement, sous-dossiers compris. Ses sessions portent
  un cadre rouge et le mot « protégé ». Coller plusieurs lignes y nomme le
  serveur visé ; un snippet s'y confirme s'il a plusieurs lignes ou s'exécute
  sur plusieurs sessions à la fois.
- **Santé des hôtes** : une sonde TCP par hôte, à la demande ou au démarrage,
  voyant sur chaque ligne.
- **Enregistrement asciicast** d'une session (format asciicast v2, menu du
  terminal « Enregistrer la session (asciinema) »), rejouable avec `asciinema play` ; la
  sortie, jamais les frappes. À ne pas confondre avec le journal des sessions
  ci-dessous, chiffré et coupé par défaut.
- **Journal des commandes** passées en SSH, lu dans les journaux de session
  (et dans le journal des commandes en clair, un fichier par jour, facultatif
  et coupé par défaut) : la ligne
  telle qu'elle était à l'écran quand elle est partie, donc jamais un mot de
  passe tapé à une invite ; secrets écrits dans une commande masqués,
  recherche, export, conservation réglable (90 jours par défaut ; la
  raccourcir efface les jours plus anciens, après confirmation). Les
  marqueurs OSC 133 du shell distant, quand il les envoie, ajoutent le code
  de retour.
- **Journal des sessions**, coupé par défaut (case « Enregistrer les
  sessions SSH et série » des Réglages) : activé, chaque session
  SSH et série est enregistrée sur votre ordinateur, sorties, frappes (sans
  les mots de passe repérés à la frappe, qui ne sont pas écrits),
  commandes et codes de retour, dans un fichier **chiffré** (AES-256-GCM) et
  chaîné, dont la clé vit dans le trousseau du système. « Vérifier
  l'intégrité » dit de chaque session si elle est intacte, tronquée ou
  altérée ; un voyant sur chaque onglet dit s'il est enregistré. Il se coupe
  pour toutes les sessions (Réglages) ou pour un hôte (son menu) ; le
  reprendre se confirme dans une boîte du système, et le changement vaut pour
  les sessions ouvertes ensuite. La clé
  s'exporte et s'importe sous phrase de passe, la conservation se règle (30
  jours par défaut ; la raccourcir se confirme), et une session s'exporte en asciicast, les frappes
  seulement dans une archive zip chiffrée. Ce qu'il garde et ce qu'il
  garantit est dans [SECURITY.md](../SECURITY.md).
- **Générer un document** de session à partir du journal des sessions, sans
  IA et sans rien envoyer hors de votre ordinateur : choisissez une période et ses
  sessions, Avash écrit en Markdown une **procédure** (à refaire plus tard,
  ou réutilisable sur une autre machine, noms et adresses remplacés par des
  marques), un **compte rendu** relu élément par élément avant d'être écrit,
  et un **audit** complet qui ne sort que dans une archive zip chiffrée. Un
  repère posé par `Ctrl+Maj+M` ouvre une étape. La procédure garde **tout**,
  dans l'ordre : sorties entières et fautes de frappe. Les **secrets**, jetons
  des commandes et secrets des sorties, n'y figurent que si vous cochez
  « Inclure les mots de passe » (décoché par défaut, confirmé à chaque
  génération). Un mot de passe tapé à une invite n'est plus
  écrit dans le journal : les documents disent seulement qu'une saisie a été
  retirée (les sessions enregistrées par une version antérieure le gardent,
  et la procédure le montre alors). Le repérage préfère retirer trop que pas
  assez : une frappe que l'écran ne renvoie pas est retirée comme un mot de
  passe, même quand ce n'en est pas un (ce que vous tapez dans vim ou
  `less`, une commande tapée avant que la bannière de connexion ne soit
  affichée, une console série sans écho, la souris dans tmux). Ces frappes
  ne sont plus dans le journal ; ce que l'écran a affiché y reste. Le compte rendu,
  lui, est nettoyé (fautes reprises, doublons, consultation), tronqué, et
  ses mots de passe tapés et secrets affichés sont toujours masqués par des
  heuristiques, qui ont leurs limites (écrites dans
  [SECURITY.md](../SECURITY.md)) : il se relit avant d'être écrit.
  « Nettoyer », « Sorties complètes » et « Couleurs » se choisissent par
  document : avec les couleurs (procédure par défaut), une sortie colorée
  sort en bloc HTML `<pre>` à styles en ligne, que la plupart des éditeurs
  Markdown affichent en couleur et que GitHub montre sans (il retire les
  styles). Une application plein écran (vim, less, top) est résumée, pas
  reproduite. Commandes vérifiées sous bash, zsh, fish, tmux, PowerShell et
  cmd.exe. Le **bandeau du document** (section « En-tête ») est un texte libre
  facultatif en tête du document, par exemple « Brouillon » ou « Version 2 ».
- **Accessible** : navigation complète au clavier, contrastes vérifiés par
  `axe-core` sur les deux thèmes.
- **Une fin de session expliquée** : la date, l'heure et la raison s'écrivent
  dans le terminal. « Terminée » pour un shell quitté, « coupée » quand la
  connexion est tombée ; `Entrée` reconnecte dans le même onglet.
- **Les onglets de la dernière fois** : au lancement, l'accueil propose de
  rouvrir ce qui était ouvert, connexions directes comprises (hôte, port et
  utilisateur, jamais le mot de passe, redemandé à la réouverture) ; proposé,
  jamais imposé.
- **Signaler un problème** : Réglages › « Signaler un problème… » prépare un
  rapport de versions et de nombres, sans nom de serveur, de compte ni de fichier.
  Racontez ce qui s'est passé, relisez, copiez : c'est vous qui le collez sur la
  page publique, Avash n'envoie rien.
- **Un diagnostic à joindre à un ticket** : « Exporter un diagnostic… » dans
  la palette écrit versions, système, configuration en nombre et dernières
  lignes des journaux (application, bureaux distants) ; jamais un mot de
  passe, ni un alias ou une adresse recopiés de `~/.ssh/config`. Les lignes de
  journal peuvent citer l'adresse d'un serveur : relisez avant de publier.

## Sécurité en pratique

- Mots de passe **uniquement dans le trousseau du système**, jamais en clair sur
  le disque (hors une procédure générée avec « Inclure les mots de passe », case
  décochée par défaut, à cocher pour qu'une procédure se rejoue telle quelle, et
  confirmée à chaque génération) ni transmis à l'interface : le cœur en Rust les lit au moment de
  connecter, et le mot de passe RDP part par l'entrée standard du processus RDP,
  invisible dans la liste des processus.
- Clés d'hôte SSH vérifiées (TOFU), connexion refusée si la clé change, **y
  compris quand seul l'algorithme diffère**. `~/.ssh/known_hosts` se lit comme
  `ssh` le lit : lignes hachées, motifs (`*.exemple.fr`), casse indifférente,
  marqueurs `@revoked` et `@cert-authority`, et fichier commun
  `/etc/ssh/ssh_known_hosts`. Un hôte derrière un `ProxyCommand` est refusé
  plutôt que joint en direct. Accepter la nouvelle clé se décide dans une boîte
  du système, qui en montre l'empreinte ; une autre, présentée ensuite, est
  refusée. Les autres décisions qui exposent
  un secret (reprendre un mot de passe mémorisé quand l'adresse d'une fiche
  change, prêter l'agent SSH pour une copie directe) se prennent aussi dans
  une boîte du système. Une copie directe ne vise que la machine de l'onglet
  choisi, reconnue à sa clé d'hôte : elle demande OpenSSH 8.5 ou suivant sur l'hôte
  source, qui doit joindre lui-même la cible ; la copie par le poste, elle, marche
  toujours. Même règle pour le serveur RDP,
  **avant** que CredSSP ne transmette le moindre identifiant. NLA est exigé :
  le repli vers TLS seul n'est proposé qu'après l'échec de NLA et n'a lieu que
  sur votre accord explicite, retenu pour ce bureau s'il est enregistré (pour
  la session en cours seulement en connexion directe). Un serveur qui ne parle que l'ancienne sécurité
  RDP (RC4, sans TLS : typiquement un xrdp qui ne peut pas lire sa clé
  privée) est refusé par défaut ; Avash peut s'y connecter sur votre accord,
  en disant ce que cela coûte, et marque l'onglet « RC4 ». Même règle encore pour un serveur VNC sous
  VeNCrypt : certificat épinglé au premier contact, refusé s'il change. Un
  serveur VNC qui ne chiffre rien (sans VeNCrypt avec certificat) est refusé
  par défaut : Avash ne s'y connecte que sur votre accord, après avoir dit que
  l'image, les frappes et le presse-papiers circuleront en clair, et marque
  l'onglet « CLAIR » tant que la session dure. L'accord se retient pour un
  bureau enregistré et se retire dans sa fiche. Par un tunnel SSH vers
  `127.0.0.1`, la voie recommandée, rien n'est demandé.
- **Ce qui a été négocié se lit à l'écran.** La barre d'état d'une session SSH
  affiche l'algorithme et l'empreinte SHA-256 de la clé du serveur, l'échange
  de clés, le chiffrement, le code d'intégrité et la méthode d'authentification
  relevés pendant la poignée de main. Un **premier contact**, où la clé vient
  d'être apprise sans que personne l'ait comparée à une référence, y est
  signalé en orange.
- Presse-papiers partagé avec les bureaux distants seulement si vous le voulez,
  dans les deux sens, révocable à tout moment. Un dossier partagé comme lecteur
  RDP ne donne que ce dossier : chaque chemin demandé par le serveur est ramené
  sous sa racine avant toute ouverture.
- Écritures atomiques de `~/.ssh/config`, `known_hosts` et des fichiers de
  configuration ; rien d'illimité ne vient du réseau (résolution, surfaces,
  images, sortie de commande, presse-papiers, tous plafonnés).
- Le journal des sessions n'écrit **rien en clair** de lui-même : sorties et
  frappes sont chiffrées et chaînées ; seul l'export asciicast sans les
  frappes, que vous demandez et qui vous prévient, sort en clair. Une session
  modifiée, raccourcie ou supprimée se lit « altérée », avec des limites
  écrites : avec le trousseau, ce qui suit la dernière tête rangée peut
  disparaître sans alerte ; sous phrase de passe ou clé éphémère, il n'y a
  aucune ancre hors du disque, et la fin du dernier lancement peut disparaître
  sans alerte ; et qui détient aussi la clé peut tout réécrire
  ([SECURITY.md](../SECURITY.md)).
- Aucune télémétrie. En dehors de vos connexions, seule la vérification de
  mise à jour contacte GitHub : quand vous la demandez (pastille de version
  ou Réglages), et à chaque lancement tant qu'une mise à jour reportée au
  prochain lancement attend (Windows).
- **Chaîne d'approvisionnement tenue** : aucune alerte de dépendance ne reste
  ouverte sans justification écrite, les actions de la chaîne d'intégration
  sont épinglées sur leur commit, et chaque binaire publié porte une
  attestation de provenance vérifiable.

Le modèle complet, ce qu'il couvre et ce qu'il ne couvre pas :
[SECURITY.md](../SECURITY.md).

## Face aux autres outils

| | Avash | [PuTTY](https://www.chiark.greenend.org.uk/~sgtatham/putty/) | [MobaXterm](https://mobaxterm.mobatek.net/) | [Remmina](https://remmina.org/) | [Termius](https://termius.com/) |
|---|:-:|:-:|:-:|:-:|:-:|
| SSH, RDP, VNC et SFTP dans la même fenêtre | ✓ | SSH | ✓ | ✓ | SSH, SFTP |
| Lit et écrit `~/.ssh/config` | ✓ | – | – | – | import |
| Linux, Windows, macOS | ✓ | Windows, Unix | Windows | Linux | ✓ |
| Sans Electron | ✓ | ✓ | ✓ | ✓ | – |
| Clé d'hôte RDP vérifiée avant les identifiants | ✓ | sans objet | non documenté | ✓ | sans objet |
| Mots de passe dans le trousseau du système | ✓ | – | coffre chiffré propre | ✓ | coffre chiffré, synchronisé par compte |
| Licence ou modèle | AGPL-3.0 | MIT | propriétaire, édition gratuite et payante | GPL-2.0 | propriétaire, gratuit et abonnement |

D'après la documentation publique de chaque outil ; ces outils évoluent, et
leur documentation fait foi. Une case fausse se signale par un ticket.
