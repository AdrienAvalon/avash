# Architecture technique d'Avash

Avash est un gestionnaire de connexions SSH, RDP, VNC et port série construit avec **Tauri 2**
(coquille native Rust) et un front **TypeScript**. Ce document décrit
l'organisation du code et les choix techniques notables.

## Vue d'ensemble

Trois composants : un cœur SSH réutilisable (`crates/avash`), l'application
Tauri (`crates/avash-ui`), et un processus de bureau distant séparé
(`rdp-sidecar` : IronRDP pour le RDP, vnc-rs pour le VNC) qui parle à
l'interface par WebSocket binaire local. Sept paquets IronRDP et
`vnc-rs` sont **vendorisés** : des copies locales des paquets amont, placées dans
`rdp-sidecar/vendor/` et compilées à leur place, qui portent des correctifs
ciblés, documentés dans
[rdp-sidecar/vendor/README.md](../rdp-sidecar/vendor/README.md).

```mermaid
flowchart LR
    subgraph app["Application (Tauri 2)"]
        front["Front TypeScript<br/>xterm.js, canvas RDP"]
        ui["avash-ui (Rust)<br/>commandes, trousseau"]
        coeur["avash (Rust)<br/>~/.ssh/config, russh, SFTP, tunnels"]
        front <-->|IPC Tauri| ui
        ui --> coeur
    end
    sidecar["avash-rdp (Rust)<br/>IronRDP, vnc-rs, codecs, magnétoscope"]
    front <-->|WebSocket binaire local| sidecar
    coeur -->|SSH, SFTP| ssh[("Serveurs SSH")]
    sidecar -->|RDP, TLS, NLA| rdp[("Windows, xrdp,<br/>GNOME Remote Desktop")]
    sidecar -->|VNC| vnc[("Serveurs VNC")]
```

L'application lance le processus de bureau distant et lui passe le mot de
passe par son entrée standard ; le front s'y connecte ensuite sur
`127.0.0.1`, avec un jeton.

## L'espace de travail Cargo

Le fichier `Cargo.toml` à la racine définit un espace de travail de trois crates, et en
**exclut explicitement** le sidecar RDP :

- **`crates/avash`** : le **cœur SSH réutilisable**. Il ne dépend pas de Tauri
  et regroupe toute la logique applicative :
  - `lib.rs` : parseur et sérialiseur de `~/.ssh/config` (avec `Include`),
    validation des champs contre l'injection, et `ecrire_atomiquement`, le
    seul chemin d'écriture des fichiers de configuration ;
  - `ssh.rs` : connexion et authentification (russh), vérification TOFU des
    clés d'hôte, redirections de ports ;
  - `known_hosts.rs` : lecture de `known_hosts` selon les règles d'OpenSSH
    (casse, motifs, lignes hachées, marqueurs `@revoked` et
    `@cert-authority`), que russh n'applique pas ;
  - `sftp.rs` : client SFTP : téléchargement **en bandes parallèles**, envoi
    séquentiel pipeliné (les bandes montantes perdent en réseau local),
    dossiers entiers, partiel `.avash-part` exclusif et réservé, promu sans
    remplacer, reprise par carte (`.avash-part.reprise` : bandes complètes,
    serveur et chemin distant ; carte d'envoi : dernier point de contrôle
    vidé, rangée dans les données locales d'Avash, `reprises-envoi/`, sous une
    empreinte du serveur et des deux chemins, jamais dans l'arbre envoyé,
    retirée par l'envoi suivant après trente jours sans écriture ;
    marqueur `.avash-part` à côté d'un dossier en cours, qui fait aussi foi
    pour ses partiels sans carte), règle de noms
    du disque qui reçoit (`RegleDisque` : NTFS, APFS, sensible à la casse,
    relais), annulation coopérative, relais d'un serveur à un autre sans
    écrire sur la machine locale ;
  - `tunnel.rs` : tunnels SSH ;
  - `snippet.rs` : snippets ;
  - `journal_commandes.rs` : journal des commandes passées en SSH : masquage
    des secrets écrits dans une commande, un fichier JSON Lines par jour en
    0600, codes de retour rattachés, purge, export en texte ;
  - `journal/` : **journal de session** : `format.rs` (fichiers `.avj` : en-tête, lots AES-256-GCM chaînés
    par SHA-256, écrivain qui ne fait aucune entrée-sortie dans `noter` et
    reprend un lot interrompu, relecture intacte, tronquée ou altérée),
    `cles.rs` (jeu de clés maîtresses : trousseau, `keys.avk` sous phrase de
    passe Argon2id, clé éphémère, export, import, renouvellement), `index.rs`
    (index scellé, un par lancement, tête rangée dans le trousseau, verrou
    d'instance, vérification), `purge.rs`, `reglages.rs` (`journal.yaml`),
    `secrets_terminal.rs` (repérage des mots de passe tapés sans écho, machine
    à états pure), `retenue.rs` (les frappes retenues en mémoire jusqu'au
    verdict du repérage : une saisie secrète est retirée avant l'écriture ;
    rassemblement à la relecture ; ces sessions portent la version 2 du format,
    les index restent en version 1), `export_asciicast.rs` (`.cast`, et zip AES-256 quand les
    frappes y sont) ;
  - `journal/doc/` : **documents tirés du journal** : la chaîne
    `lecture` → `modele` → `nettoyage` → `masquage` → `anonymisation` →
    `bandeau` → `rendu` → `sortie`, détaillée plus bas, et `commandes.rs`
    (les commandes des sessions pour la fenêtre du journal des commandes) ;
  - `annulation.rs` : contenu des fichiers d'hôtes avant et après une
    opération, pour la défaire ou la faire passer entière, et le verrou que
    prend toute lecture suivie d'une réécriture ;
  - `inclus.rs` : fichiers que désigne un `Include`, trouvés comme par `glob(3)` ;
  - `citations.rs` : qui cite un hôte (rebonds, négations, tunnels), pour suivre
    un renommage et prévenir avant une suppression ;
  - `avis.rs` : ce qu'une écriture réussie laisse à dire, des faits que
    `web/avis.ts` met en phrases ;
  - `folders.rs` : arborescence de dossiers (annotations `#Folder:`) ;
  - `reglages_dossier.rs` : réglages SSH d'un dossier, dans un bloc de
    `~/.ssh/config` dérivé des `#Folder:`. Toute réécriture du fichier retire
    ces blocs, puis les repose à jour, en une écriture atomique ;
  - `secrets.rs` : stockage des mots de passe dans le trousseau (`keyring`),
    et sa sonde pour le diagnostic ;
  - `rdphost.rs` : hôtes RDP enregistrés ;
  - `serie.rs` : port série (`serialport`, sans libudev) : deux fils
    bloquants, un par sens, qui parlent au reste par les canaux d'une session
    SSH ; le chemin doit mener sous `/dev` (ou être un `COMn`) ;
  - `terminal_local.rs` : terminal local : la liste des shells du poste
    (`$SHELL` et `/etc/shells` ; sous Windows, PowerShell, `cmd`, Git Bash et
    les distributions WSL, depuis le répertoire système), l'ouverture de celui
    dont la page rend l'identifiant, l'environnement qu'il reçoit, et quatre
    fils (lecture, écriture, taille, attente de la fin) qui parlent au reste
    par les canaux d'une session SSH ;
  - `keys.rs`, `osinfo.rs`, `testutil.rs` : utilitaires.

- **`crates/avash-pty`** : le **pseudo-terminal** du terminal local, sans autre
  dépendance que `rustix` (Unix) et `windows-sys` (Windows) : un programme
  désigné par son chemin absolu, lancé chef de session sur un pseudo-terminal
  POSIX ou dans une pseudo-console Windows (`ConPTY`), avec sa taille, sa
  lecture, son écriture et sa fin (raccrochage du groupe, puis arrêt forcé).
  Le programme n'hérite d'aucun descripteur de l'application.

- **`crates/avash-ui`** : l'**application Tauri**. Elle expose le cœur au front
  via des commandes Tauri :
  - `commands/` : les commandes Tauri, un fichier par domaine : `sessions`
    (magasin, cible, connexion, relais, PTY), `sftp`, `tunnels`, `snippets`,
    `enregistrement`, `journal` (noter, relire, purger, exporter le journal
    des commandes, dont la fenêtre lit aussi les journaux de session),
    `journal_doc` (« Générer un document » : sessions d'une période, aperçu de
    relecture, génération), `cles`, `secrets`, `dossiers`, `gestion` (supprimer ou ranger un lot
    d'hôtes, régler un dossier, annuler), `import`, `sante`,
    `serie` (une session série est une session du magasin comme les autres,
    sans SFTP ni commande à distance), `terminal_local` (la liste des shells,
    l'accord demandé dans une boîte native une fois par lancement, sans lequel
    rien ne s'ouvre, et l'ouverture de l'un d'eux, session du magasin elle
    aussi, sans SFTP, sans commande à distance et sans journal), `onglets` (la mémoire de ce qui était
    ouvert, `onglets.json` : alias, bureaux, et connexions directes par hôte,
    port et utilisateur seulement), `diagnostic` (le texte exporté pour un rapport de défaut, et le rapport public, sans texte libre) ;
    `mod.rs` réexporte tout, si bien que `commands::x` reste le chemin de chaque
    commande ;
  - `journal_session.rs` : le journal de session des onglets : l'état
    applicatif (jeu de clés, index, écrivains vivants), le fil
    `journal-sessions` et les points de capture, détaillés plus bas ; ses
    commandes (`journal_reglages`, `journal_enregistrement`,
    `journal_cle_exporter`, `journal_verifier`, `journal_exporter_asciicast`…)
    sont dans `commands/journal_session.rs` ;
  - `rdp.rs` : lancement et supervision du sidecar RDP ;
  - `main.rs` / `lib.rs` : point d'entrée et enregistrement des plugins Tauri
    (`dialog`, `updater`, `process`, `clipboard-manager`).

- **`rdp-sidecar`** (`avash-rdp`) : le **client RDP**, dans un projet Cargo
  **séparé, hors de l'espace de travail**, parce qu'IronRDP
  épingle des versions **pré-publication** de `curve25519-dalek` /
  `ed25519-dalek` qui sont **incompatibles** avec celles exigées par `russh`
  (utilisé par le cœur SSH) : les deux ne peuvent pas cohabiter dans le même
  arbre de dépendances, et chaque binaire résout donc les siennes. C'est le sens du
  `exclude = ["rdp-sidecar", "shell", "test-rdp-server", "test-vnc-server", "fuzz"]`
  dans le `Cargo.toml` racine.

  Le même processus sert aussi les bureaux **VNC** (`--vnc`, `src/vnc.rs`) :
  client `vnc-rs` (copie vendorisée dans `vendor/`, voir son README), même canal
  local, même protocole avec l'interface, même image et même cadencement sur
  accusé de réception que le RDP. Changent le dialogue avec le serveur, le
  clavier, en keysyms (message `14`), et le presse-papiers : le texte local
  (`8`) est mémorisé et ne part qu'au collage explicite (`22`). `5` et `10`
  sont ignorés, faute d'équivalent RFB. Quand le serveur offre VeNCrypt,
  le client vendorisé rend le flux à `src/vnc_tls.rs`, qui monte TLS (le même
  rustls que le RDP) et épingle le certificat sous `vnc:<hôte>:<port>` dans
  le fichier des empreintes, avant l'authentification. Sans VeNCrypt avec
  certificat, la session serait en clair : hors de la boucle locale, le
  processus la refuse (`[AVASH_VNC_CLAIR]`) tant que le natif ne lui passe pas
  `--vnc-clair`, accord donné dans une boîte native
  (`crates/avash-ui/src/vnc_clair.rs`), puis l'annonce à l'interface (message
  `26`) et au natif (ligne `VNC_CLAIR` de la sortie standard). Un serveur qui
  n'offre sous VeNCrypt que du TLS anonyme, à côté d'un type RFB classique,
  est rejoint sans VeNCrypt par une seconde connexion, soumise au même accord.
  Un serveur déjà épinglé sous TLS n'est jamais rétrogradé.

Au moment de la release, le sidecar est compilé puis embarqué dans l'AppImage
via le mécanisme `externalBin` de Tauri, à côté de l'exécutable principal.

- **`shell`** (`avash-shell`) : un **shell Unix incorporé**, dans un projet
  Cargo séparé lui aussi, pour que ses dépendances restent hors du verrou de
  l'application. Un seul binaire réunit le shell `brush`, compatible bash, et
  les commandes Unix courantes : celles d'uutils, choisies une à une dans
  `shell/Cargo.toml`, plus `grep`, `sed`, `find`, `xargs` et `clear`
  (`src/commandes.rs`). Sous Windows, `find` écrit ses chemins avec `/` sur sa sortie
  (pas dans un fichier de `-fprint`, ni dans les arguments de `-exec`) :
  `xargs` et `read` retireraient les `\`. Chaque commande s'exécute dans un nouveau processus
  du même binaire : tubes, redirections et codes de sortie sont ceux d'un
  programme ordinaire. Toutes entrent par un même contrôle, qui refuse des
  messages posés sur le disque, ceux de la commande comme ceux qu'uucore
  partage entre toutes (`uucore`) ; `xargs`, `find -exec` et `env` y reçoivent de
  quoi lancer les autres commandes du binaire (`src/relais.rs`), et le shell
  retire de `PATH` ce qui désigne le dossier courant (`src/main.rs`). Ce n'est pas un Linux : ni gestionnaire de paquets ni
  programmes Linux, les chemins et les programmes restent ceux du poste. Tout
  est en Rust, sauf le moteur d'expressions rationnelles Oniguruma (C), que
  `grep` et `find` emploient. Le crate a son verrou, sa politique de licences
  et d'avis (`shell/deny.toml`, `shell/.cargo/audit.toml`) et ses tests, qui
  lancent le binaire sur de vrais scripts sous Linux, macOS et Windows.
  Seuls les paquets Windows le livrent, à côté de l'application
  (`crates/avash-ui/tauri.windows.conf.json`) ; le terminal local le propose
  alors sous le nom « Shell Avash » (`crates/avash/src/terminal_local.rs`),
  sans fichier de démarrage ni historique sur le disque.

## Le front

Le front vit dans `web/` (paquet `avash-web`, `type: module`) :

- **`main.ts`** : le cœur de l'application : arbre des hôtes, onglets,
  sessions de terminal (xterm.js), palette, et l'amorçage en toute fin, une
  fois les autres modules importés ;
- **un module par domaine**, chacun important ce qu'il utilise des autres :
  `etat.ts` (l'état partagé : hôtes, sessions, bureaux RDP, réglages ; les
  thèmes du terminal et l'accès au DOM), `theme.ts`, `sftp.ts` (panneau,
  transferts, glisser-déposer), `rdp.ts` (sessions sur canvas et WebSocket,
  entrées, presse-papiers, bureaux enregistrés), `tunnels.ts`, `snippets.ts`,
  `dialogues.ts` (saisie, confirmation, mot de passe, piège de focus),
  `notifications.ts`, `connexion-directe.ts`, `cles.ts`, `menu-hote.ts`,
  `dossiers.ts`, `selection.ts` (hôtes choisis, sans DOM), `gestion-hotes.ts`
  (supprimer, ranger, annuler), `reglages-dossier.ts`, `table-hotes.ts` (recherche, filtres et tri du
  tableau, sans DOM), `ecran-hotes.ts` (son affichage et son clavier),
  `usages.ts` (date de dernière session de chaque hôte), `epingles.ts`,
  `vues.ts` (recherches gardées dans la colonne de gauche),
  `fin-session.ts` (heure et raison d'une fin de session),
  `chemin.ts` (du poste à la cible, avec le verdict de chaque clé),
  `touches.ts` (barre du bas), `teinte-dossier.ts`, `protection.ts` et
  `cadre-protege.ts` (dossiers protégés), `raccourcis.ts`,
  `terminal-outils.ts` (zoom, recherche, menu clic droit), `verrous.ts`, `titre.ts`, `maj.ts`, `panneaux.ts`, `import.ts`
  (import PuTTY et MobaXterm), `enregistrements.ts` (liste des enregistrements
  asciicast), `journal-capteur.ts` (relève la ligne de commande à l'écran quand
  elle part, ou par les marqueurs OSC 133 ; jamais les frappes) et
  `journal-commandes.ts` (capteur de chaque onglet, repère, fenêtre du
  journal), `journal-doc.ts` (fenêtre « Générer un document », écran de
  relecture du compte rendu, repère posé par `Ctrl+Maj+M`), `i18n.ts` (dictionnaires français et anglais, `t()` qui
  échappe ses valeurs pour le HTML et `tTexte()` qui les rend brutes pour
  `textContent` et le terminal, application à la page), `messages-coeur.ts`
  (messages français du cœur traduits à l'affichage, par motifs, sans toucher aux
  noms ni aux textes de serveur ; dictionnaire `messages-coeur-en.ts`), `collage.ts` (décision de collage sûr, testée sans terminal),
  `vue-partagee.ts` (le seul endroit qui décide ce que la zone centrale
  montre : l'onglet actif, ou deux volets), `onglets-memoire.ts` (pur : ce
  qui vaut la peine d'être retenu) et `onglets-restauration.ts` (la mémoire
  écrite à chaque changement, la proposition de l'accueil).
  Aucune variable n'est mutée d'un module à l'autre : ce qui change de main vit
  dans l'objet `state` de `etat.ts` ;
- **`filters.ts`** : la logique **pure et testable** extraite du reste : arbre
  des hôtes, correspondance de recherche, scancodes clavier, mappage souris
  RDP (letterbox), lecture des verrous clavier. Couverte par `filters.test.ts` ;
- **`prefs.ts`** : les réglages retenus d'un lancement à l'autre, isolés du
  module d'entrée pour être testés unitairement, parce qu'ils décident de ce
  qui sort de la machine ;
- **`index.html`**, `icons.ts` : interface et icônes. La structure et l'habillage
  « Encre » y vivent ; **`console.css`** porte l'habillage « Console », sous
  `data-look="console"` sur `<html>`, et ne change que l'apparence.

Des composants tiers embarqués (recensés dans `THIRD_PARTY_NOTICES.md`)
tournent dans un worker isolé : JavaScript pur, sans WebAssembly, sous la
politique de contenu de la page (`script-src 'self'`, `connect-src` limité à
l'application), sans pont vers le cœur (`invoke` n'existe pas dans un worker)
ni accès aux fichiers (disque en mémoire) ; la page leur passe leurs données
et peint les pixels qu'ils rendent.

Le terminal repose sur **xterm.js** et ses add-ons (`fit`, `search`,
`serialize` pour l'export asciicast, `web-links`, `webgl`). Le front est bâti par **Vite 8** et vérifié par ESLint
typé et `tsc`. Le binaire release embarque `web/dist` : après toute
modification du front, il faut recompiler `avash-ui`.

Deux comportements de WebKitGTK/WRY dictent des choix :

- `window.confirm()` ne bloque pas (renvoie une `Promise` toujours vraie) et
  `window.prompt()` renvoie `null`. Avash utilise donc des dialogues maison
  (`askConfirm()` / `askText()`), et `scripts/guard.sh` interdit les dialogues
  natifs ;
- un canvas caché peut perdre son contenu (backing-store) : au retour sur un
  onglet RDP, le front redemande une image complète au sidecar.

## Protocole WebSocket binaire (application <-> sidecar RDP)

Le sidecar `avash-rdp` écoute sur `127.0.0.1:<port éphémère>`, authentifié par
un jeton aléatoire de 128 bits. Il l'annonce sur sa sortie standard sous la forme
`<port> <jeton>` ; l'application lit ces valeurs (voir
`crates/avash-ui/src/rdp.rs`) et ouvre le WebSocket. La **première trame**
envoyée par le front est le jeton.

Le sidecar **boucle** sur les connexions entrantes et rejette celles qui ne
présentent pas le bon jeton, avec un délai de garde par tentative : le port
est ouvert avant que l'interface n'en soit avertie, et un processus local ou
une page web (les WebSocket ne sont pas soumises à la politique d'origine pour
*établir* la connexion) ne doit pas pouvoir faire tomber une session déjà
authentifiée.

Ensuite, tout transite en **binaire** (`ArrayBuffer` natif, ni base64 ni
JSON), le premier octet étant le code de message. Les définitions de référence
sont `input_ops` dans `rdp-sidecar/src/entrees.rs`, `frame_msg` dans
`rdp-sidecar/src/trames.rs`, l'en-tête de
`rdp-sidecar/src/main.rs` et `decoderTrame` dans `web/trames-bureau.ts`.

### Application → sidecar

Entiers en little-endian.

| Code | Message      | Charge utile |
|------|--------------|--------------|
| `1`  | Souris (déplacement) | `x:u16`, `y:u16` |
| `2`  | Souris (bouton) | `bouton:u8`, `pressé:u8`, `x:u16`, `y:u16` |
| `3`  | Molette      | `delta:i16` (+ remplissage) |
| `4`  | Clavier      | `scancode:u16`, `pressé:u8` |
| `5`  | Redimensionner | `largeur:u16`, `hauteur:u16` |
| `6`  | ACK de rendu | nombre d'images peintes depuis l'ouverture (u32 LE), cadencement adaptatif |
| `8`  | Presse-papiers (local → distant) | texte UTF-8 |
| `9`  | Redemander l'image complète | (aucune) |
| `10` | État des verrous clavier | `bits:u8` (Verr. num / maj / défil.) |
| `11` | Onglet visible ou en pause | `pause:u8` |
| `12` | Partage du presse-papiers autorisé | `autorise:u8` |
| `14` | Clavier VNC | `keysym:u32`, `pressé:u8` (VNC seulement ; le RDP garde le `4`) |
| `16` | Recevoir les fichiers copiés sur le distant | signal de départ, contenu ignoré : refusé sans l'accord natif du lot (voir plus bas) |
| `19` | Offrir des fichiers locaux au distant | JSON `[chemins absolus]` (fichiers ou dossiers) |
| `22` | Coller (VNC seulement) | (aucune) : pousse au serveur le presse-papiers mémorisé par `8` |

### Sidecar → application

| Code | Message      | Charge utile |
|------|--------------|--------------|
| `1`  | Connecté / nouvelle taille | `largeur:u16`, `hauteur:u16` |
| `2`  | Rectangle d'écran (FRAME) | `x:u16`, `y:u16`, `w:u16`, `h:u16`, puis pixels RGBA |
| `3`  | Erreur       | message UTF-8, **réservé**, voir ci-dessous |
| `7`  | Statistiques | `fps:u16`, `débit:u32` (Kio/s), `latence:u16` (ms) |
| `8`  | Presse-papiers (distant → local) | texte UTF-8 |
| `13` | Écran, plusieurs rectangles | `n:u8`, puis `n` fois (`x:u16`, `y:u16`, `w:u16`, `h:u16`, pixels RGBA) |
| `14` | Presse-papiers distant vidé | (aucune) |
| `15` | Fichiers copiés sur le distant | JSON `{ octets, fichiers: [{ chemin, taille, dossier }] }` : la liste seulement, jamais le contenu |
| `17` | Progression d'une réception | JSON `{ fichier, fait, total, termines, nombre }` |
| `18` | Bilan d'une réception ou d'une offre | JSON `{ sens: "reception" \| "offre", dossier?, fichiers, octets, erreurs: [] }` |
| `20` | Bloc de son | `format:u8`, `ts:u32`, `cadence:u32`, `canaux:u8`, `bits:u8`, puis PCM 16 bits entrelacé (un mégaoctet au plus) |
| `21` | Volume demandé par le serveur | `gauche:u16`, `droit:u16` |
| `23` | Reprise | (aucune) : un tour de redirection ou de reprise avec le canal graphique commence après un premier `1` ; l'onglet repasse en « connexion » jusqu'au `1` suivant |
| `24` | Sécurité RDP standard | (aucune) : la session est chiffrée en RC4, serveur non authentifié |
| `25` | Fin voulue par l'utilisateur | (aucune) : fermeture de session ou déconnexion côté RDP (`ErrorInfo`), fin de flux propre côté VNC ; précède la fermeture, l'interface n'affiche alors aucune erreur |
| `26` | Session VNC non chiffrée | (aucune) : la session VNC ouverte est en clair et sort de la boucle locale ; suit le premier `1`, l'interface en marque l'onglet et la barre de sécurité |
| `27` | Copie distante trop longue | (aucune) : ce que le distant vient de copier dépasse 8 Mio de texte, ou 16 Mio sur le canal RDP ou dans un `ServerCutText` ; rien n'en est relayé, la session continue |
| `28` | Clavier sans équivalent | texte UTF-8 : la variante XKB du poste (`us(workman)`), absente de Windows ; le serveur a reçu la disposition de base (RDP seulement) |

Le son passe par le canal statique RDPSND ([MS-RDPEA]) : `rdp-sidecar/src/son.rs`
n'annonce qu'un format, du PCM 16 bits à 44,1 kHz en stéréo, reçoit les
blocs d'ondes et les relaie tels quels ; `web/audio.ts` les joue par WebAudio
bout à bout sur un curseur de temps, et applique le volume. Le processus ne
touche à aucun périphérique audio. `--sans-son` (réglage de la palette) retire
le canal de la négociation.

Le dossier partagé passe par le canal statique RDPDR ([MS-RDPEFS]) :
`--lecteur <dossier>` fait annoncer un lecteur « Avash » (périphérique
`Filesystem`, annoncé une fois l'utilisateur connecté), et le serveur pilote
tout par des requêtes d'entrée-sortie que `rdp-sidecar/src/disque.rs` sert
depuis un fil dédié (créer, lire, écrire, énumérer, informations de fichier et
de volume, disposition, renommage, verrous), en répondant par `completion_id`
hors de la boucle de session. Chaque chemin du serveur est ramené sous la
racine avant toute ouverture. MS-RDPEFS veut `rdpdr` annoncé avec `rdpsnd` :
le son coupé, un canal audio muet (aucun format, sans ALIVE) reste annoncé.

Les fichiers passent par le canal CLIPRDR ([MS-RDPECLIP] 2.2.5 : liste
`FileGroupDescriptorW`, flux `FileContentsRequest` / `Response`, verrous), porté
par IronRDP ; `rdp-sidecar/src/fichiers.rs` découpe une réception en morceaux
d'un mégaoctet (quatre en vol), écrit chaque réponse à sa position dans un
`.part` promu une fois complet, et parcourt les dossiers offerts pour servir
les octets que le distant demande.

Le consentement à une réception et son dossier ne viennent jamais de la page,
qui pourrait être compromise. Le processus annonce chaque lot
au natif sur sa sortie standard (`FICHIERS <json>` : numéro unique dans le
processus, empreinte SHA-256 de la liste, nombre, noms cachés, taille, vingt
premiers éléments). La commande `rdp_recevoir_fichiers` le montre dans une
boîte native ; sur « Recevoir », `rdp_reception.rs` crée
`<téléchargements>/Avash/<hôte>-<horodatage>` en 0700 (jamais le répertoire
personnel) et `rdp.rs` écrit `ACCORD <lot> <empreinte> <dossier>` sur l'entrée
standard du processus, qui ne reçoit que pour cet accord, une fois. Le
protocole complet (`AUTORISE`, `ACCORD`, `FICHIERS`) est en tête de
`rdp-sidecar/src/main.rs`. `rdp_ouvrir_dossier` n'ouvre que ces dossiers.

Le code `3` est géré par le front mais **n'est jamais émis** : un échec survenu
avant la connexion sort sur l'erreur standard du processus et remonte comme
message d'erreur d'ouverture ; un échec en cours de session ferme le WebSocket,
et l'interface relit les dernières lignes du processus (`rdp_diagnostic`) pour
les afficher dans le bandeau « Connexion RDP fermée ». Le code reste réservé.


Le code `13` évite l'**union englobante** des zones modifiées, où deux
poussières aux coins opposés donnent un rectangle plein écran. Mesuré sur le
fil contre xrdp, même parcours de souris, 20 secondes :

| | trames | rectangles | octets |
|---|---|---|---|
| union englobante | 6 | 6 | 8,39 Mo |
| fusion sélective | 9 | 20 | 4,36 Mo |

Moitié moins d'octets, et davantage de trames livrées.

La règle de fusion est arithmétique, pas heuristique : deux zones ne fusionnent
que si l'union coûte moins cher que les deux séparées, en-têtes compris. Le
nombre de rectangles est borné à huit ; au-delà, la paire qui gaspille le moins
fusionne, car une trame ne peut pas en porter un nombre illimité.

Un seul rectangle prend la forme `2` ; plusieurs empruntent `13`.
Dans les deux cas **une trame, un accusé de rendu** : le cadencement ci-dessous
reste exact.

Le code `6` (ACK de rendu) implémente un **cadencement adaptatif** : le front
dit combien d'images il a peintes depuis l'ouverture, et le sidecar n'en laisse
qu'un nombre borné sans accusé, ce qui évite d'inonder une machine plus lente que
le débit du serveur. Le compte de la page fait foi, si bien que rien ne dérive
après une reprise, un rafraîchissement ou un changement de taille. Une page qui se
tait reçoit encore une trame après 250 ms (`ACK_TIMEOUT`), puis de plus en plus
rarement. La latence du bandeau va de l'envoi à la peinture. Ce qui arrive entre-temps se fusionne et part
au premier accusé. En RDP, deux trames au plus sont en vol (`EN_VOL_MAX`) : une
grande image traverse trois processus à la suite (le sidecar, le réseau de la
webview, la page), et une seule en vol en laissait toujours deux à attendre. En
VNC, où chaque mise à jour se demande, une seule.

Le code `11` complète ce cadencement pour les onglets d'arrière-plan : un
onglet masqué accuse réception de chaque trame, et le sidecar pousserait sinon
des images entières (8 Mo en 1080p) vers un canvas invisible. En pause, il accumule le rectangle sale sans rien émettre ;
le `9` envoyé au retour au premier plan lève la pause, de sorte qu'un oubli côté
interface ne peut pas geler le flux.

Le code `12` transmet au sidecar le réglage de partage du presse-papiers, pour
qu'il ne réclame pas au serveur un contenu que l'interface n'a pas le droit
d'appliquer.

## Le journal de session

Quand l'enregistrement est activé, chaque session SSH et série s'écrit, chiffrée, dans
`<config>/avash/journal-sessions/` (garanties et limites : `SECURITY.md`,
« Le journal des sessions »).

**Points de capture.** Ils sont communs au SSH et à la console série, qui
partagent le relais :

| Événement | Où il est capté |
|---|---|
| `meta` | à l'ouverture, `open_on_target` (SSH) et `serie_open`, par `journal_session::ouvrir_journal` |
| `out` | `relayer_sortie`, au point où l'enregistreur asciicast reçoit la sortie, avant tout regroupement |
| `in_held`, `in_text` | `pty_write`, avant l'envoi dans le canal : `in_held` (heure, longueur, `paste`) prend la place des frappes dans l'ordre des événements, leur texte reste en mémoire (`journal::retenue`) jusqu'au verdict du détecteur, puis part dans un `in_text`, les saisies secrètes remplacées par des `*` ; la relecture rassemble les deux en un `in` (la forme des journaux écrits avant la retenue, qui portent `in` seul), toujours `paste: false` ; un snippet, envoyé par `snippet_send` sans passer par `pty_write`, y est noté `paste: true`. Un collage dans le terminal (raccourci, clic du milieu, menu) n'est **pas** marqué : `collerDansTerminal` le confie à `term.paste`, que xterm.js remet par le même `onData` que le clavier, et `pty_write` ne reçoit aucune marque qui l'en distingue ; il se lit donc comme des frappes (le détecteur de secrets le traite de même) |
| `secret` | le détecteur (`secrets_terminal`), nourri de chaque frappe et de chaque `out` ; ses verdicts peuvent venir d'un appel ultérieur. `removed` : la saisie a été retirée du texte retenu avant l'écriture ; `not_shown` : jugée texte en main, juste avant, elle n'a pas été affichée dans sa zone d'écho (`modele::saisie_montree`), parfois noté après coup dans un second `secret` de la même plage |
| `resize` | `pty_resize`, et la taille initiale à l'ouverture |
| `cmd`, `exit` | `web/journal-capteur.ts` (la ligne lue à l'écran, les marqueurs OSC 133), relayé par `web/journal-commandes.ts` vers `journal_session_cmd` et `journal_session_exit` |
| `marker` | `journal_repere` (`commands/journal_session.rs`), sur `Ctrl+Maj+M` capté par `web/journal-doc.ts` : le titre est rogné, sans caractère de contrôle, et va dans la file de l'onglet sans entrée-sortie |
| `note` | l'écrivain (« N events lost ») et l'application (« keystrokes not delivered ») |
| `end` | `journal_session::clore`, à la fermeture de l'onglet, à la déconnexion, au rechargement de la page et à l'arrêt (`journal_arreter`, appelé aussi avant une mise à jour) |

Les frappes et `out` sont découpés à 64 Kio avant d'être notés, et l'écrivain coupe
ses lots au-delà de 1 Mio de clair : un `cat` massif ou un long collage ne
fait jamais un lot géant.

**Fils et verrous.** L'enregistrement ne retarde jamais une frappe. Chaque
onglet a deux verrous : celui de l'onglet ne garde qu'une file d'événements
en clair et le détecteur, et `pty_write` ne prend jamais que lui ; celui du
disque tient l'écrivain. Le vidage, au rythme de l'émission vers le terminal
(au plus toutes les 8 ms), échange la file en O(1) sous le premier, puis
sérialise, chiffre et écrit sous le second. Un seul fil,
`journal-sessions`, possède l'index : il charge les clés (sans bloquer
l'ouverture d'une session plus de 3 s), purge (jamais une session qu'il
écrit encore ; puis les plus anciens index tournés devenus sans objet, notés
`index_purged` dans le courant, au moins 365 jours après leur rotation et
jamais celui que nomme la tête du trousseau), note ouvertures et clôtures, et scelle
toutes les 60 s chaque journal vivant qui a avancé depuis son dernier sceau,
la synchronisation (`sync_data`) se faisant par une copie du descripteur,
hors du verrou de l'onglet. Création de fichier (bornée à 3 s, après quoi la
session part sans journal et la création tardive est close dans l'index ;
avec l'attente des clés, une ouverture de session attend donc le journal
6 s au pire),
index, purge, vérification et clôture tournent hors des fils asynchrones.
La vérification et la purge relisent l'index fichier par fichier et n'en
gardent que le registre des sessions, jamais tous ses événements à la fois. Une seconde instance trouve
`journal.lock` pris et travaille sans journal ; sans trousseau ni phrase,
les sessions vont sous clé éphémère dans `journal-ephemere/`, sans index.

**Échecs.** Rien n'empêche une session de s'ouvrir : faute de journal,
l'onglet reçoit un `journal-etat` « alerte » (écouté par
`web/journal-session.ts` dès le chargement, puisque le premier état part
avant la réponse de l'ouverture), et une notification en dit la cause, une
fois par cause et par onglet ; sauf « journal arrêté » (`journal_arreter`
avant une mise à jour, fermeture d'Avash), qui touche tous les onglets à la
fois et que le voyant seul dit. Une écriture refusée passe l'onglet en
alerte, le vidage suivant reprend le lot interrompu là où il s'était arrêté,
et l'onglet revient à son état quand l'écriture reprend.

### Les documents

« Générer un document » (garanties et limites : `SECURITY.md`, « Les
documents tirés du journal ») passe par une chaîne de modules purs du cœur,
`crates/avash/src/journal/doc/`, tous en mémoire, rien de déchiffré n'étant
écrit sur le disque avant `sortie` :

| Module | Rôle |
|---|---|
| `lecture` | les sessions choisies sur l'index scellé **sans rien déchiffrer** (`index::relever` : ouverture, clôture notée, identifiant, taille), puis lues une par une, une fois chacune (`SessionAuJournal::lire` : la même relecture donne l'état et les événements) ; tronquées et altérées gardées avec leur état ; lecture annulable par une demande plus récente ; le répertoire est passé par l'appelant (`journal-sessions/` ou `journal-ephemere/`) |
| `modele` | les étapes d'une session (`cmd` et sa sortie, `exit`, `marker`), et les plages secrètes **recalculées** : le détecteur des secrets tapés est rejoué sur les `in` et `out` relus et ses plages unies aux `secret` écrits ; une étape dont la ligne touche une plage, ou qui montre le texte d'un secret, est marquée `retiree_secret`. Une saisie retirée du journal (`removed`) n'a plus de texte à chercher : dite `not_shown` par l'écriture, elle ne retire que sa ligne (et la commande notée juste après elle si ce n'est pas exactement une ligne tapée) ; sinon elle est jugée comme un secret au texte inconnu |
| `nettoyage` | selon le profil : fautes suivies de leur reprise, doublons, consultation pure (compte rendu), troncature des sorties (20 ou 5 lignes), « Problèmes rencontrés » ; l'audit garde tout ; aucune étape marquée ne passe en procédure ni en compte rendu |
| `masquage` | `masquer_sortie` : les secrets qu'une sortie affiche, ligne par ligne sans en changer le nombre, avec l'état d'une ligne à l'autre (secret coupé par le terminal, blocs PEM et PuTTY, `.netrc`, scalaires YAML) ; les commandes passent par `masquer_secrets` du journal des commandes |
| `anonymisation` | la procédure réutilisable : hôtes, alias, adresses IP et utilisateurs en `<SERVER_n>`, `<IP_n>`, `<USER_n>`, après le masquage |
| `bandeau` | le bandeau du document, texte libre et facultatif (type `Bandeau` : `Aucun` ou `Texte`), son image SVG (`bandeau_svg`, texte échappé pour le XML, `images/bandeau.svg`), et la validation de son texte et des champs titre et auteur (longueur bornée, contrôles et contrôles bidirectionnels refusés) |
| `rendu` et `textes` | le Markdown des trois profils, en français ou en anglais ; l'aperçu de relecture du compte rendu passe par le même chemin (`Rendu::vues`), avec son empreinte SHA-256 |
| `sortie` | un dossier neuf par document, fichiers en `create_new` (0600, 0700), ou l'archive zip AES-256 de l'audit écrite sans fichier en clair |

Côté interface, `commands/journal_doc.rs` ne rend à la page que des
résumés de sessions et l'aperçu déjà masqué (jamais celui de l'audit), et
déchiffre et rend hors des fils asynchrones (`bloquant`), sous les clés que
lui confie le fil du journal (`cles_pour_documenter`). La génération
recalcule l'aperçu et refuse si son empreinte diffère de celle relue,
refuse le compte rendu sans l'empreinte d'un aperçu (la procédure passe par le
même écran sur demande), vide d'abord la file des onglets qui écrivent
encore une session choisie (la session est dite « en cours »), refuse une
sélection de plus de 64 Mio de journal, puis ouvre la boîte native (dossier, ou archive `.zip` pour l'audit). La suite
bout en bout remplace la boîte du dossier par `AVASH_E2E_DOSSIER_DOC`
(jamais pour l'audit ; voir `SECURITY.md`). Quatre cibles de fuzzing
couvrent la chaîne : `journal_doc_etapes` (le modèle), `journal_masquage`,
`journal_doc_rendu` et `journal_couleurs` (les styles SGR gardés par le
modèle et leur rendu HTML). Les sessions enregistrées dans des
shells (`crates/avash/src/journal/doc/rejeux/`, par
`scripts/enregistrer-rejeu.py`) passent d'abord dans le capteur du
front (`web/journal-rejeux.dom.test.ts`), qui y place les `cmd` et les
codes qu'il note, puis dans le modèle (`tests_rejeux.rs`,
`tests_corpus.rs`, et `tests_avance.rs` pour les commandes tapées pendant
que la précédente tourne, enregistrées par `enregistrer-rejeu.py
<shell>-avance`).

Une commande tapée en avance passe par deux mécanismes. Côté front,
le capteur garde les lignes validées entre les marqueurs `C` et `D` et n'en
note une que si le shell la réaffiche après la fin de la commande, puis
envoie `C` : ce qu'un programme a lu (mot de passe, réponse) n'est jamais
réaffiché, et la file est vidée 1,5 s après la fin de la commande. Côté
cœur, `journal/doc/lancements.rs` relève les lancements que le shell annonce
(de `C` à la première fin) et donne à chaque `cmd` le sien : la sortie
d'une étape suit son lancement quand la fenêtre par événements (d'une
Entrée à la suivante) ne tombe pas dessus, les deux fenêtres étant alors
jugées pour les secrets. Un lancement sans `cmd`, précédé d'une ligne
tapée, est compté et dit en tête des documents. Quand le shell n'annonce que des
fins (`D` sans `C`, bash avant 4.4), la ligne réaffichée tient lieu de début
(`Lances::sans_debut`, `modele.rs`).

## Choix techniques notables

- **SSH via russh**, avec la prise en charge RSA (serveurs à clé d'hôte RSA,
  clés `id_rsa`) par `rsa` 0.10, qui corrige RUSTSEC-2023-0071 (attaque
  Marvin, canal temporel) : aucune exception côté application. Elle subsiste pour le seul processus de bureau distant, où
  `rsa` ne sert qu'à vérifier des signatures X.509 (aucune clé privée).
- **russh sans `aws-lc-rs`, avec `ring`** : même fonctionnement vérifié contre
  `sshd`, mais un binaire final plus léger (~2 Mo de moins).
- **Les algorithmes SSH sont une liste explicite.** russh les range derrière
  des fonctionnalités de compilation ; `crates/avash/Cargo.toml` active ceux
  qu'Avash propose (clés RSA et ECDSA, lecture des clés chiffrées et PuTTY,
  échange hybride post-quantique, ECDH sur courbes NIST, Diffie-Hellman,
  AES-GCM et AES-CTR) et laisse éteints CBC, 3DES, SHA-1 et DSA. L'ordre des
  échanges de clés est fixé par `ssh::echanges_preferes` : post-quantique et
  Curve25519, puis les courbes NIST, puis Diffie-Hellman.
  `ssh::tests_algorithmes` échoue si l'un d'eux disparaît, si l'ordre change
  ou si un algorithme affaibli apparaît.
- **RDP via IronRDP** dans un sidecar, avec le canal **Display Control (DVC)**
  pour le redimensionnement natif et **CLIPRDR** pour le presse-papiers.
- **Le canal graphique (MS-RDPEGFX) s'apprend, il ne se devine pas.** Deux
  familles de serveurs coexistent : celles qui dessinent par les mises à jour
  classiques dès l'activation (Windows, xrdp) et celles qui ne dessinent que
  par le pipeline graphique (GNOME Remote Desktop). **Le seul fait d'accepter
  le canal fait taire un serveur Windows**, qui tient dès lors pour acquis que
  le client dessinera par là : il faut refuser le canal lui-même, pas
  seulement retenir son annonce de capacités. Le client refuse par défaut,
  observe, et si la session se termine sans qu'une seule image ait été affichée,
  se reconnecte en l'acceptant, puis l'inscrit dans
  `~/.config/avash/rdp_canal_graphique`, à côté des empreintes de certificats.
  La reconnexion ne se paie qu'une fois par serveur. `AVASH_EGFX=toujours` ou
  `jamais` tranche à la main.

  Aucun signe ne permet de décider à l'avance : la redirection de session,
  qu'emploie GNOME Remote Desktop, sert aussi aux fermes de serveurs Windows
  (Connection Broker), dont les sessions dessinent par les mises à jour
  classiques : y accepter le canal produirait un écran noir.
- **Trois codecs graphiques, pas H.264.** RemoteFX Progressive (en tuiles
  simples chez GNOME Remote Desktop, affiné par paliers de qualité chez
  Windows, avec des tuiles « en différence » dès qu'un contexte de codec est
  rouvert sur une surface qui a déjà servi), ClearCodec avec ses trois
  sous-codecs (brut, NSCodec, RLEX ; NSCodec est implémenté dans la copie vendorisée
  `rdp-sidecar/vendor/ironrdp-graphics`, car Windows y met les icônes), et le non compressé.
  IronRDP fournit l'entropie et la transformée ; l'assemblage progressif est
  à nous (`rdp-sidecar/src/progressif.rs`) : l'état des tuiles vit avec la
  surface et survit à `DeleteEncodingContext`, les différences s'ajoutent aux
  coefficients gardés, et le palier d'affinage suit FreeRDP, la référence, là
  où IronRDP 0.9 s'écarte de la spécification (un seul
  ruban SRL et brut par composante sur les dix bandes, LL3 en brut, décalage
  base + progressif − 1). Le client annonce toutes les
  versions de capacités jusqu'à la 10.7 mais y pose `AVC_DISABLED` : décoder
  H.264 supposerait une dépendance à un décodeur vidéo, pour un gain nul sur des
  bureaux distants ordinaires. Sans ce drapeau, un serveur qui retiendrait l'une de ces
  versions enverrait de la vidéo illisible et l'écran resterait vide.

- **Le pipeline graphique est complet côté commandes** : surfaces, cache de
  surfaces, remplissages unis, recopies entre surfaces, rattachement à une
  sortie, accusés de trame. Le cache est indispensable : Windows y puise des
  centaines de fois pour une seule ouverture de session.
- **Vérification des clés d'hôte TOFU** stricte, des deux côtés. Côté SSH, la
  décision est prise par `juger_cle_hote` sur les clés enregistrées, et **non**
  par le booléen de `check_known_hosts` : celui-ci confond « algorithme
  différent » et « hôte inconnu », si bien qu'une clé changée passerait pour un
  premier contact. Les clés enregistrées sont cherchées par `known_hosts.rs`
  comme OpenSSH les cherche (casse, motifs, lignes hachées, fichier commun),
  ce que russh ne fait pas : `@revoked` refuse la clé qu'il porte, jokers
  compris, et un hôte couvert par `@cert-authority` n'est jamais appris comme
  un premier contact. Côté RDP, l'empreinte SHA-256 de la **clé publique** du serveur est
  épinglée dans `~/.config/avash/rdp_known_hosts`, et la vérification a lieu
  **avant** CredSSP : après, les identifiants seraient déjà partis. On épingle
  la clé et non le certificat entier, pour qu'une reconduction ne déclenche pas
  de fausse alerte.
- **Pas de repli NLA → TLS sans accord.** IronRDP n'annonce `PROTOCOL_SSL` que
  si on le lui demande, et le faire revient à dire au serveur qu'on accepte de
  sauter NLA, auquel cas le mot de passe part dans le Client Info PDU, sans
  authentification mutuelle. Par défaut, Avash n'annonce que `HYBRID` : un
  serveur incapable de NLA fait échouer la négociation. L'interface propose
  alors « Se connecter sans NLA » ; sur accord explicite, retenu par bureau
  enregistré (`sans_nla` dans `rdp.yaml`), le processus reçoit `--sans-nla` et
  annonce `HYBRID` et `SSL`, NLA restant préféré si le serveur le sait.
- **`TCP_NODELAY` sur les sessions SSH.** russh laisse l'algorithme de Nagle
  actif par défaut ; sur une session interactive, chaque frappe attendrait
  l'accusé du segment précédent. OpenSSH pose ce drapeau sans condition.
- **Écritures atomiques** (`ecrire_atomiquement`) pour tout fichier de
  configuration : temporaire créé en 0600 dans le même répertoire, synchronisé,
  puis renommé. La fonction suit les liens symboliques (un renommage
  remplacerait le lien, et une configuration de dotfiles deviendrait
  silencieusement orpheline) et refuse d'écraser une cible en lecture seule.
- **`WEBKIT_DISABLE_COMPOSITING_MODE` sous Linux.** Avec le compositing
  accéléré, WebKitGTK réalloue ses tampons GPU à chaque image d'un
  redimensionnement (42 % du temps dans le noyau, mesuré au profileur) ; sans
  lui, la part noyau retombe à 19 % et le débit RDP est inchangé.
  Contrepartie : sans compositing, un canevas WebGL est relu du GPU vers la
  mémoire centrale à chaque image, ce qui peut coûter très cher par image
  selon le pilote graphique. Le terminal ne charge donc le rendu WebGL de xterm.js que si le
  compositing est actif (`terminal_webgl_permis`) : par défaut sous Linux il
  est dessiné par le DOM, comme le reste de la fenêtre. Qui lance Avash avec
  `WEBKIT_DISABLE_COMPOSITING_MODE=0` retrouve le compositing et WebGL.
- **`WEBKIT_DISABLE_DMABUF_RENDERER` sous Linux, pilote NVIDIA et X11
  seulement.** Avec le pilote NVIDIA, le rendu DMABUF de WebKitGTK n'alloue pas
  ses tampons dès que GTK passe par X11 (session X11, XWayland, ou
  `GDK_BACKEND=x11` comme dans l'AppImage) : « Failed to create GBM buffer »,
  fenêtre entièrement grise. En Wayland natif le rendu fonctionne, on n'y
  touche pas. La
  décision vit dans `couper_dmabuf`, pure et testée ; qui pose la variable
  lui-même garde sa valeur.
- **AppImage : la `libwayland-client` du système, par une relance.**
  L'AppImage embarque les `libwayland-*` de la machine de construction mais
  pas Mesa : le pilote EGL du système se retrouve lié à une bibliothèque plus
  vieille que lui et refuse de créer son écran (« Could not create default EGL
  display: EGL_BAD_PARAMETER », fenêtre jamais affichée ; reproductible en
  forçant le pilote EGL de Mesa). Quand `APPDIR` est posé, `main` se relance donc une
  fois avec la bibliothèque du système en tête de `LD_PRELOAD`, prise dans une
  liste fixe de chemins du système, jamais dans l'AppImage ni dans
  l'environnement. La variable reste posée ensuite, parce que les processus
  de WebKit en ont besoin eux aussi : les processus lancés par Avash
  (bureau distant, navigateur) en héritent, sans effet pour
  eux. Hors AppImage, rien ne change.
- **`--disable-gpu-compositing` sous Windows, en session distante seulement.**
  Dans une session RDP, la composition GPU de WebView2 peut laisser voir des
  tuiles noires fugaces là où elle intervient (vignettes vidéo, canvas, aperçus d'onglet). La
  surface GPU est virtualisée par le protocole RDP : la tuile arrive parfois
  avant son contenu et se voit un instant en noir.
  `main()` interroge `GetSystemMetrics(SM_REMOTESESSION)` (FFI directe vers
  user32, aucun crate ajouté) et, en session distante, pose la composition
  logicielle via `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`. Sur un écran physique,
  une valeur héritée de l'environnement est **retirée**, jamais filtrée : WebView2
  la concatène à la ligne de commande de Chromium, et un `--remote-debugging-port`
  ou un `--renderer-cmd-prefix` planté là par un processus local prendrait la
  webview.
  Une exception, symétrique de `WEBKIT_INSPECTOR_SERVER` sous Linux : sous
  pilotage WebDriver (`TAURI_WEBVIEW_AUTOMATION=true`, posé par tauri-driver),
  la variable est celle qu'Edge WebDriver pose lui-même pour commander
  l'application, et l'on n'y touche pas (la retirer ferait échouer chaque
  scénario Windows sur « DevToolsActivePort file doesn't exist »). Décision pure
  et testée dans `action_webview2`. (Edge WebDriver ne lance de toute façon
  plus une application WebView2 depuis sa version 133 : la suite Windows passe
  par un serveur WebDriver embarqué, fonctionnalité `webdriver` d'avash-ui,
  compilée par la suite et jamais par la publication.)
- **Secrets dans le trousseau du système** (`keyring`), jamais écrits en clair
  sur le disque par Avash de lui-même (seule une procédure générée avec
  « Inclure les mots de passe » les contient, voir `SECURITY.md`) ; mot de
  passe RDP passé au sidecar par stdin.
- **Build release optimisé** : `opt-level = 3`, LTO, `codegen-units = 1`,
  `strip` (espace de travail et sidecar). Le chemin chaud du sidecar est le décodage
  graphique, d'où le LTO complet.
- **Distribution** : AppImage, `.deb` et `.rpm` sous Linux ; installeur NSIS et
  archive portable sous Windows ; image disque (`.dmg`) sous macOS. Voir
  `RELEASE.md`.

## Références de fichiers

| Sujet | Fichier |
|-------|---------|
| Parseur / écriture `~/.ssh/config`, validation | `crates/avash/src/lib.rs` |
| Connexion SSH, TOFU, redirections | `crates/avash/src/ssh.rs` |
| Lecture de `known_hosts` (règles d'OpenSSH) | `crates/avash/src/known_hosts.rs` |
| Secrets (trousseau) | `crates/avash/src/secrets.rs` |
| `Include`, noms cités, avis d'une écriture | `crates/avash/src/inclus.rs`, `crates/avash/src/citations.rs`, `crates/avash/src/avis.rs`, `web/avis.ts` |
| Dossiers, leurs réglages SSH | `crates/avash/src/folders.rs`, `crates/avash/src/reglages_dossier.rs`, `web/reglages-dossier.ts` |
| Gestion de plusieurs hôtes, annulation | `crates/avash/src/annulation.rs`, `crates/avash-ui/src/commands/gestion.rs`, `web/selection.ts`, `web/gestion-hotes.ts` |
| Commandes Tauri (un fichier par domaine) | `crates/avash-ui/src/commands/` |
| Lancement du sidecar RDP | `crates/avash-ui/src/rdp.rs` |
| Consentement natif à la sécurité RDP standard (question née du refus du sidecar, boîte native, accord à usage unique, inscription « toujours » sur session ouverte) | `crates/avash-ui/src/rdp_standard.rs` |
| Clé d'hôte SSH changée : question née du refus du cœur, boîte native, remplacement de l'ancienne par la seule clé montrée | `crates/avash-ui/src/cle_hote.rs` |
| Mot de passe mémorisé qui suivrait une fiche vers une autre adresse : boîte native | `crates/avash-ui/src/suivi_secret.rs` |
| Reprendre l'enregistrement des sessions coupé (pour tous ou pour un hôte) : boîte native | `crates/avash-ui/src/reprise_journal.rs` |
| Prêt de l'agent SSH à un hôte source (copie directe) : boîte native, accord par machine pour la durée du processus | `crates/avash-ui/src/pret_agent.rs` |
| Quelle machine sert un onglet (accord de prêt de l'agent, origine d'une reprise SFTP) | `crates/avash-ui/src/machine.rs` |
| Sidecar RDP : point d'entrée | `rdp-sidecar/src/main.rs` |
| Sidecar RDP : ligne de commande, disposition clavier, résolution | `rdp-sidecar/src/args.rs` |
| Sidecar RDP : connexion, négociation NLA/RDSTLS, redirections, coupures | `rdp-sidecar/src/connexion.rs` |
| Sidecar RDP : session établie (boucle, cadencement, redimensionnement, statistiques) | `rdp-sidecar/src/session.rs` |
| Sidecar RDP : confiance au serveur (TOFU), fichier des empreintes | `rdp-sidecar/src/empreintes.rs` |
| Sidecar RDP : chemin TLS hérité (`--tls-herite`, pile du système, sous consentement) | `rdp-sidecar/src/tls_herite.rs` |
| Sidecar RDP : sécurité RDP standard (`--securite-rdp-standard`, RC4, sous consentement) : clés, signature, certificat du serveur, transcodeur posé entre IronRDP et la socket | `rdp-sidecar/src/securite_standard.rs` |
| Sidecar RDP : canal local (jeton, origine du WebSocket) | `rdp-sidecar/src/acces_local.rs` |
| Sidecar RDP : entrées (souris, clavier, verrous) | `rdp-sidecar/src/entrees.rs` |
| Sidecar RDP : trames vers l'interface (zone sale, format binaire) | `rdp-sidecar/src/trames.rs` |
| Sidecar RDP : presse-papiers CLIPRDR | `rdp-sidecar/src/presse_papiers.rs` |
| Sidecar RDP : son RDPSND, et sa lecture WebAudio | `rdp-sidecar/src/son.rs`, `web/audio.ts` |
| Sidecar RDP : lecteur partagé RDPDR (dossier local) | `rdp-sidecar/src/disque.rs` |
| Sidecar RDP : capture `--shot` | `rdp-sidecar/src/capture.rs` |
| Canal graphique RDP (MS-RDPEGFX) | `rdp-sidecar/src/egfx.rs` |
| Codec RemoteFX Progressive | `rdp-sidecar/src/progressif.rs` |
| Surfaces et cache du canal graphique | `rdp-sidecar/src/surface.rs` |
| Magnétoscope (capture et rejeu) | `rdp-sidecar/src/magnetoscope.rs` |
| Front (cœur : arbre, onglets, terminaux, amorçage) | `web/main.ts` |
| Front (xterm.js et ses extensions, chargés à part au premier terminal) | `web/xterm-charge.ts` |
| Front (repère de mesure du démarrage, premier module évalué) | `web/mesure-demarrage.ts` |
| Front (un module par domaine : `etat`, `sftp`, `rdp`, `tunnels`, `snippets`, `dialogues`…) | `web/*.ts` |
| Front (logique pure testable) | `web/filters.ts` |
| Front (réglages persistants) | `web/prefs.ts` |
| Client SFTP (dont bandes parallèles) | `crates/avash/src/sftp.rs` |
| Port série | `crates/avash/src/serie.rs`, `crates/avash-ui/src/commands/serie.rs` |
| Terminal local | `crates/avash-pty/`, `crates/avash/src/terminal_local.rs`, `crates/avash-ui/src/commands/terminal_local.rs` |
| Journal des commandes | `crates/avash/src/journal_commandes.rs`, `crates/avash-ui/src/commands/journal.rs`, `web/journal-capteur.ts`, `web/journal-commandes.ts` |
| Journal de session (format, clés, index, purge, secrets tapés, export) | `crates/avash/src/journal/`, `crates/avash-ui/src/journal_session.rs`, `crates/avash-ui/src/commands/journal_session.rs`, `web/journal-session.ts` |
| Documents tirés du journal (procédure, compte rendu, audit, bandeau) | `crates/avash/src/journal/doc/`, `crates/avash-ui/src/commands/journal_doc.rs`, `web/journal-doc.ts` |
| Diagnostic exporté, signalement | `crates/avash-ui/src/commands/diagnostic.rs`, `web/signalement.ts` |
| Mémoire des onglets | `crates/avash-ui/src/commands/onglets.rs`, `web/onglets-memoire.ts`, `web/onglets-restauration.ts` |
| Vue partagée | `web/vue-partagee.ts` |
| Validation qualité | `check.sh`, `scripts/gardes.sh`, `scripts/guard.sh`, `scripts/tests/` |
| Tests de bout en bout | `e2e/` |

## Correctifs des copies vendorisées d'IronRDP et de vnc-rs

`rdp-sidecar/vendor/` contient sept crates d'IronRDP vendorisés (plus la bibliothèque
vnc-rs), chacun avec des changements ciblés. Chacun corrige un défaut
qui touche tout client IronRDP face à xrdp, à GNOME Remote Desktop ou à
Windows.

| Crate | Défaut | Symptôme |
|---|---|---|
| `ironrdp-session` | le remplissage de fin de ligne n'est pas retiré dans les chemins compressés ; le PDU de redirection est rejeté ; deux paniques déclenchables par un serveur | image cisaillée en diagonale ; GNOME Remote Desktop ferme sans un mot ; le client tombe |
| `ironrdp-connector` | la mesure de bande passante n'est jamais renvoyée ; le drapeau du pipeline graphique n'est pas annoncé | connexion suspendue sans fin ; GNOME Remote Desktop refuse la connexion |
| `ironrdp-pdu` | ClearCodec lit deux champs dans l'ordre inverse de la spécification ; le RLEX à une seule couleur est lu sans son octet compacté | aucun bureau Windows ne s'affiche par le canal graphique ; les coins unis de la barre des tâches sont refusés |
| `ironrdp-graphics` | le sous-codec NSCodec de ClearCodec est un bras vide, sans erreur | les icônes de la barre des tâches sont des carrés noirs, mis en cache puis retamponnés |
| `ironrdp-rdpdr` | à la confirmation d'un serveur récent, aucune liste de périphériques ne part sans carte à puce | un serveur récent (rdpdr 1.13) n'annonce jamais l'ouverture de session, et le lecteur partagé n'apparaît pas |
| `ironrdp-svc` | le réassemblage des morceaux d'un canal statique ignore la longueur annoncée et n'a aucune borne | un serveur peut faire grossir la mémoire du processus RDP sans limite |
| `ironrdp-dvc` | le réassemblage d'un message de canal dynamique n'a aucune borne | un serveur peut faire grossir la mémoire du processus RDP sans limite |

Chacun a ses propres tests, exécutés par `check.sh`, le hook de pré-commit et
la chaîne d'intégration, pour qu'une montée de version ne les défasse
pas en silence. Le tableau ne donne qu'un défaut marquant par crate :
`rdp-sidecar/vendor/README.md` en tient la liste complète, vnc-rs compris, et
dit quoi, pourquoi, et quand les retirer.

## Les serveurs de conformité RDP en conteneurs

Les tests unitaires vérifient nos fonctions, la suite bout en bout vérifie
l'interface ; le dialogue avec un serveur RDP, où logent les défauts de
décodage, est éprouvé par `conformite/`.

`conformite/` monte des serveurs xrdp en conteneur, avec **deux bureaux**,
XFCE et GNOME, ainsi que trois xrdp réglés sur l'ancienne sécurité RDP et un
sshd. Ils ne dessinent pas de la même façon, et cette diversité fait
sortir les défauts de décodage : le cisaillement n'apparaît que lorsque le
serveur complète ses tuiles à un multiple de quatre.

Le détecteur d'image (`conformite/detecteur-cisaillement.py`) cherche la bonne
propriété : une image cisaillée reste *plausible* (bonnes couleurs, bonne
disposition générale), et ni une somme de contrôle, ni une moyenne de pixels,
ni une comparaison de taille ne la verraient. Dans une image d'interface, deux
lignes voisines se superposent au mieux avec un décalage nul ; sous
cisaillement, l'alignement optimal devient une constante non nulle. La
séparation est franche : `+0` sur 100 % des lignes quand c'est sain, `-2` sur
96 % quand ça ne l'est pas.
