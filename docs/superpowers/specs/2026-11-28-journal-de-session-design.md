# Journal de session et documentation d'intervention : conception

Date : 28 novembre 2026. Statut : relue par un constructeur indépendant (six questions tranchées, deux
soumises au mainteneur et décidées) ; en attente de l'accord du mainteneur.
Phase 1 réalisée sur la branche `feat/journal-de-session` : les écarts de la
réalisation avec la première rédaction sont intégrés ci-dessous et marqués
**décision de réalisation**, avec leur raison.

## 1. Intention

Le mainteneur travaille chaque jour sur une dizaine de sessions SSH, RDP,
xrdp et SFTP. Il veut qu'Avash garde une trace **complète** de ce qui s'y
fait et en tire, **sans IA et sans rien envoyer hors du poste**, une
documentation de l'intervention, sous trois formes :

- **Procédure** : de quoi refaire la même intervention plus tard, ou sur une
  autre machine.
- **Audit** : la preuve complète, horodatée et infalsifiable sans que ça se
  voie, de ce qui a été tapé, affiché et fait.
- **Client** : un compte rendu lisible à remettre au client.

Aujourd'hui, Avash ne fait qu'une partie du chemin :
- l'enregistrement asciicast garde la sortie du terminal, mais jamais les
  frappes, et il se lance à la main ;
- le journal des commandes, coupé par défaut, note les lignes de commande avec
  les secrets visibles masqués ;
- rien n'est gardé des sessions RDP et VNC.

## 2. Objectifs, non-objectifs, anti-objectifs

**Objectifs**

1. Toute session interactive (SSH, série, RDP, xrdp, VNC) est enregistrée,
   **toujours**, dès son ouverture, sans geste de l'utilisateur.
2. On enregistre **tout** : sorties, frappes (mots de passe compris),
   commandes et codes de retour, redimensionnements, clics, captures d'écran
   des bureaux distants, transferts SFTP, tunnels, repères posés à la main.
3. Les enregistrements bruts et leurs noms de champs sont **en anglais**, avec
   l'heure en UTC.
4. Un enregistrement est **chiffré** au repos, et toute modification,
   suppression ou réordonnancement d'une entrée **se voit** à la relecture.
5. Avash génère, pour une **intervention** (une période et les sessions
   choisies, par défaut celles du jour), trois documents : procédure, audit et
   client. Chacun est un dossier qui contient un `.md` et ses images, plus un
   PDF fabriqué à partir de ce `.md`.
6. Les documents sont générés en français ou en anglais, au choix.

**Non-objectifs (pour l'instant)**

- Pas d'IA, locale ou distante, pour rédiger ou résumer.
- Pas d'enregistrement de `avash run`, l'outil en ligne de commande non
  interactif.
- Pas de vidéo des sessions RDP : des captures choisies, pas un film.
- Pas de rejeu fidèle d'une session RDP.
- Pas d'ancrage externe de l'intégrité (horodatage tiers, serveur distant).
  Voir 6.3 pour ce que l'intégrité garantit, et ce qu'elle ne garantit pas.

**Anti-objectifs (ce qui ferait échouer le projet, même s'il marche)**

- Un mot de passe ou un jeton qui se retrouve en clair dans une procédure ou
  une doc client.
- Un enregistrement lisible par quiconque copie le disque.
- Une session ralentie, ou une frappe retardée, à cause de l'enregistrement.
- Une procédure illisible, faite de fautes de frappe, de commandes ratées et de
  doublons.
- Une session qui échoue à s'ouvrir parce que l'enregistrement a échoué. On
  doit le voir, mais le travail ne doit pas être bloqué : voir 6.9.

## 3. Contraintes

- **La sécurité prime dans tout arbitrage** (CLAUDE.md). Enregistrer les mots
  de passe est une décision explicite du mainteneur. Elle n'est acceptable
  qu'avec le chiffrement au repos, la clé dans le trousseau du système, et des
  documents partageables qui n'en contiennent jamais.
- Windows, Linux et macOS, comme le reste d'Avash.
- Le processus RDP (`rdp-sidecar/`) est hors de l'espace de travail. Les images
  et les frappes RDP et VNC vont **directement** de la webview au processus
  RDP, par un WebSocket local (`web/rdp.ts:702`), sans passer par
  `avash-ui`. La capture RDP et VNC se fait donc **dans le processus RDP**.
- Le front est la partie la moins sûre de l'application. La vérité de
  l'enregistrement se capte côté natif. Le front n'apporte que des
  annotations, comme la ligne de commande lue à l'écran.
- Fichiers créés directement en 0600 (`create_new`), répertoires en 0700,
  données sous `donnees_locales::repertoire_de_base()`, soit `%LOCALAPPDATA%`
  sous Windows, hors du profil itinérant.
- Pas de `cargo fmt` dans `vendor/`. Chaque correctif vient avec son test, et
  chaque nouveau parseur avec une cible de fuzzing (CLAUDE.md).

## 4. Approches envisagées

1. **Prolonger l'existant.** On ajoute les frappes (`"i"`) à l'asciicast, on
   garde le journal des commandes à part, et on crée un troisième journal pour
   RDP. Chaque fichier est chiffré. C'est moins de travail au départ, mais il
   faut recoller trois formats pour la doc, et le chiffrement comme
   l'intégrité se greffent après coup, à trois endroits.
2. **Un journal de session unique** (retenue par le mainteneur). Chaque session
   écrit un seul flux d'événements, chiffré et chaîné, dont on tire les trois
   documents. L'asciicast devient un export. C'est plus de travail au départ,
   mais il n'y a qu'une source de vérité, et l'intégrité est là dès le début.
3. **Capturer dans l'interface.** Écartée : c'est la partie la moins sûre, une
   session plantée perdrait sa fin, et l'image RDP n'y passe que pour être
   affichée.

## 5. Décisions du mainteneur

Prises dans la conversation du 28 novembre 2026.

| Sujet | Décision |
|---|---|
| Usage | procédure à refaire, audit complet, doc client |
| Rédaction | Avash seul, sans IA |
| Format | `.md` (source, modifiable à la main) **et** PDF |
| Contenu | tout, mots de passe compris, sorties et frappes |
| Langue des journaux | anglais |
| Quand enregistrer | **toujours**, toutes les sessions |
| Périmètre d'un document | une intervention : période et sessions choisies, fusionnées par ordre chronologique, une section par machine |
| Approche | journal de session unique (approche 2) |
| Doublons, fautes de frappe, erreurs | nettoyage **optionnel** (case « Nettoyer ») : coupé par défaut pour la procédure, qui garde tout dans l'ordre, allumé par défaut pour la doc client ; l'audit garde tout (décision du 30 novembre 2026, qui remplace « nettoyés dans la procédure et la doc client ») |
| Mots de passe dans la procédure | **en clair par défaut** (case « Inclure les mots de passe (en clair) », cochée, confirmée par une boîte native à chaque génération), risque exposé au mainteneur ; jamais dans la doc client, toujours masqués ou retirés (décision du 30 novembre 2026) |
| Sorties | entières par défaut dans la procédure, tronquées par défaut dans la doc client (case « Sorties complètes », décision du 30 novembre 2026) |
| Couleurs | en HTML (`<pre>` à `<span style>`) par défaut dans la procédure, coupées par défaut dans la doc client (case « Couleurs », 0.18.1) ; le masquage passe sur le texte brut, les couleurs sont reposées autour |
| Applications plein écran | la commande est gardée, sa sortie résumée (« Application plein écran : affichage non reproduit. ») ; ce qu'on y tape n'est pas jugé par le repérage des mots de passe (0.18.1) |
| Mentions | aucune par défaut, pour tous les documents (décision du 30 novembre 2026) |
| Frappes RDP | gardées **aussi** dans la procédure, avec trois garde-fous : repérage automatique des mots de passe, raccourci « secret », relecture avant la doc client |
| Captures d'écran | automatiques et « intelligentes », sans IA |
| Document d'audit | complet, secrets en clair, **uniquement dans une archive chiffrée** par une phrase de passe (choix 1b) |
| PDF | moteur Typst, **isolé** dans un processus à part (choix « Typst isolé ») |

## 6. Conception

### 6.1 Le journal de session

**Un fichier par session**, dans `<données>/avash/journal-sessions/AAAA/MM/` :
`<AAAAMMJJ-HHMMSS>-<id>.avj`, l'heure en UTC. L'identifiant est fait de
128 bits tirés au hasard, en hexadécimal, et le nom ne contient ni l'hôte ni
l'utilisateur, qui ne doivent pas se lire dans un listage. Le fichier est en
0600, dans un répertoire en 0700.

*Décision de réalisation* : la racine est `journal-sessions/` et non
`journal/` comme écrit d'abord, parce que `<données>/avash/journal/` tient
déjà le journal de l'application (`avash.log`) : la purge, la vérification et
le listage y auraient trouvé un fichier qui n'est pas à eux. Les réglages
(`journal.yaml`), l'index, le verrou d'instance et `keys.avk` vivent à la
racine de `journal-sessions/`.

**Structure du fichier** :
- un en-tête en clair : magie `AVJ1`, version du format, identifiant de la
  clé maîtresse, clé de fichier enveloppée, préfixe de nonce aléatoire ;
- puis une suite d'**enregistrements** : longueur sur 4 octets, suivie du
  chiffré AEAD.
- Un enregistrement chiffré contient un **lot d'événements** en JSON Lines.
  Le lot correspond à un vidage du tampon, au même rythme qu'aujourd'hui, au
  plus toutes les 8 ms.

**Événements** (champs en anglais, `t` en millisecondes depuis l'ouverture,
`ts` en UTC ISO 8601 sur l'événement `meta` et sur les repères) :

| `k` | Contenu |
|---|---|
| `meta` | protocole, hôte, port, utilisateur, alias, empreinte de la clé d'hôte (SSH) ou du certificat (RDP), version d'Avash, début en UTC, décalage horaire local |
| `out` | octets reçus et affichés (terminal) |
| `in` | octets envoyés par les frappes ou un collage (terminal), avec `paste: true` pour un collage |
| `secret` | intervalle de `in` repéré comme un secret (6.4) |
| `cmd` | ligne de commande lue à l'écran (annotation du front, comme le journal des commandes actuel), avec le répertoire courant s'il est connu (OSC 7) |
| `exit` | code de retour (OSC 133 `D`) |
| `resize` | colonnes et lignes, ou largeur et hauteur du bureau |
| `key` | RDP et VNC : scancode ou keysym, appui ou relâchement |
| `text` | RDP et VNC : texte reconstitué depuis les touches, par mot ou par champ |
| `mouse` | RDP et VNC : clic, avec la position et le bouton ; les mouvements ne sont pas gardés |
| `shot` | capture d'écran en PNG, avec la raison (connexion, après une action, déconnexion) et une empreinte perceptuelle |
| `clip` | presse-papiers échangé avec le bureau distant (contenu chiffré comme le reste) |
| `xfer` | transfert SFTP : sens, chemin, taille, SHA-256 |
| `tunnel` | ouverture ou fermeture d'un tunnel : ports et cible |
| `filediff` | fichier modifié par un éditeur : chemin, contenu avant et après (6.7) |
| `marker` | repère posé à la main : titre de l'étape |
| `note` | événement de l'application : enregistrement repris après une erreur, réglage changé |
| `end` | fermeture : raison, durée, nombre d'événements, empreinte finale de la chaîne |

L'asciicast actuel devient un **export** : `out` et `resize` donnent `"o"` et
`"r"`, et `in` peut donner `"i"` sur demande, en avertissant que les
mots de passe y figureront.

*Décision de réalisation* : l'export sans les frappes, en clair, avertit lui
aussi avant d'écrire : le fichier contient tout ce qui s'est affiché, un
secret affiché compris (`cat .env`). La phase 1 ne masque pas `out` ; avec
les frappes, l'export ne sort que dans l'archive chiffrée de 6.8.

### 6.2 Points de capture

**SSH et console série.** Les deux passent par `lancer_relais` et
`pty_write` (`crates/avash-ui/src/commands/sessions.rs`), à l'endroit même où
l'enregistreur asciicast est branché aujourd'hui :
- `out` est capté dans `relayer_sortie`, au même point que
  `Enregistreur::sortie` (`sessions.rs:1027`) ;
- `in` est capté dans `pty_write` (`sessions.rs:1237`), avant l'envoi dans le
  canal ;
- `resize` est capté dans `pty_resize` ;
- `cmd` et `exit` viennent de `web/journal-capteur.ts`, qui les envoie
  aujourd'hui à `journal_noter` et `journal_noter_code`. Ils sont redirigés vers
  le journal de session de l'onglet ;
- l'enregistreur s'ouvre à la création de la session (`open_on_target`,
  `serie_open`) et se ferme dans `clore_session_avec`.

**RDP, xrdp et VNC.** La capture se fait dans le processus RDP :
- `key`, `mouse` et `clip` sont relevés au décodage des entrées
  (`rdp-sidecar/src/session.rs:626`, `vnc.rs:451`) ;
- `shot` est pris dans le `DecodedImage` déjà tenu en mémoire
  (`session.rs:164`, `vnc.rs:351`), encodé en PNG par la crate `image`,
  déjà présente ;
- le processus RDP reçoit la clé du fichier de journal **sur stdin**, comme le
  mot de passe aujourd'hui (`rdp.rs:284`), écrit son propre fichier `.avj`,
  et ne garde jamais la clé maîtresse ;
- `avash-ui` écrit l'événement `meta`, ou le transmet au processus RDP.

**SFTP et tunnels.** `xfer` et `tunnel` sont rattachés au journal de la
session SSH porteuse.

**Repères.** Un raccourci (proposé : `Ctrl+Maj+M`) ouvre une petite saisie de
titre et produit un `marker` dans la session active.

### 6.3 Chiffrement et intégrité

- **Clés maîtresses** : 256 bits aléatoires, créées au premier lancement et
  rangées dans le trousseau par `secrets.rs` (service `avash`, compte réservé
  `journal-keyring`), sous la forme d'un **trousseau de clés** : une liste de
  clés identifiées, dont une seule est courante. L'import **ajoute** une clé,
  sans jamais en remplacer une. « Renouveler la clé » (après une fuite)
  crée une nouvelle clé courante et garde les anciennes pour la relecture
  (choix du constructeur).
- **Clé de fichier** : 256 bits aléatoires par session, enveloppée par la clé
  maîtresse (AES-256-GCM) et stockée dans l'en-tête.
- **Chiffrement des enregistrements** : AES-256-GCM (`aes-gcm`, déjà dans
  l'arbre). Le nonce combine le préfixe du fichier et un compteur. Les données
  associées contiennent l'identifiant de session et le numéro d'ordre : un
  enregistrement déplacé, dupliqué ou remplacé ne se déchiffre plus.
- **Chaîne** : chaque lot contient l'empreinte SHA-256 du lot précédent, et
  l'événement `end` contient l'empreinte finale. À la relecture, Avash classe
  chaque session dans l'un de ces états :
  - « intacte » ;
  - « tronquée » : pas de `end`, après un plantage ou une coupure de courant ;
  - « altérée » : un déchiffrement ou une chaîne qui échoue.
- **Index scellé des sessions** (choix du constructeur, relecture du
  28 novembre 2026) : la chaîne par fichier ne voit ni la disparition d'un
  `.avj` entier, ni une fin coupée net sur une limite de lot. Un index
  `journal-sessions/index.avj`, chiffré et chaîné de la même façon, note l'ouverture
  de chaque session, un **point de scellement** toutes les 60 s (numéro du
  dernier lot et empreinte de la chaîne) et sa fermeture. La purge y note ce
  qu'elle retire. À la relecture, une session absente de l'index, ou plus
  courte que son dernier scellement, est « altérée », et non « tronquée ».
  Le format est figé dès la phase 1.
  - *Décision de réalisation* : **un index par lancement**. L'index n'est
    jamais rouvert pour y ajouter : reprendre un fichier, c'est réécrire le
    lot N sous sa clé, alors qu'un lot N a pu exister (vidage interrompu,
    lot retiré), et deux chiffrés AES-GCM sous la même clé et le même nonce
    livrent de quoi forger des lots. À l'ouverture, l'index précédent est
    renommé `index-AAAAMMJJ.avj` (suffixe `-2`, `-3`… le même jour) ; le
    nouveau commence par `index_opened`, qui porte son identifiant propre
    (128 bits tirés au hasard) et cite le précédent, son nom et son sceau
    final. Il tourne aussi à 64 Mio. Les index tournés forment une chaîne ;
    un ancien index renommé en `index.avj` se reconnaît à son identifiant.
  - *Décision de réalisation* (revue finale de la phase 1) : **une chaîne
    élaguable**. Une session n'est scellée que si elle a avancé depuis son
    dernier sceau. La purge retire le plus ancien index tourné quand toutes
    ses sessions sont purgées et parties, que la date de son nom a dépassé
    la conservation et au moins 365 jours (`journal.yaml` n'est pas
    authentifié), qu'il n'est pas celui que nomme la tête du trousseau,
    qu'il ne porte pas de `head_mismatch` et que la chaîne est saine, après avoir noté dans l'index courant `index_purged` (son
    identifiant, son nom, le sceau final que son suivant cite) ; la
    vérification accepte une chaîne qui s'arrête sur cet index, et sur lui
    seul. Le registre se lit fichier par fichier, sans tenir tous les
    événements de la chaîne en mémoire. La purge ne touche jamais une
    session en cours d'écriture.
  - *Décision de réalisation* : **la tête dans le trousseau**. Quand le jeu
    de clés vit dans le trousseau, la tête de la chaîne (identifiant de
    l'index courant, heure, sceau ; pas son nom, qui change en tournant) y
    est rangée sous le compte `journal-index-head`, à chaque clôture de
    session, à chaque rotation et à l'arrêt. La vérification signale un
    index que la chaîne sur le disque n'atteint plus, et l'ouverture
    suivante consigne l'écart (`head_mismatch`) dans le nouvel index avant
    de remplacer la tête. Sous phrase de passe et en éphémère, pas de tête :
    les fenêtres qui restent invisibles sont écrites dans `SECURITY.md`.
  - *Décision de réalisation* : la purge ne retire que des sessions que
    l'index connaît, à l'âge qu'il a noté à leur ouverture (authentifié),
    jamais d'après la date du nom ; une session inconnue reste, et la
    vérification la signale.
  - *Décision de réalisation* : **une seule instance enregistre**. L'index
    tient un verrou exclusif sur `journal-sessions/journal.lock` ; une
    seconde instance d'Avash n'enregistre pas, ses onglets passent en
    alerte (« journal tenu par une autre instance »), et elle ne touche pas
    aux clés. Deux écrivains sur un même index le rendraient illisible.
- **Ce que l'intégrité garantit, et ce qu'elle ne garantit pas** (à écrire
  aussi dans `SECURITY.md`) :
  - elle détecte toute modification faite **sans la clé** ;
  - quelqu'un qui détient à la fois le disque et le trousseau ouvert peut
    tout réécrire, ce qu'aucun mécanisme purement local n'empêche ;
  - l'ancrage externe est un non-objectif (section 2).
- **Perte de la clé** : « Exporter la clé du journal » écrit le trousseau de
  clés chiffré par une phrase de passe (Argon2id, `argon2` déjà dans l'arbre,
  puis AES-256-GCM). « Importer » la restaure. Sans clé, l'historique est
  illisible, et Avash l'explique au lieu d'échouer en silence.
  *Décision de réalisation* : l'export et l'import passent par les boîtes
  natives d'enregistrement et d'ouverture, ouvertes côté natif ; aucun
  chemin ne vient de la page (contrat K13 de l'audit du 12 septembre 2026 :
  un script de la webview ne doit ni écrire où il veut ni lire un fichier
  qu'on n'a pas désigné). La phrase d'export compte 12 caractères au moins.
- **Mémoire** : clés et lots déchiffrés tenus dans des `Zeroizing`.

### 6.4 Les secrets

**Dans les frappes du terminal.** Une saisie envoyée par Entrée dont aucun
caractère ne revient en écho dans `out` avant l'Entrée est un **secret** :
`sudo`, `ssh`, `passwd`, `mysql -p` à l'invite, etc. L'événement `secret`
marque l'intervalle d'octets concerné. Avash utilise aussi en renfort les
invites connues (`password:`, `passphrase`, `Mot de passe`, `PIN`) trouvées
dans la dernière ligne de `out`.

*Décision de réalisation* : « un caractère revenu en écho » blanchissait un
secret par coïncidence. La règle retenue est plus stricte : la saisie est en
écho seulement si la **ligne affichée** (rejouée depuis `out`, séquences
retirées) **se termine par le texte tapé édité** après la dernière frappe ;
sinon le verdict est différé après l'Entrée, et seule la première ligne non
vide affichée ensuite peut encore le blanchir. Un effacement avant que
l'écho ne soit vu clôt la plage en secret. Le détail, et les faux positifs
et faux négatifs connus, sont dans `crates/avash/src/journal/
secrets_terminal.rs` et `SECURITY.md`. `from_seq` est le rang de l'événement
`in` parmi les `in` de la session.

*Décision du 30 novembre 2026* : la procédure inclut par défaut les mots
de passe en clair (case « Inclure les mots de passe (en clair) », cochée) :
les étapes qui touchent un secret restent, les sorties ne sont pas masquées,
et la section « Secrets saisis » de l'audit y figure. Une boîte native le
confirme à chaque génération ; la page seule ne peut pas l'accepter, ni
relire une telle procédure (l'aperçu passerait par elle). La doc client ne
l'accepte jamais : ses secrets restent masqués ou retirés, et chaque étape
retirée est comptée dans « Étapes omises ». Le repérage de fish (CR suivi de
`CSI n C`) est corrigé à la 0.18.1.

**Injectés par Avash** (choix du constructeur) : un mot de passe du
trousseau, un snippet marqué secret, une phrase de passe saisie dans une boîte
d'Avash, ou le mot de passe RDP passé au processus RDP. Avash sait qu'il
s'agit d'un secret au moment où il l'envoie. Il l'enregistre donc
(décision « tout »), marqué `secret` d'office, par le chemin d'injection et
sans heuristique. Pour RDP, le mot de passe de connexion est un `secret` du
`meta`.

**Dans les commandes et les sorties.** `masquer_secrets` (journal des
commandes) est étendu aux sorties :
- affectations `KEY=valeur` dont le nom évoque un secret ;
- jetons au format connu (GitHub, GitLab, AWS, JWT, etc.) ;
- blocs de clé privée PEM et OpenSSH ;
- en-têtes `Authorization` ;
- identifiants dans les URL.

**Dans les frappes RDP** (garde-fous décidés par le mainteneur) :
1. **Repérage automatique** : un mot tapé d'un seul tenant, sans espace, d'au
   moins 8 caractères, mélangeant au moins trois classes de caractères et
   d'entropie élevée, est un secret. Le seuil exact est réglé par des tests
   sur un corpus de commandes et de mots de passe factices. Un mot tapé
   juste après l'ouverture de la session, sur l'écran de connexion, est un
   secret d'office.
2. **Raccourci « secret »** (proposé : `Ctrl+Maj+S`) : la saisie qui suit,
   jusqu'à Entrée, Tab ou un clic, est un secret, quoi qu'elle contienne.
   Un voyant le signale dans l'onglet.
3. **Relecture** : avant de générer la doc client, Avash montre un écran de
   relecture (choix du constructeur, étendu par la relecture du
   28 novembre 2026). Il liste :
   - chaque saisie RDP restée en clair ;
   - chaque capture retenue, en vignette ;
   - chaque extrait de sortie de terminal retenu.

   L'utilisateur valide, masque ou retire chaque élément d'un clic. Cet
   écran existe dès la phase 2, pour le terminal, et s'enrichit des
   éléments RDP en phase 3. Il est proposé, sans être imposé, pour la
   procédure.

**Règle de génération** : un secret devient `<password: admin@srv-web>` ou
`<secret>` dans la procédure et dans la doc client. Il n'apparaît en clair
que dans l'**audit**, qui ne sort jamais d'Avash autrement que dans une
archive chiffrée (6.8, décision 1b du mainteneur).

### 6.5 Captures intelligentes (RDP, xrdp, VNC)

Elles sont prises par le processus RDP, sans IA :
- **à la connexion** : première image stable, plus aucune mise à jour pendant
  1 s ;
- **après une action** : après un clic, une Entrée ou un raccourci clavier,
  Avash suit la surface modifiée par les trames reçues. Quand l'écran est
  stable depuis 700 ms et que plus de 2 % de sa surface a changé depuis la
  dernière capture, il en prend une ;
- **à la déconnexion** : la dernière image ;
- **jamais deux captures presque identiques à la suite** : chaque capture est
  comparée à la précédente par une empreinte perceptuelle (image réduite à
  64×36 en niveaux de gris), et elle est abandonnée sous un seuil de
  différence ;
- **jamais plus d'une capture toutes les 2 s**, avec un plafond par heure
  (proposé : 300).

Les seuils sont des valeurs de départ, à régler par le banc sur des sessions
réelles. Le titre de la fenêtre active n'est pas disponible : le processus
RDP ne le connaît pas, et RDP ne le transmet qu'en mode RemoteApp.

### 6.6 Réglages

Les réglages d'Avash vivent aujourd'hui dans le `localStorage` du front
(`web/prefs.ts`). Ceux du journal sont des réglages de **sécurité** : ils
vivent **côté natif**, dans `<données>/avash/journal-sessions/journal.yaml`
(*décision de réalisation* : à la racine du journal, voir 6.1), écrit
atomiquement, et se lisent et s'écrivent par des commandes Tauri. Ils
contiennent :
- la durée de conservation : **1 an** par défaut, de 30 jours à 10 ans. La
  purge a lieu au lancement, puis une fois par jour. Un document généré n'est
  jamais purgé ;
- l'espace occupé, affiché dans les Paramètres ;
- l'export et l'import de la clé ;
- l'enregistrement lui-même, **toujours actif** (décision du mainteneur).
  Il n'est pas prévu de le couper. Si le mainteneur veut un interrupteur plus
  tard, chaque changement sera noté dans un journal d'application à part.

Chaque onglet enregistré montre un voyant discret. Un voyant d'alerte
apparaît si l'enregistrement est en défaut (6.9).

### 6.7 Fichiers modifiés

Quand la commande lancée est un éditeur (`vim`, `vi`, `nvim`, `nano`,
`emacs`, `micro`, `sudoedit`) suivi d'un chemin :
- au départ de la commande, Avash lit le fichier par SFTP, sur la même
  connexion, et le garde ;
- à la fin de la commande (`exit`, ou retour de l'écran alterné), il le relit
  et écrit un `filediff` ;
- un fichier illisible pour l'utilisateur SFTP (fichier root sous `sudo`)
  donne un `filediff` vide, marqué « non lisible », et la procédure le
  signale ;
- les fichiers de plus de 1 Mo ne sont pas relevés, et le `filediff` le
  dit ;
- **rebonds** (choix du constructeur) : après un `ssh`, `su`, `docker exec`,
  `kubectl exec` ou toute commande qui change d'hôte ou d'utilisateur, la
  machine courante n'est plus la cible d'Avash. Avash la suit par OSC 7
  (nom d'hôte), sinon par l'invite (`user@hôte`). Si l'hôte courant n'est pas
  la cible SFTP ou reste inconnu, **pas de `filediff`**, mais une `note`
  « fichier modifié sur un hôte de rebond, non relevé ». La section de la
  machine suit l'hôte détecté. La limite est écrite dans la doc
  utilisateur.

La procédure montre la différence au format unifié, avec les secrets
masqués.

### 6.8 La génération des documents

**Fenêtre « Générer une doc »** :
- on choisit une période (par défaut, aujourd'hui) ;
- on coche des sessions dans la liste, avec leur hôte, leur heure et leur
  état d'intégrité ;
- on choisit le ou les profils (procédure, audit, client), la langue, et
  l'option « procédure réutilisable ».

**Sortie de la procédure et de la doc client** : un dossier par document,
dans un répertoire choisi par l'utilisateur, par défaut `~/Documents/Avash` :

```
2026-11-28-intervention-srv-web-procedure/
  2026-11-28-intervention-srv-web-procedure.md
  2026-11-28-intervention-srv-web-procedure.pdf
  images/01-srv-win-connexion.png
```

*Décision de réalisation* (revue finale de la phase 2, contrôleur) : le
`.md` porte le nom de son dossier (`<nom>.md`, comme le plan de la phase 2),
pas `procedure.md` : un fichier sorti de son dossier (pièce jointe, ticket)
garde sa date, ses machines et son profil.

**Sortie de l'audit** (décision 1b du mainteneur) : une **archive chiffrée
unique**, `2026-11-28-intervention-srv-web-audit.zip`. Elle contient
`audit.md`, `audit.pdf` et `images/`, avec les secrets en clair.
- Chiffrement AES-256 du format zip (WinZip AE-2), avec une phrase de passe
  demandée à chaque génération et jamais retenue.
  *Décision de réalisation* : ce format dérive sa clé par PBKDF2-HMAC-SHA1 à
  1 000 tours (imposé par WinZip), bien plus faible qu'Argon2id. La phrase
  étant la seule barrière, elle compte **16 caractères au moins** (12 pour
  les clés du journal), et Avash propose une **phrase forte** de 120 bits
  tirée du générateur du système, montrée une seule fois et jamais retenue.
  Le 7z (SHA-256 à 2^19 tours, même compatibilité pratique) est à
  réexaminer pour l'audit de la phase 2. L'archive s'ouvre avec
  7-Zip, PeaZip ou file-roller sur les trois systèmes, et avec Avash
  (« Ouvrir un audit »). Choix du constructeur : un format lisible sans
  Avash, parce qu'un auditeur doit pouvoir l'ouvrir. Contrainte : l'Explorateur
  de Windows et l'Utilitaire d'archive de macOS ne lisent pas ce
  chiffrement, et l'écran de génération le dit.
- Rien ne touche le disque en clair : le `.md`, les images et le PDF de
  l'audit sont construits en mémoire, et le processus `doc-pdf` les reçoit
  et rend le PDF par ses flux standard, sans fichier temporaire.
- L'export asciicast avec les frappes (`"i"`) suit la même règle : il ne sort
  que dans une archive chiffrée.

**Structure du document** :
1. en-tête : titre, date, durée, machines, auteur (nom système, modifiable) ;
2. une section par machine, dans l'ordre de la première activité ;
3. dans chaque section, une étape par commande ou par action, sous le
   repère qui la précède s'il y en a ;
4. « Problèmes rencontrés » ;
5. « Fichiers modifiés » ;
6. « Transferts ».

Une session interrompue par une autre machine reprend sous le titre de sa
machine, avec l'heure. L'ordre chronologique global reste visible.

**Nettoyage** (optionnel, décision du 30 novembre 2026 : case « Nettoyer »,
coupée par défaut pour la procédure, qui garde alors tout dans l'ordre,
échecs compris à leur place, et cochée par défaut pour la doc client ;
l'audit garde tout, dans l'ordre) :
- une ligne éditée (retours arrière, flèches) compte pour la ligne finale
  envoyée, celle qui est lue à l'écran ;
- une commande en échec suivie, dans les 3 commandes, d'une commande proche
  (distance d'édition ≤ 2, ou même programme après un `127`) est retirée ;
- les commandes identiques consécutives au même code de retour ne font
  qu'une étape ;
- une commande en échec qui n'est pas suivie d'une reprise va dans
  « Problèmes rencontrés », avec un extrait de sa sortie ;
- un collage multiligne fait une seule étape, comme un here-doc ou une suite
  par `\` : avec les marqueurs OSC 133, le capteur note leurs lignes en une
  seule commande, au `C` (0.18.1) ;
- sauf « Sorties complètes » (cochée par défaut pour la procédure, décochée
  pour la doc client), les sorties sont tronquées : 20 lignes dans la
  procédure, avec la mention « … N lignes omises », et 5 dans la doc client ;
  ce réglage est indépendant du nettoyage ;
- les étapes retirées (nettoyage ou secret) sont comptées dans l'en-tête,
  « Étapes omises : N, dont M parce qu'elles touchent un secret » ;
- les commandes de consultation pure (`ls`, `cd`, `pwd`, `clear`, `history`,
  `cat` sans redirection, `less`, `top`) sont gardées dans la procédure et
  retirées de la doc client ;
- en RDP, les captures abandonnées comme doublons ne sont pas reprises, et la
  doc client garde au plus une capture par repère ou une toutes les cinq
  étapes.

**Procédure réutilisable** : les noms d'hôtes, les adresses IP et les noms
d'utilisateurs de l'intervention sont remplacés par `<SERVER_1>`, `<IP_1>`,
`<USER_1>`, etc., avec une table de correspondance en tête du document.

**Le `.md` fait foi** : « Générer le PDF » relit le `.md` du dossier, avec les
retouches à la main, et produit le PDF à partir de lui.

### 6.9 Échecs

- **Disque plein ou écriture refusée** : la session continue. L'onglet montre
  un voyant d'alerte, et une notification l'explique. Avash réessaie au
  vidage suivant. Les événements perdus pendant la panne sont comptés, et une
  `note` les signale.
- **Trousseau indisponible** (Linux sans Secret Service, Flatpak, par
  exemple) : rien n'est jamais écrit en clair (choix du constructeur).
  - Au premier besoin, Avash demande une **phrase de passe du journal**. Le
    trousseau de clés est alors chiffré par elle (Argon2id, puis AES-256-GCM)
    dans `journal-sessions/keys.avk`, en 0600, et la phrase reste en mémoire le temps
    de l'exécution.
  - Si l'utilisateur refuse, les sessions s'ouvrent quand même, avec une clé
    éphémère. L'enregistrement est chiffré, mais il devient illisible à la
    fermeture d'Avash, et l'alerte le dit clairement.
    *Décision de réalisation* : ces sessions vont dans un répertoire à part,
    `<données>/avash/journal-ephemere/`, **sans index** : un index ouvert
    sous une clé éphémère tournait le vrai `index.avj` et en écrivait un
    qu'aucun lancement suivant ne relirait, une chaîne rompue pour toujours.
    Le prix : ni intégrité au-delà de chaque fichier, ni verrou d'instance en
    mode éphémère. Les fichiers de plus de 24 h, illisibles par construction,
    sont retirés au lancement.
  - *Décision de réalisation* : un `keys.avk` trouvé à côté d'un jeu du
    trousseau est un jeu né pendant une panne : Avash demande sa phrase,
    fusionne ses clés dans le trousseau, puis retire `keys.avk`, qui n'est
    jamais un miroir du trousseau.
  - Les deux chemins sont testés par `AVASH_TROUSSEAU=memoire` et par un
    trousseau simulé en échec.
- **Plantage** : l'enregistrement tronqué se relit jusqu'au dernier lot
  complet, et il est marqué « tronqué ». Limite constatée : une coupure de
  courant peut laisser une fin remplie de zéros, ou un fichier vide, qui se
  lit « altéré » (fausse alerte du côté prudent).
- *Décision de réalisation* : une ouverture de session n'attend les clés que
  3 s (boîte de déverrouillage du trousseau restée ouverte) ; au-delà, elle
  part sans journal et l'onglet le dit. Le front appelle `journal_arreter`
  avant d'installer une mise à jour : sous Windows, l'installeur quitte sans
  l'événement de sortie, et les sessions se seraient relues tronquées.

### 6.10 Le PDF

**Proposition** : le moteur Typst (`typst` et `typst-pdf` 0.15, licence
Apache-2.0) :
- Avash convertit le `.md` (lu par `pulldown-cmark`) en document Typst, avec
  une feuille de style maison, puis Typst produit le PDF ;
- les polices sont embarquées, et rien n'est téléchargé ;
- le rendu est le même sur les trois systèmes.

**Coût mesuré le 28 novembre 2026** : 160 paquets Rust nouveaux par rapport
à l'arbre d'Avash. printpdf en ajouterait 46, mais sans mise en page : il
faudrait écrire nous-mêmes la coupure des lignes et des pages, les tableaux
et le code.

**Isolement proposé** : Typst ne va pas dans le binaire principal. Il vit dans
un processus à part, `doc-pdf/`, hors de l'espace de travail comme
`rdp-sidecar/`, lancé seulement à la demande :
- il lit un dossier de `.md` et d'images, et écrit un PDF ;
- il n'ouvre ni réseau ni trousseau ;
- ses dépendances passent par `cargo audit` et `cargo deny`, comme le reste.

**Décision du mainteneur** (28 novembre 2026) : Typst, isolé de cette façon.
`doc-pdf` travaille sur un dossier pour la procédure et la doc client, et
sur ses flux standard pour l'audit (6.8).

### 6.11 Le journal des commandes existant

Il reste en place, avec sa fenêtre. Il est alimenté par le journal de
session plutôt que par ses propres fichiers dès que la phase 2 est livrée. Ses
fichiers existants restent lisibles jusqu'à leur purge.

### 6.12 Tests

- **Format** : écriture et relecture aller-retour ; un octet modifié, un lot
  retiré, deux lots inversés, un fichier tronqué, une mauvaise clé, chacun
  avec l'état attendu.
- **Fuzzing** : une cible pour le lecteur `.avj` et une pour la conversion du
  `.md` en Typst, avec leurs graines. Phase 1 : `journal_relire` (lecteur
  `.avj`, et lots authentiques au clair quelconque), `journal_cles` (JSON du
  jeu de clés, `AVK1`) et `journal_secrets_terminal` (repérage des secrets
  tapés, mémoire bornée).
- **Secrets** :
  - pour le terminal, des scénarios bout en bout contre le sshd de test : un
    `sudo` réel, dont le mot de passe doit figurer dans l'audit et être
    absent de la procédure ;
  - pour les frappes RDP, un corpus de commandes et de mots de passe factices,
    à **zéro** mot de passe non repéré dans le corpus de référence.
- **Nettoyage** : sessions types, faute de frappe corrigée, doublons, échec
  sans reprise, collage, chacune comparée à un document attendu.
- **Captures** : le serveur RDP de test (`test-rdp-server/`) déroule une
  suite d'écrans scriptée. On vérifie le nombre et l'ordre des captures, et
  l'absence de doublons.
- **Performance** : le banc (`e2e/banc`) mesure la latence de frappe et le
  débit de sortie, avec et sans journal, et l'écart doit rester sous le seuil
  du banc.

### 6.13 Ordre de livraison

1. **Journal** : format, chiffrement, clé dans le trousseau, capture SSH et
   série (`meta`, `out`, `in`, `secret`, `cmd`, `exit`, `resize`, `end`),
   réglages natifs, purge, voyants, export et import de la clé, export
   asciicast.
2. **Documents terminal** : génération `.md` des trois profils, nettoyage,
   secrets dans les sorties, repères, procédure réutilisable, fenêtre
   « Générer une doc ». Le journal des commandes passe sur le journal de
   session.
3. **RDP, xrdp et VNC** : capture dans le processus RDP (`key`, `text`,
   `mouse`, `clip`, `shot`), captures intelligentes, garde-fous des frappes,
   relecture avant la doc client.
4. **PDF** : processus `doc-pdf/` et bouton « Générer le PDF ».
5. **Compléments** : `xfer`, `tunnel` et `filediff`.

Chaque phase est publiable seule. La 1 rend déjà l'audit possible, car
l'export asciicast de l'audit relit tout.

### 6.14 Mentions de protection et de classification

Demandé par le mainteneur le 28 novembre 2026, « selon la classification et la
norme française actuelles ». Textes de référence : IGI 1300 du 9 août 2021
(§ 7.1.2 et annexe 37) et II 901, appliquée aux fichiers bureautiques par le
guide ANSSI-PG-075 (§ 5.4).

**Ce que posent les textes**
- Deux niveaux de classification seulement : **SECRET** et **TRÈS SECRET**
  (Confidentiel Défense a disparu en 2021).
- **DIFFUSION RESTREINTE** est une mention de protection, pas une
  classification. Fichier bureautique : timbre au milieu, en haut et en bas de
  chaque page.
- **SPÉCIAL FRANCE** est une mention complémentaire, possible avec Secret,
  Très Secret ou Diffusion Restreinte : en **bleu**, en **haut de page
  seulement**, immédiatement à droite ou au-dessous du timbre principal.
- Timbres (annexe 37) : rouge, sauf Spécial France en bleu ; texte centré,
  Arial gras 18 ; cadre de 2,5 points sur les pages, de 3 points sur la
  couverture. Sur la couverture, Secret et Très Secret portent sous le niveau,
  en taille 6 : « Toute personne qui détient ce document sans avoir qualité
  pour le connaître tombe sous le coup des dispositions du code pénal
  réprimant les atteintes au secret de la défense nationale ».
- Première page d'un document classifié : timbre, échéance de la
  classification (ou date de réévaluation), références de l'autorité émettrice
  et de l'auteur, date d'émission, numéro d'enregistrement, nombre total de
  pages ; chaque page numérotée. En Très Secret : numéro d'exemplaire et
  nombre total d'exemplaires en première page, référence du document sur
  chaque page, pages vierges marquées « PAS DE TEXTE ».
- Le timbre de classification est une marque de l'autorité publique,
  réservée aux personnes autorisées (code pénal, art. 444-1 à 444-9) ; une
  information classifiée ne se traite que sur un système homologué.

**Ce qu'Avash propose à la génération (décisions du mainteneur)**
1. **Protection** : aucune, **Diffusion Restreinte**, ou un texte libre
   (« Confidentiel client », TLP…), rendu comme un timbre rouge.
2. **Classification** : **Secret** ou **Très Secret**, proposée seulement si
   le réglage « Timbres de classification » est activé dans les Paramètres,
   après un rappel à confirmer : réservé aux personnes autorisées, sur un
   système homologué ; Avash et ce poste ne le sont pas. Un document classifié
   reçoit alors les champs obligatoires de première page, saisis dans la
   fenêtre de génération (échéance, autorité émettrice, auteur, date
   d'émission, numéro d'enregistrement ; en Très Secret, numéro d'exemplaire
   et nombre d'exemplaires, référence).
3. **Spécial France** : case à cocher, combinable avec la protection ou la
   classification.
4. **Rendu**
   - `.md` : les timbres en tête du document, en SVG générés par Avash dans
     `images/` (niveau puis Spécial France), aux couleurs et proportions de
     l'annexe 37, et le niveau rappelé en fin de document.
   - PDF (phase 4) : timbre en haut et en bas de chaque page (Spécial France en
     haut seulement), cadre et police réglementaires, timbre de couverture
     avec sa phrase légale pour Secret et Très Secret, pagination « page n / N »,
     et la mention dans les métadonnées du fichier.
5. **Valeurs par défaut** : aucune mention, pour tous les documents
   (décision du 30 novembre 2026 ; la Diffusion Restreinte l'était pour
   l'audit et la procédure) ; classification désactivée. La Diffusion
   Restreinte, le texte libre et la classification restent au choix.

### 6.15 Décisions de réalisation de la phase 1 qui guident la phase 2

- **Secrets recalculés à la génération** : le générateur rejoue le repérage
  (`DetecteurSecrets`, puis `fin()`) sur les `in` et `out` relus, et unit ses
  plages aux événements `secret` enregistrés. Une frappe écrite sur le disque
  sans son verdict différé (plantage, arrêt dépassé, disque plein) reste
  ainsi masquée.
- **Les commandes de la procédure viennent des événements `cmd`** (texte lu à
  l'écran). Une `cmd` dont les frappes tombent dans une plage secrète,
  enregistrée ou recalculée, est retirée.
- **Sorties masquées** par l'heuristique de `masquer_secrets`, étendue aux
  sorties (spec 6.4).
- **`cwd` (OSC 7) est une donnée du serveur, non fiable** : affiché comme
  indication, jamais utilisé pour un chemin local.
- **Archive d'audit** : zip AES-256 (AE-2), phrase d'au moins 16 caractères ou
  phrase forte générée (120 bits). Le 7z, à la dérivation plus forte mais sans
  authentification de l'archive (AES-CBC), a été écarté le 28 novembre 2026.

## 7. Laissé au constructeur

- Le nom des modules et des commandes Tauri, et le découpage en fichiers.
- Le format exact des lots : JSON Lines est demandé pour la lisibilité après
  déchiffrement, et les octets binaires de `out` et `in` sont encodés en
  base64 ou en chaîne échappée, au choix.
- Les seuils réglables (captures, repérage des secrets, troncatures), à partir
  des valeurs de départ ci-dessus et des mesures.
- La feuille de style du PDF, dans l'esprit de la charte « Encre et menthe ».
- Les libellés français et anglais de l'interface, dans `web/i18n.ts`.
